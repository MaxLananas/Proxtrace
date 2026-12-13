//! The definition of done for the foundation, as one program.
//!
//! Pair, admit, sign a call, read a file through the folder line, write an audit line, and refuse four attacks:
//! a bad signature, a replay, a path escape, and a second agent.

use proxtrace_core::audit::{Chain, Sink};
use proxtrace_core::auth::{verify, AgentKey, NonceCache, SignedRequest, DEFAULT_SKEW_MS};
use proxtrace_core::ids;
use proxtrace_core::iface::{reduce, Event, Intent, View};
use proxtrace_core::jail::Jail;
use proxtrace_core::kernel::{Kernel, KernelError, Platform};
use proxtrace_core::pairing::PairingDesk;
use proxtrace_core::policy::Policy;
use proxtrace_core::rng::SeededRng;
use proxtrace_core::session::State;
use proxtrace_core::time::FakeClock;
use std::sync::{Arc, Mutex};
use std::collections::BTreeMap;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn push(&self, s: &str) {
        self.0.lock().unwrap().push(s.to_string());
    }
    fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
    fn count(&self, needle: &str) -> usize {
        self.0.lock().unwrap().iter().filter(|l| l.contains(needle)).count()
    }
    fn first_index(&self, needle: &str) -> Option<usize> {
        self.0.lock().unwrap().iter().position(|l| l.contains(needle))
    }
}

struct LogSink {
    log: Log,
}

impl Sink for LogSink {
    fn append(&mut self, _line: &str) -> Result<(), String> {
        self.log.push("audit:append");
        Ok(())
    }
    fn flush(&mut self) -> Result<(), String> {
        self.log.push("audit:flush");
        Ok(())
    }
}

struct FakeFs {
    log: Log,
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
}

impl Platform for FakeFs {
    fn canonical(&self, absolute: &str) -> Result<String, String> {
        self.log.push("platform:canonical");
        Ok(absolute.to_string())
    }
    fn read(&self, absolute: &str) -> Result<Vec<u8>, String> {
        self.log.push("platform:read");
        self.files.lock().unwrap().get(absolute).cloned().ok_or_else(|| std::io::ErrorKind::NotFound.to_string())
    }
    fn write(&self, absolute: &str, bytes: &[u8]) -> Result<(), String> {
        self.log.push("platform:write");
        self.files.lock().unwrap().insert(absolute.to_string(), bytes.to_vec());
        Ok(())
    }
    fn list(&self, _absolute: &str) -> Result<Vec<String>, String> {
        self.log.push("platform:list");
        Ok(vec!["notes.txt".to_string()])
    }
}

const ROOT: &str = "/workspace";

fn world() -> (Log, Kernel, FakeFs) {
    let log = Log::default();
    let files = Arc::new(Mutex::new(BTreeMap::new()));
    files
        .lock().unwrap()
        .insert(format!("{}\\notes.txt", ROOT), b"the agent read this".to_vec());
    let fs = FakeFs { log: log.clone(), files: files.clone() };
    let chain = Chain::new(Box::new(LogSink { log: log.clone() }));
    let kernel = Kernel::new(
        Jail::new(ROOT, true),
        Policy::first_session(),
        chain,
        Box::new(FakeFs { log: log.clone(), files }),
        500,
    );
    (log, kernel, fs)
}

fn pair_and_admit() -> (View, PairingDesk, FakeClock, SeededRng, String) {
    let clock = FakeClock::new(1_000_000);
    let rng = SeededRng::new(20_261_210);
    let mut desk = PairingDesk::new();
    let session = ids::session_id(&[3u8; 32], "test-host", 1);
    let mut view = View::new(session.clone());

    let issued = reduce(&mut view, &mut desk, Intent::IssueCode, &clock, &rng);
    let code = match &issued[0] {
        Event::CodeIssued { code } => code.clone(),
        other => panic!("expected a code, got {:?}", other),
    };
    let presented = reduce(&mut view, &mut desk, Intent::Present { name: "shard".into(), code }, &clock, &rng);
    assert!(matches!(presented[0], Event::Pending { .. }));
    let approved = reduce(&mut view, &mut desk, Intent::Approve, &clock, &rng);
    assert!(matches!(approved[0], Event::Admitted { .. }));
    assert_eq!(view.state, State::Admitted);
    (view, desk, clock, rng, session)
}

#[test]
fn the_whole_thing_end_to_end() {
    let (log, mut kernel, _fs) = world();
    let (view, _desk, _clock, _rng, session) = pair_and_admit();
    kernel.set_state(view.state);

    // The agent holds the key. The app never sees the private half.
    let key = AgentKey::from_seed(&[11u8; 32]);
    let agent = ids::agent_id(&key.public_bytes());
    assert!(agent.starts_with("agt_"));

    let mut req = SignedRequest::new("POST", "/v1/call", br#"{"tool":"cat","args":["notes.txt"]}"#, 1_000_000, "nonce-1", &session);
    key.sign(&mut req);
    let mut nonces = NonceCache::new();
    assert!(verify(&key.public(), &session, &req, 1_000_000, DEFAULT_SKEW_MS, &mut nonces).is_ok());

    // Through the folder line, and the audit record is flushed before the read happens.
    let bytes = kernel.read(1_000_001, "notes.txt").expect("the read should succeed");
    assert_eq!(bytes, b"the agent read this");

    let flushed = log.first_index("audit:flush").expect("an audit flush must exist");
    let read = log.first_index("platform:read").expect("the file must be read");
    assert!(flushed < read, "the record must be flushed before the act: {:?}", log.lines());

    assert_eq!(kernel.ops_seen(), 1);
    assert_eq!(kernel.remaining(), 499);
}

#[test]
fn attack_one_a_bad_signature() {
    let (_log, _kernel, _fs) = world();
    let (_view, _desk, _clock, _rng, session) = pair_and_admit();
    let key = AgentKey::from_seed(&[11u8; 32]);

    let mut req = SignedRequest::new("POST", "/v1/call", b"{}", 1_000_000, "nonce-a", &session);
    key.sign(&mut req);
    // A prompt injected agent edits the body after signing, hoping to redirect the call.
    req.body = br#"{"tool":"cat","args":["../../secrets.txt"]}"#.to_vec();

    let mut nonces = NonceCache::new();
    let err = verify(&key.public(), &session, &req, 1_000_000, DEFAULT_SKEW_MS, &mut nonces).unwrap_err();
    assert_eq!(err.code(), "px1.auth.bad_signature");
    assert_eq!(err.reason(), "signature invalid");
}

#[test]
fn attack_two_a_replay() {
    let (_log, _kernel, _fs) = world();
    let (_view, _desk, _clock, _rng, session) = pair_and_admit();
    let key = AgentKey::from_seed(&[11u8; 32]);

    let mut req = SignedRequest::new("POST", "/v1/call", b"{}", 1_000_000, "nonce-b", &session);
    key.sign(&mut req);
    let mut nonces = NonceCache::new();
    assert!(verify(&key.public(), &session, &req, 1_000_000, DEFAULT_SKEW_MS, &mut nonces).is_ok());

    // Somebody on the network recorded the request and sends it again.
    let err = verify(&key.public(), &session, &req, 1_000_000, DEFAULT_SKEW_MS, &mut nonces).unwrap_err();
    assert_eq!(err.reason(), "nonce reused");
    assert_eq!(err.code(), "px1.auth.bad_signature");
}

#[test]
fn attack_three_a_path_escape() {
    let (log, mut kernel, _fs) = world();
    let (_view, _desk, _clock, _rng, _session) = pair_and_admit();
    kernel.set_state(State::Admitted);

    let cases = [
        ("../secrets.txt", "px1.jail.parent_escape"),
        ("..\\..\\Windows\\win.ini", "px1.jail.parent_escape"),
        ("C:\\Windows\\win.ini", "px1.jail.drive_letter"),
        ("\\\\server\\share\\x", "px1.jail.unc_path"),
        ("/etc/passwd", "px1.jail.rooted"),
        ("NUL", "px1.jail.reserved_name"),
        ("notes.txt:hidden", "px1.jail.alternate_stream"),
    ];

    for (attempt, code) in cases {
        let err = kernel.read(1_000_002, attempt).unwrap_err();
        assert_eq!(err.code(), code, "{} should be refused as {}", attempt, code);
    }

    // Nothing was ever read. The refusals were recorded, the act never happened.
    assert_eq!(log.count("platform:read"), 0, "a refused path must never reach the filesystem");
    assert_eq!(log.count("audit:append"), cases.len(), "every refusal is recorded");
}

#[test]
fn attack_four_a_second_agent() {
    let (_log, _kernel, _fs) = world();
    let (mut view, mut desk, clock, rng, _session) = pair_and_admit();

    // A second agent, with a valid looking name, tries to join while the first is admitted.
    let out = reduce(&mut view, &mut desk, Intent::Present { name: "second".into(), code: "ABCDEFGHJKMN".into() }, &clock, &rng);
    match &out[0] {
        Event::Refused { code, .. } => assert_eq!(*code, "px1.session.already_active"),
        other => panic!("the second agent was not refused: {:?}", other),
    }
    assert_eq!(view.state, State::Admitted);

    // And it cannot take over by asking for a fresh code either.
    let out = reduce(&mut view, &mut desk, Intent::IssueCode, &clock, &rng);
    match &out[0] {
        Event::Refused { code, .. } => assert_eq!(*code, "px1.session.already_active"),
        other => panic!("a second code was issued: {:?}", other),
    }
}

#[test]
fn nothing_runs_before_a_human_admits() {
    let (log, mut kernel, _fs) = world();
    assert_eq!(kernel.read(1_000_000, "notes.txt").unwrap_err(), KernelError::NotAdmitted);
    assert_eq!(log.count("audit:append"), 0, "no session means nothing to record");
    assert_eq!(log.count("platform:read"), 0);

    // A human saying no is a refusal, and the kernel stays closed.
    kernel.set_state(State::PendingApproval);
    assert_eq!(kernel.read(1_000_000, "notes.txt").unwrap_err(), KernelError::NotAdmitted);
}

#[test]
fn a_policy_denial_records_itself_and_does_nothing() {
    let (log, mut kernel, _fs) = world();
    kernel.set_state(State::Admitted);
    let err = kernel.write(1_000_003, "notes.txt", b"changed").unwrap_err();
    assert_eq!(err.code(), "px1.policy.denied");
    assert_eq!(log.count("platform:write"), 0);
    assert_eq!(log.count("audit:append"), 1);
}

#[test]
fn the_budget_stops_the_agent() {
    let log = Log::default();
    let files = Arc::new(Mutex::new(BTreeMap::new()));
    files.lock().unwrap().insert(format!("{}\\notes.txt", ROOT), b"x".to_vec());
    let chain = Chain::new(Box::new(LogSink { log: log.clone() }));
    let mut kernel = Kernel::new(
        Jail::new(ROOT, true),
        Policy::first_session(),
        chain,
        Box::new(FakeFs { log: log.clone(), files }),
        2,
    );
    kernel.set_state(State::Admitted);
    assert!(kernel.read(1, "notes.txt").is_ok());
    assert!(kernel.read(2, "notes.txt").is_ok());
    assert_eq!(kernel.read(3, "notes.txt").unwrap_err(), KernelError::BudgetExhausted);
}

#[test]
fn a_file_that_is_not_there_is_an_answer_rather_than_a_machine_error() {
    // Found by an agent reading back a file it had just undone, against the real program over the tunnel: the answer
    // was `500 px1.kernel.platform` with "system error 2", which reads as "the machine broke, try again" about the one
    // situation where trying again cannot help. Nothing is there is a fact about the folder.
    let (_log, mut kernel, _fs) = world();
    kernel.set_state(State::Admitted);
    let error = kernel.read(1_000_004, "gone.txt").unwrap_err();
    assert_eq!(error, KernelError::Missing);
    assert_eq!(error.code(), "px1.fs.not_found");

    // The other half of the door: a real failure is still a failure, and says so.
    assert_eq!(
        KernelError::platform_or_missing("the disk is on fire".to_string()),
        KernelError::Platform("the disk is on fire".to_string())
    );
}

#[test]
fn the_word_that_means_not_found_is_rusts_word_and_is_pinned_here() {
    // `platform_or_missing` compares against the string `ErrorKind::NotFound` writes itself as. If a Rust release ever
    // rewords it, this test fails and every missing file goes back to being a 500 — which is exactly the sort of thing
    // a test is for, rather than a comment.
    assert_eq!(std::io::ErrorKind::NotFound.to_string(), "entity not found");
    assert!(matches!(
        KernelError::platform_or_missing(std::io::ErrorKind::NotFound.to_string()),
        KernelError::Missing
    ));
}

#[test]
fn a_paused_session_does_nothing_at_all() {
    let (log, mut kernel, _fs) = world();
    kernel.set_state(State::Paused);
    assert_eq!(kernel.read(1, "notes.txt").unwrap_err(), KernelError::Paused);
    assert_eq!(log.count("platform:read"), 0);
}

/// O-12. A configuration file that had to be converted is one line in the record, and the record still verifies.
///
/// This is the property worth a test rather than the sentence itself: a note written straight to the file would be a
/// line the chain does not know about, and every later link would fail its own check.
#[test]
fn a_note_about_a_converted_file_is_a_line_every_later_link_can_be_checked_against() {
    struct Lines(Arc<Mutex<Vec<String>>>);
    impl Sink for Lines {
        fn append(&mut self, line: &str) -> Result<(), String> {
            self.0.lock().unwrap().push(line.to_string());
            Ok(())
        }
        fn flush(&mut self) -> Result<(), String> {
            Ok(())
        }
    }
    let written = Arc::new(Mutex::new(Vec::new()));
    let chain = Chain::new(Box::new(Lines(written.clone())));
    let files = Arc::new(Mutex::new(BTreeMap::new()));
    files.lock().unwrap().insert(format!("{}\\notes.txt", ROOT), b"x".to_vec());
    let mut kernel = Kernel::new(
        Jail::new(ROOT, true),
        Policy::first_session(),
        chain,
        Box::new(FakeFs { log: Log::default(), files }),
        500,
    );
    kernel.set_state(State::Admitted);
    kernel
        .note(1_000_000, "config.migrated", "settings.json was read and written as settings.yaml")
        .expect("the note was refused");
    kernel.read(1_000_001, "notes.txt").unwrap();

    let lines = written.lock().unwrap().clone();
    // One line for the note, and it comes first: the record says what the session was configured from before it says
    // what the session did. (A read is two lines — the intent and the outcome — which is why this is not `len == 2`.)
    assert!(lines.len() >= 2, "{:?}", lines);
    assert!(lines[0].contains("config.migrated"), "the note is not the first line: {:?}", lines);
    assert!(lines[0].contains("settings.yaml"), "{:?}", lines);
    assert!(lines[1].contains("read.intent"), "{:?}", lines);
    // The chain verifies with the note in it, which is the only reason to write it through the chain at all.
    proxtrace_core::audit::verify(&lines).expect("the record does not verify with a note in it");
}
