//! The app, run as a program.
//!
//! Nothing here calls into the crates. It starts the real binary the way a person would, reads what it prints,
//! and talks to it over a socket. The code the human would read out is taken from the app's own output, which is
//! the only place it exists.

use proxtrace_core::auth::{b64_encode, AgentKey, SignedRequest};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

struct Running {
    child: Child,
    lines: Receiver<String>,
    /// Everything printed so far, because the app prints in its own order and a test looking only forward would
    /// miss the lines that came before the one it wanted.
    seen: Vec<String>,
}

impl Running {
    fn start(app_dir: &std::path::Path, workspace: &std::path::Path, helper: Option<&std::path::Path>) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_proxtrace"));
        command
            .env("PROXTRACE_APP_DIR", app_dir)
            .arg("serve")
            .arg("--workspace")
            .arg(workspace)
            .arg("--port")
            .arg("0")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(helper) = helper {
            command.arg("--helper").arg(helper);
        }
        let mut child = command.spawn().expect("the app did not start");
        let stdout = child.stdout.take().unwrap();
        let (sender, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Running { child, lines, seen: Vec::new() }
    }

    /// Everything printed after this prefix, first match, whether it arrived before or after the call.
    fn expect(&mut self, prefix: &str) -> String {
        if let Some(line) = self.seen.iter().find(|line| line.starts_with(prefix)) {
            return line.trim_start_matches(prefix).trim().to_string();
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                panic!("the app never printed a line starting with {}", prefix);
            }
            match self.lines.recv_timeout(remaining) {
                Ok(line) => {
                    let matches = line.starts_with(prefix);
                    self.seen.push(line);
                    if matches {
                        return self.seen.last().unwrap().trim_start_matches(prefix).trim().to_string();
                    }
                }
                Err(_) => panic!("the app never printed a line starting with {}", prefix),
            }
        }
    }

    /// Wait for any line containing this text, not merely one starting with it, because several lines share a
    /// prefix and the one that matters is not always the first.
    fn expect_containing(&mut self, needle: &str) -> String {
        if let Some(line) = self.seen.iter().find(|line| line.contains(needle)) {
            return line.clone();
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                panic!("the app never printed a line containing {}", needle);
            }
            match self.lines.recv_timeout(remaining) {
                Ok(line) => {
                    let matches = line.contains(needle);
                    self.seen.push(line);
                    if matches {
                        return self.seen.last().unwrap().clone();
                    }
                }
                Err(_) => panic!("the app never printed a line containing {}", needle),
            }
        }
    }

    /// The code the app put on screen, which is the only place it exists.
    fn code_on_screen(&mut self) -> String {
        let line = self.expect_containing("the code is");
        line.rsplit(' ').next().unwrap().to_string()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Everything the app wrote to its session record, wherever the per-folder record lives.
///
/// The record is kept per folder, in `audit/<hash>/session.jsonl`, so a test that wants "what was written" says so
/// rather than naming one file that no longer exists.
fn session_record(app: &std::path::Path) -> String {
    let mut all = String::new();
    if let Ok(entries) = std::fs::read_dir(app.join("audit")) {
        for entry in entries.flatten() {
            let path = entry.path().join("session.jsonl");
            if let Ok(text) = std::fs::read_to_string(path) {
                all.push_str(&text);
            }
        }
    }
    all
}

fn setup(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let base = std::env::temp_dir().join(format!("proxtrace-app-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let app = base.join("app");
    let workspace = base.join("ws");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(workspace.join("hello.txt"), b"hello from the workspace").unwrap();
    (app, workspace)
}

fn request(key: &AgentKey, method: &str, target: &str, body: &[u8], session: &str, nonce: &str) -> Vec<u8> {
    let mut signed = SignedRequest::new(method, target, body, proxtrace_server::now_ms(), nonce, session);
    key.sign(&mut signed);
    let mut raw = format!(
        "{} {} HTTP/1.1\r\nx-px-proto: px1\r\nx-px-agent: {}\r\nx-px-ts: {}\r\nx-px-nonce: {}\r\nx-px-sig: {}\r\nx-px-session: {}\r\ncontent-length: {}\r\n\r\n",
        method,
        target,
        b64_encode(&key.public_bytes()),
        signed.ts_ms,
        signed.nonce,
        signed.sig,
        signed.session_id,
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(body);
    raw
}

fn ask(address: &str, raw: &[u8]) -> (u16, String) {
    let host = address.trim_start_matches("http://");
    let mut stream = std::net::TcpStream::connect(host).expect("could not connect to the app");
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(raw).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
    (status, reply)
}

/// The machine's settings file with admission set to auto. This test is about the code handover rather than about the
/// desk, and the default is that a person still has to let the agent in — which the next test is about.
fn admit_on_the_code_alone(app: &std::path::Path) {
    std::fs::write(app.join("settings.json"), r#"{"schema": 1, "pairing": "auto"}"#).unwrap();
}

#[test]
fn nothing_is_answered_until_a_human_hands_over_the_code() {
    let (app, workspace) = setup("pair");
    admit_on_the_code_alone(&app);
    let mut running = Running::start(&app, &workspace, None);

    let address = running.expect("listening:");
    let session = running.expect("session:");
    let waiting = running.expect("pairing:");
    assert!(waiting.contains("waiting for an agent"), "{}", waiting);

    let agent = AgentKey::from_seed(&[42u8; 32]);

    // Before any pairing, a signed call is refused. This is the promise, tested against the real program.
    let (status, _) = ask(&address, &request(&agent, "GET", "/px1/hello", &[], &session, "n1"));
    assert_eq!(status, 401);

    // The agent asks, proving it holds the key it names.
    let begin = b"{\"name\":\"laptop\"}".to_vec();
    let (status, reply) = ask(
        &address,
        &request(&agent, "POST", "/px1/pair/begin", &begin, proxtrace_server::PAIR_SESSION, "n2"),
    );
    assert_eq!(status, 200, "{}", reply);
    assert!(!reply.contains("the code is"), "the code went out over the wire: {}", reply);

    // The human reads the code off the screen.
    let code = running.code_on_screen();
    assert_eq!(code.chars().count(), 12, "{}", code);

    // A stranger with their own key cannot use it.
    let thief = AgentKey::from_seed(&[7u8; 32]);
    let stolen = format!("{{\"code\":\"{}\"}}", code).into_bytes();
    let (status, _) = ask(
        &address,
        &request(&thief, "POST", "/px1/pair/prove", &stolen, proxtrace_server::PAIR_SESSION, "n3"),
    );
    assert_eq!(status, 401, "a stranger redeemed the code");

    // The agent it was meant for can.
    let (status, reply) = ask(
        &address,
        &request(&agent, "POST", "/px1/pair/prove", &stolen, proxtrace_server::PAIR_SESSION, "n4"),
    );
    assert_eq!(status, 200, "{}", reply);
    // The admission carries the session id, because every request from here on is signed with it and there is no
    // other moment an agent can be told. Without this field a real agent pairs and then cannot say anything.
    assert!(reply.contains("\"session\":\""), "the admission did not carry the session id: {}", reply);
    assert!(reply.contains(&session), "the session id in the reply is not the one this session uses: {}", reply);
    let paired = running.expect("paired:");
    assert_eq!(paired, "laptop");

    // And now the calls that were refused work.
    let (status, reply) = ask(&address, &request(&agent, "GET", "/px1/hello", &[], &session, "n5"));
    assert_eq!(status, 200, "{}", reply);
    assert!(reply.contains("\"state\":\"admitted\""), "{}", reply);

    let read = b"{\"path\":\"hello.txt\"}".to_vec();
    let (status, reply) = ask(&address, &request(&agent, "POST", "/px1/fs/read", &read, &session, "n6"));
    assert_eq!(status, 200, "{}", reply);
    assert!(reply.contains("hello from the workspace"), "{}", reply);

    // The read was written down before it happened and again when it finished, which is the half of the promise
    // that is easy to forget because nothing fails when it is missing.
    let audit = session_record(&app);
    assert!(!audit.is_empty(), "the app wrote no audit file");
    assert!(audit.contains("read.intent"), "no intent line in the audit: {}", audit);
    assert!(audit.contains("read.done"), "no done line in the audit: {}", audit);

    // The same request twice is a replay, even from the admitted key.
    let (status, _) = ask(&address, &request(&agent, "POST", "/px1/fs/read", &read, &session, "n6"));
    assert_eq!(status, 401);

    // A different key is not the paired one, however well it signs.
    let (status, _) = ask(
        &address,
        &request(&thief, "GET", "/px1/hello", &[], &session, "n7"),
    );
    assert_eq!(status, 401);

    std::fs::remove_dir_all(app.parent().unwrap()).ok();
}

/// The promise the whole admission design exists for, tested across two folders: being let into one is not being let
/// into another.
///
/// Found in 1.8.3 by reading rather than by running: the pairing was one file for the whole machine, so an agent
/// admitted to the first folder was silently admitted to every folder opened afterwards — collected in `notes`, and
/// this is the test that keeps it fixed.
#[test]
fn one_folders_admission_is_not_anothers() {
    let base = std::env::temp_dir().join(format!("proxtrace-app-separate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let app = base.join("app");
    let first = base.join("one");
    let second = base.join("two");
    for folder in [&app, &first, &second] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("hello.txt"), b"hello from the workspace").unwrap();
    }
    admit_on_the_code_alone(&app);

    let agent = AgentKey::from_seed(&[9u8; 32]);
    {
        let mut running = Running::start(&app, &first, None);
        let address = running.expect("listening:");
        let session = running.expect("session:");
        let begin = b"{\"name\":\"laptop\"}".to_vec();
        let (status, reply) = ask(
            &address,
            &request(&agent, "POST", "/px1/pair/begin", &begin, proxtrace_server::PAIR_SESSION, "n1"),
        );
        assert_eq!(status, 200, "{}", reply);
        let code = running.code_on_screen();
        let prove = format!("{{\"code\":\"{}\"}}", code).into_bytes();
        let (status, reply) = ask(
            &address,
            &request(&agent, "POST", "/px1/pair/prove", &prove, proxtrace_server::PAIR_SESSION, "n2"),
        );
        assert_eq!(status, 200, "{}", reply);
        let (status, _) = ask(&address, &request(&agent, "GET", "/px1/hello", &[], &session, "n3"));
        assert_eq!(status, 200, "the agent was not admitted to the folder it paired with");
    }

    // The same app folder, a different workspace: nobody is in, and the agent from the first folder is a stranger.
    let folders = |app: &std::path::Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(app.join("audit"))
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.path().is_dir())
                    .map(|entry| entry.file_name().to_string_lossy().to_string())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    };
    let first_records = folders(&app);
    assert_eq!(first_records.len(), 1, "the first folder left no record of its own: {:?}", first_records);

    let mut running = Running::start(&app, &second, None);
    let address = running.expect("listening:");
    let session = running.expect("session:");
    let waiting = running.expect("pairing:");
    assert!(waiting.contains("waiting for an agent"), "a second folder inherited the first one's agent: {}", waiting);

    let (status, _) = ask(&address, &request(&agent, "GET", "/px1/hello", &[], &session, "n1"));
    assert_eq!(status, 401, "the agent admitted to another folder was let into this one");

    // And the second folder's record is a file of its own, so one folder's chain cannot break another's.
    let later = folders(&app);
    assert_eq!(later.len(), 2, "the two folders share one session record: {:?}", later);
    assert!(later.contains(&first_records[0]), "the first folder's record moved: {:?}", later);

    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_wrong_code_leaves_the_app_closed() {
    let (app, workspace) = setup("wrong");
    let mut running = Running::start(&app, &workspace, None);
    let address = running.expect("listening:");
    let session = running.expect("session:");
    let agent = AgentKey::from_seed(&[9u8; 32]);

    let begin = b"{\"name\":\"laptop\"}".to_vec();
    ask(&address, &request(&agent, "POST", "/px1/pair/begin", &begin, proxtrace_server::PAIR_SESSION, "n1"));
    running.code_on_screen();

    let wrong = b"{\"code\":\"ZZZZZZZZZZZZ\"}".to_vec();
    let (status, reply) = ask(
        &address,
        &request(&agent, "POST", "/px1/pair/prove", &wrong, proxtrace_server::PAIR_SESSION, "n2"),
    );
    assert_eq!(status, 401, "{}", reply);

    let (status, _) = ask(&address, &request(&agent, "GET", "/px1/hello", &[], &session, "n3"));
    assert_eq!(status, 401, "a wrong code let the agent in");

    std::fs::remove_dir_all(app.parent().unwrap()).ok();
}

#[test]
fn the_app_reports_that_it_has_no_tunnel() {
    let (app, workspace) = setup("notunnel");
    let mut running = Running::start(&app, &workspace, None);
    let line = running.expect("tunnel:");
    assert!(line.contains("none"), "{}", line);
}

#[test]
#[cfg(unix)]
fn the_app_reports_the_address_the_helper_prints() {
    use std::os::unix::fs::PermissionsExt;

    let (app, workspace) = setup("helper");
    let helper = app.join("fake-cloudflared.sh");
    std::fs::write(
        &helper,
        "#!/bin/sh\necho 'INF |  https://fake-helper-address.trycloudflare.com  |' >&2\nsleep 5\n",
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut running = Running::start(&app, &workspace, Some(&helper));
    let _listening = running.expect("listening:");
    // A helper named by hand is exactly that, and the app says so instead of implying it checked.
    let named = running.expect("helper:");
    assert!(named.contains("not checked against a pin"), "{}", named);
    let url = running.expect("tunnel:");
    assert_eq!(url, "https://fake-helper-address.trycloudflare.com", "{}", url);
}


/// 2.2.0. A folder does not remember that an agent was in it. Reopening yesterday's workspace starts unpaired, so the
/// person is asked again rather than having to know that F is the key that takes an admission back.
#[test]
fn reopening_a_folder_starts_unpaired_even_though_it_was_paired_before() {
    let (app, workspace) = setup("reopen");
    admit_on_the_code_alone(&app);
    let agent = AgentKey::from_seed(&[21u8; 32]);
    {
        let mut running = Running::start(&app, &workspace, None);
        let address = running.expect("listening:");
        running.expect("session:");
        running.expect("pairing:");
        let begin = b"{\"name\":\"laptop\"}".to_vec();
        let (status, reply) = ask(
            &address,
            &request(&agent, "POST", "/px1/pair/begin", &begin, proxtrace_server::PAIR_SESSION, "n1"),
        );
        assert_eq!(status, 200, "{}", reply);
        let code = running.code_on_screen();
        let prove = format!("{{\"code\":\"{}\"}}", code).into_bytes();
        let (status, reply) = ask(
            &address,
            &request(&agent, "POST", "/px1/pair/prove", &prove, proxtrace_server::PAIR_SESSION, "n2"),
        );
        assert_eq!(status, 200, "{}", reply);
        let session = running.expect("session:");
        let _ = session;
    }

    // The same folder, a new run. Nothing carries over: the old key is a stranger, and the window is waiting.
    let mut running = Running::start(&app, &workspace, None);
    let address = running.expect("listening:");
    let session = running.expect("session:");
    let waiting = running.expect("pairing:");
    assert!(
        waiting.contains("waiting for an agent") || waiting.contains("has to ask again"),
        "the second run said something else about pairing: {}",
        waiting
    );
    let (status, _) = ask(&address, &request(&agent, "GET", "/px1/hello", &[], &session, "n1"));
    assert_eq!(status, 401, "the agent from the previous run was still admitted");
    std::fs::remove_dir_all(app.parent().unwrap()).ok();
}
