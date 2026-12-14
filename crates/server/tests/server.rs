//! The gate, driven the way the tunnel will drive it.
//!
//! Every test here builds the bytes an agent would send, hands them to the server, and reads the bytes that come
//! back. Nothing reaches into the server to ask how it feels about a request, because the only thing that matters
//! is what crosses the wire.

use proxtrace_core::audit::{Chain, VecSink};
use proxtrace_core::auth::{b64_encode, AgentKey, SignedRequest};
use proxtrace_core::jail::Jail;
use proxtrace_core::kernel::{Kernel, Platform};
use proxtrace_core::perm::{Mode, ToolPerms};
use proxtrace_core::policy::{Cap, Policy};
use proxtrace_core::session::State;
use proxtrace_core::wire::codes;
use proxtrace_platform::ThisMachine;
use proxtrace_server::ask::{Answer, AskDesk};
use proxtrace_server::http1::Response;
use proxtrace_server::pairing::{Notice, PairingRoom};
use proxtrace_server::tools::ToolHost;
use proxtrace_server::Server;
use serde_json::Value;

const SESSION: &str = "ses_7f3k9m2p4q8r";

/// A host that records what it was asked and answers with whatever it was told to. Its most useful property is the
/// call count, because several tests below are about the host never being reached.
#[derive(Clone, Default)]
struct FakeHost {
    manifests: Vec<proxtrace_core::tool::Manifest>,
    calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    answer: Option<serde_json::Value>,
    refuse: Option<proxtrace_core::errors::ToolError>,
}

impl FakeHost {
    fn with(manifest_json: &str) -> Self {
        FakeHost {
            manifests: vec![proxtrace_core::tool::Manifest::parse(manifest_json).expect("test manifest")],
            calls: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            answer: Some(serde_json::json!({ "found": 1 })),
            refuse: None,
        }
    }

    fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl ToolHost for FakeHost {
    fn list(&self) -> Vec<proxtrace_core::tool::Manifest> {
        self.manifests.clone()
    }

    fn call(
        &mut self,
        tool: &str,
        command: &str,
        args: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<serde_json::Value, proxtrace_core::errors::ToolError> {
        self.calls.lock().unwrap().push(format!("{} {} {:?}", tool, command, args.len()));
        match &self.refuse {
            Some(error) => Err(error.clone()),
            None => Ok(self.answer.clone().unwrap_or(serde_json::Value::Null)),
        }
    }
}

fn temp_root(tag: &str) -> std::path::PathBuf {
    let base = std::env::temp_dir().join(format!("proxtrace-server-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("ws")).unwrap();
    std::fs::write(base.join("ws/hello.txt"), b"hello from the workspace").unwrap();
    std::fs::write(base.join("ws/secret.txt"), b"outside eyes only").unwrap();
    base
}

fn kernel_over(root: &str, policy: Policy) -> Kernel {
    let mut kernel = Kernel::new(
        Jail::new(root, cfg!(windows)),
        policy,
        Chain::new(Box::new(VecSink::default())),
        Box::new(ThisMachine),
        100,
    );
    kernel.set_state(State::Admitted);
    kernel
}

fn read_write_policy() -> Policy {
    Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write)
}

fn server_for(tag: &str, policy: Policy) -> (Server, AgentKey, std::path::PathBuf, String) {
    let base = temp_root(tag);
    let root = std::fs::canonicalize(base.join("ws")).unwrap().to_string_lossy().to_string();
    let key = AgentKey::from_seed(&[tag.len() as u8; 32]);
    let room = PairingRoom::already_paired("test agent".to_string(), key.public_bytes());
    let (notices, _inbox) = std::sync::mpsc::channel();
    let server = saying_yes(Server::new(
        kernel_over(&root, policy),
        room,
        SESSION,
        notices,
        Box::new(FakeHost::default()),
    ));
    (server, key, base, root)
}


/// The permission list these tests run with, and a desk that answers every ask at once.
///
/// The default for a tool that changes something is to ask, so a test that drives the wire without a person needs to
/// say who is answering. Saying "always yes" here rather than in the server keeps the default honest: nothing in this
/// program treats an unanswered question as agreement.
fn saying_yes(server: Server) -> Server {
    server.answering_to(AskDesk::always(Answer::Accept), std::sync::Arc::new(std::sync::Mutex::new(ToolPerms::new())))
}

/// The same, with the permission list under the test's control, for the tests that are about permissions.
fn permitting(server: Server, perms: ToolPerms) -> (Server, AskDesk) {
    let desk = AskDesk::attended();
    let server = server.answering_to(desk.clone(), std::sync::Arc::new(std::sync::Mutex::new(perms)));
    (server, desk)
}

/// Exactly the bytes an agent sends: signed headers over the target as it appears in the request line.
fn envelope(key: &AgentKey, method: &str, target: &str, body: &[u8], ts: u64, nonce: &str) -> Vec<u8> {
    let mut request = SignedRequest::new(method, target, body, ts, nonce, SESSION);
    key.sign(&mut request);

    let mut raw = format!(
        "{} {} HTTP/1.1\r\nx-px-proto: px1\r\nx-px-agent: {}\r\nx-px-ts: {}\r\nx-px-nonce: {}\r\nx-px-sig: {}\r\nx-px-session: {}\r\nx-px-id: req_1\r\ncontent-length: {}\r\n\r\n",
        method,
        target,
        b64_encode(&key.public_bytes()),
        request.ts_ms,
        request.nonce,
        request.sig,
        request.session_id,
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(body);
    raw
}

fn body_of(response: &Response) -> Value {
    serde_json::from_slice(&response.body).expect("every response is json")
}

fn read_body(path: &str) -> Vec<u8> {
    format!("{{\"path\":\"{}\"}}", path.replace('\\', "\\\\")).into_bytes()
}

fn write_body(path: &str, text: &str) -> Vec<u8> {
    serde_json::json!({ "path": path, "text": text }).to_string().into_bytes()
}

const NOW: u64 = 1_760_000_000_000;

/// The window's copy of what happened: O-3, where a person presses Enter on a line in the Session tab and expects to
/// see the parameters rather than `notes.md (18 bytes)`.
///
/// The record keeps the summary and this keeps the facts, and neither is the other. What matters here is that the facts
/// are said once per act, after the act, and that they describe the act that was actually answered — a pane that
/// describes the request rather than the answer would be able to drift away from the wire.
#[test]
fn every_act_tells_the_window_what_it_was() {
    let base = temp_root("facts");
    let root = std::fs::canonicalize(base.join("ws")).unwrap().to_string_lossy().to_string();
    let key = AgentKey::from_seed(&[9u8; 32]);
    let room = PairingRoom::already_paired("test agent".to_string(), key.public_bytes());
    let (notices, inbox) = std::sync::mpsc::channel();
    let mut server = saying_yes(Server::new(
        kernel_over(&root, read_write_policy().allowing(Cap::Delete)),
        room,
        SESSION,
        notices,
        Box::new(FakeHost::default()),
    ));

    // A write: the path, the size, and how many characters were sent — never the characters.
    let raw = envelope(&key, "POST", "/px1/fs/write", &write_body("notes.md", "eighteen bytes!"), NOW, "f1");
    assert_eq!(server.handle(&raw, NOW).status, 200);
    let notice = inbox.recv_timeout(std::time::Duration::from_secs(3)).expect("the window was not told about the write");
    match notice {
        Notice::Act { kind, facts } => {
            assert_eq!(kind, "write.done");
            let said: Vec<(String, String)> = facts;
            assert!(said.iter().any(|(label, value)| label == "Path" && value == "notes.md"), "{:?}", said);
            assert!(said.iter().any(|(label, value)| label == "Size" && value == "15 bytes"), "{:?}", said);
            assert!(
                said.iter().any(|(label, value)| label == "Text" && value.contains("15 characters")),
                "{:?}",
                said
            );
            assert!(said.iter().all(|(_, value)| !value.contains("eighteen")), "the text was kept: {:?}", said);
        }
        other => panic!("expected the facts of a write, got {:?}", other),
    }

    // A delete: said after the act, with what the act removed.
    let raw = envelope(&key, "POST", "/px1/fs/delete", &read_body("notes.md"), NOW, "f2");
    assert_eq!(server.handle(&raw, NOW).status, 200);
    match inbox.recv_timeout(std::time::Duration::from_secs(3)).expect("the window was not told about the delete") {
        Notice::Act { kind, facts } => {
            assert_eq!(kind, "delete.done");
            assert!(facts.iter().any(|(label, value)| label == "Removed" && value == "yes"), "{:?}", facts);
        }
        other => panic!("expected the facts of a delete, got {:?}", other),
    }

    // A refusal says nothing, because nothing happened: an act that did not take place has no facts and inventing a
    // pane for it would be inventing an act.
    let raw = envelope(&key, "POST", "/px1/fs/read", &read_body("not-there.txt"), NOW, "f3");
    assert_ne!(server.handle(&raw, NOW).status, 200);
    // A short wait rather than `recv`, which would wait for ever to prove that nothing was sent.
    assert!(
        inbox.recv_timeout(std::time::Duration::from_millis(300)).is_err(),
        "a refusal told the window about an act that did not happen"
    );

    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_signed_read_returns_the_bytes() {
    let (mut server, key, base, _root) = server_for("ok", read_write_policy());
    let raw = envelope(&key, "POST", "/px1/fs/read", &read_body("hello.txt"), NOW, "n1");
    let response = server.handle(&raw, NOW);

    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body["ok"], true);
    assert_eq!(body["result"]["text"], "hello from the workspace");
    assert_eq!(body["result"]["size"], 24);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn the_transport_answers_over_a_real_socket() {
    use std::io::{Read, Write};
    let (mut server, key, base, _root) = server_for("socket", read_write_policy());
    let raw = envelope(&key, "POST", "/px1/fs/read", &read_body("hello.txt"), NOW, "n1");

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let received = proxtrace_server::read_request(&mut stream).unwrap();
        let response = server.handle(&received, NOW);
        stream.write_all(&response.encode()).unwrap();
    });

    let mut client = std::net::TcpStream::connect(address).unwrap();
    client.write_all(&raw).unwrap();
    let mut reply = Vec::new();
    client.read_to_end(&mut reply).unwrap();
    worker.join().unwrap();

    let text = String::from_utf8(reply).unwrap();
    assert!(text.starts_with("HTTP/1.1 200 OK"), "{}", text);
    assert!(text.contains("hello from the workspace"), "{}", text);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_body_edit_breaks_the_signature() {
    let (mut server, key, base, _root) = server_for("edit", read_write_policy());
    let mut raw = envelope(&key, "POST", "/px1/fs/read", &read_body("hello.txt"), NOW, "n1");
    // Swap the file being read without touching the signature.
    let tampered = String::from_utf8(raw.clone()).unwrap().replace("hello.txt", "secret.txt");
    raw = tampered.into_bytes();

    let response = server.handle(&raw, NOW);
    assert_eq!(response.status, 401);
    assert_eq!(body_of(&response)["error"]["code"], codes::AUTH_BAD_SIGNATURE);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn the_same_request_twice_is_refused() {
    let (mut server, key, base, _root) = server_for("replay", read_write_policy());
    let raw = envelope(&key, "POST", "/px1/fs/read", &read_body("hello.txt"), NOW, "n1");

    assert_eq!(server.handle(&raw, NOW).status, 200);
    let second = server.handle(&raw, NOW);
    assert_eq!(second.status, 401);
    assert_eq!(body_of(&second)["error"]["code"], codes::AUTH_BAD_SIGNATURE);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_request_from_ten_minutes_ago_is_refused() {
    let (mut server, key, base, _root) = server_for("stale", read_write_policy());
    let raw = envelope(&key, "POST", "/px1/fs/read", &read_body("hello.txt"), NOW - 600_000, "n1");
    let response = server.handle(&raw, NOW);
    assert_eq!(response.status, 401);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_paused_session_returns_paused_and_reads_nothing() {
    let (mut server, key, base, _root) = server_for("paused", read_write_policy());
    server.kernel().set_state(State::Paused);
    let before = server.kernel().ops_seen();

    let raw = envelope(&key, "POST", "/px1/fs/read", &read_body("hello.txt"), NOW, "n1");
    let response = server.handle(&raw, NOW);

    assert_eq!(response.status, 403);
    assert_eq!(body_of(&response)["error"]["code"], codes::SESSION_PAUSED);
    assert_eq!(server.kernel().ops_seen(), before, "a paused session did work");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_path_escape_is_refused_by_the_folder_line() {
    let (mut server, key, base, _root) = server_for("escape", read_write_policy());
    // A fresh nonce each time, because the second request bearing the same one would be refused as a replay and
    // the test would then be about the wrong refusal.
    for (attempt, nonce) in [
        ("..\\..\\Windows\\win.ini", "n1"),
        ("C:\\Windows\\win.ini", "n2"),
        ("..\\hello.txt", "n3"),
    ] {
        let raw = envelope(&key, "POST", "/px1/fs/read", &read_body(attempt), NOW, nonce);
        let response = server.handle(&raw, NOW);
        assert_eq!(response.status, 403, "{}", attempt);
        let code = body_of(&response)["error"]["code"].as_str().unwrap().to_string();
        assert!(code.starts_with("px1.jail."), "{} gave {}", attempt, code);
    }
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn an_oversized_body_is_refused_before_the_gate() {
    let (mut server, _key, base, _root) = server_for("large", read_write_policy());
    let head = format!("POST /px1/fs/read HTTP/1.1\r\nx-px-proto: px1\r\ncontent-length: {}\r\n\r\n", 8 * 1024 * 1024);
    let response = server.handle(head.as_bytes(), NOW);
    assert_eq!(response.status, 413);
    assert_eq!(body_of(&response)["error"]["code"], codes::TOO_LARGE);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn the_gate_runs_before_the_router() {
    let (mut server, _key, base, _root) = server_for("gate", read_write_policy());
    // A path that does not exist, asked without a signature. The answer must be about the signature.
    let raw = b"GET /px1/does-not-exist HTTP/1.1\r\nx-px-proto: px1\r\n\r\n";
    let response = server.handle(raw, NOW);
    assert_eq!(response.status, 401);
    assert_eq!(body_of(&response)["error"]["code"], codes::AUTH_BAD_SIGNATURE);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn every_way_of_failing_authentication_looks_identical() {
    let (mut server, key, base, _root) = server_for("uniform", read_write_policy());

    let signed_but_edited = {
        let raw = envelope(&key, "POST", "/px1/fs/read", &read_body("hello.txt"), NOW, "n1");
        String::from_utf8(raw).unwrap().replace("hello.txt", "secret.txt").into_bytes()
    };
    let missing_signature: Vec<u8> = {
        let raw = String::from_utf8(envelope(&key, "POST", "/px1/fs/read", &read_body("hello.txt"), NOW, "n2")).unwrap();
        let stripped: Vec<&str> = raw.split("\r\n").filter(|line| !line.starts_with("x-px-sig:")).collect();
        stripped.join("\r\n").into_bytes()
    };
    let wrong_key = envelope(&AgentKey::from_seed(&[99u8; 32]), "POST", "/px1/fs/read", &read_body("hello.txt"), NOW, "n3");

    let mut bodies = Vec::new();
    let mut statuses = Vec::new();
    for raw in [signed_but_edited, missing_signature, wrong_key] {
        let response = server.handle(&raw, NOW);
        statuses.push(response.status);
        bodies.push(body_of(&response)["error"].clone());
    }
    assert_eq!(statuses, vec![401, 401, 401]);
    assert_eq!(bodies[0], bodies[1], "a missing signature is distinguishable from a bad one");
    assert_eq!(bodies[1], bodies[2], "a wrong key is distinguishable from a bad signature");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_write_goes_through_the_same_gate_and_lands_inside() {
    let (mut server, key, base, root) = server_for("write", read_write_policy());
    let body = b"{\"path\":\"note.txt\",\"text\":\"written by the agent\"}".to_vec();
    let raw = envelope(&key, "POST", "/px1/fs/write", &body, NOW, "n1");
    let response = server.handle(&raw, NOW);

    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    let on_disk = std::fs::read(std::path::Path::new(&root).join("note.txt")).unwrap();
    assert_eq!(on_disk, b"written by the agent");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_read_only_workspace_refuses_a_write() {
    let (mut server, key, base, _root) = server_for("readonly", Policy::deny_all().allowing(Cap::Read));
    let body = b"{\"path\":\"note.txt\",\"text\":\"nope\"}".to_vec();
    let raw = envelope(&key, "POST", "/px1/fs/write", &body, NOW, "n1");
    let response = server.handle(&raw, NOW);

    assert_eq!(response.status, 403);
    assert_eq!(body_of(&response)["error"]["code"], codes::POLICY_DENIED);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_missing_protocol_header_is_refused_before_authentication() {
    let (mut server, key, base, _root) = server_for("proto", read_write_policy());
    let raw = envelope(&key, "POST", "/px1/fs/read", &read_body("hello.txt"), NOW, "n1");
    let without = String::from_utf8(raw).unwrap().replace("x-px-proto: px1\r\n", "").into_bytes();
    let response = server.handle(&without, NOW);
    assert_eq!(response.status, 400);
    assert_eq!(body_of(&response)["error"]["code"], codes::PROTO_VERSION_UNSUPPORTED);
    std::fs::remove_dir_all(&base).ok();
}

/// Kept so an unused import in the test file is a compile error rather than a warning somebody silences.
#[allow(dead_code)]
fn _platform_is_named(_: &dyn Platform) {}

// -------------------------------------------------------------------------------------------------------------
// The door. Everything below drives the app the way a stranger with a socket would, and then the way the human at
// the keyboard would.
// -------------------------------------------------------------------------------------------------------------

fn unpaired(tag: &str) -> (Server, AgentKey, std::sync::mpsc::Receiver<Notice>, std::path::PathBuf, String) {
    let base = temp_root(tag);
    let root = std::fs::canonicalize(base.join("ws")).unwrap().to_string_lossy().to_string();
    let key = AgentKey::from_seed(&[tag.len() as u8; 32]);
    let (notices, inbox) = std::sync::mpsc::channel();
    let server = saying_yes(Server::new(
        kernel_over(&root, read_write_policy()),
        PairingRoom::new(),
        SESSION,
        notices,
        Box::new(FakeHost::default()),
    ));
    (server, key, inbox, base, root)
}

/// A pairing request is signed with the word `pair` instead of a session, because a session is what it is asking
/// for.
fn pair_envelope(key: &AgentKey, path: &str, body: &[u8], nonce: &str) -> Vec<u8> {
    let mut request = SignedRequest::new("POST", path, body, NOW, nonce, proxtrace_server::PAIR_SESSION);
    key.sign(&mut request);
    let mut raw = format!(
        "POST {} HTTP/1.1\r\nx-px-proto: px1\r\nx-px-agent: {}\r\nx-px-ts: {}\r\nx-px-nonce: {}\r\nx-px-sig: {}\r\nx-px-session: {}\r\nx-px-id: req_pair\r\ncontent-length: {}\r\n\r\n",
        path,
        b64_encode(&key.public_bytes()),
        request.ts_ms,
        request.nonce,
        request.sig,
        request.session_id,
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(body);
    raw
}

fn begin_body(name: &str) -> Vec<u8> {
    format!("{{\"name\":\"{}\"}}", name).into_bytes()
}

fn prove_body(code: &str) -> Vec<u8> {
    format!("{{\"code\":\"{}\"}}", code).into_bytes()
}

#[test]
fn an_unpaired_server_refuses_every_call() {
    let (mut server, key, _inbox, base, _root) = unpaired("unpaired");
    let raw = envelope(&key, "POST", "/px1/fs/read", &read_body("hello.txt"), NOW, "n1");
    let response = server.handle(&raw, NOW);
    assert_eq!(response.status, 401);
    assert_eq!(body_of(&response)["error"]["code"], codes::AUTH_BAD_SIGNATURE);
    assert_eq!(server.kernel().ops_seen(), 0, "an unpaired session did work");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn begin_shows_a_code_on_screen_and_never_on_the_wire() {
    let (mut server, key, inbox, base, _root) = unpaired("begin");
    let response = server.handle(&pair_envelope(&key, "/px1/pair/begin", &begin_body("laptop"), "n1"), NOW);

    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    let body = body_of(&response);
    assert_eq!(body["result"]["state"], "asking");

    let notice = inbox.recv().expect("the screen was never told");
    match notice {
        Notice::Asking { name, code } => {
            assert_eq!(name, "laptop");
            assert_eq!(code.chars().count(), 12);
            // The one property that makes the human more than decoration.
            let wire = String::from_utf8(response.body.clone()).unwrap();
            assert!(!wire.contains(&code), "the code was sent back to the agent: {}", wire);
        }
        other => panic!("expected an asking notice, got {:?}", other),
    }
    assert!(server.room().paired().is_none(), "asking is not getting in");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn the_code_admits_the_agent_who_asked() {
    let (mut server, key, inbox, base, _root) = unpaired("admit");
    server.handle(&pair_envelope(&key, "/px1/pair/begin", &begin_body("laptop"), "n1"), NOW);
    let Notice::Asking { code, .. } = inbox.recv().unwrap() else { panic!("no code") };

    let response = server.handle(&pair_envelope(&key, "/px1/pair/prove", &prove_body(&code), "n2"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["result"]["state"], "admitted");
    assert_eq!(server.kernel().state(), State::Admitted);

    // And now the thing that was refused a moment ago works.
    let raw = envelope(&key, "GET", "/px1/hello", &[], NOW, "n3");
    let response = server.handle(&raw, NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["result"]["state"], "admitted");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_wrong_code_costs_the_asker_time() {
    let (mut server, key, inbox, base, _root) = unpaired("wrongcode");
    server.handle(&pair_envelope(&key, "/px1/pair/begin", &begin_body("laptop"), "n1"), NOW);
    let Notice::Asking { code, .. } = inbox.recv().unwrap() else { panic!("no code") };

    let wrong = server.handle(&pair_envelope(&key, "/px1/pair/prove", &prove_body("ZZZZZZZZZZZZ"), "n2"), NOW);
    assert_eq!(wrong.status, 401);
    assert_eq!(body_of(&wrong)["error"]["code"], codes::AUTH_BAD_SIGNATURE);

    // Even the real code now waits, which is what stops the code being worn down by guessing.
    let right = server.handle(&pair_envelope(&key, "/px1/pair/prove", &prove_body(&code), "n3"), NOW);
    assert_eq!(right.status, 429, "{:?}", body_of(&right));
    assert_eq!(body_of(&right)["error"]["code"], "px1.pair.cooldown");
    assert!(server.room().paired().is_none());
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_different_key_cannot_redeem_the_code() {
    let (mut server, asker, inbox, base, _root) = unpaired("thief");
    server.handle(&pair_envelope(&asker, "/px1/pair/begin", &begin_body("laptop"), "n1"), NOW);
    let Notice::Asking { code, .. } = inbox.recv().unwrap() else { panic!("no code") };

    // Somebody else has the code, and their own key.
    let thief = AgentKey::from_seed(&[77u8; 32]);
    let response = server.handle(&pair_envelope(&thief, "/px1/pair/prove", &prove_body(&code), "n2"), NOW);

    assert_eq!(response.status, 401, "a stranger redeemed a code that was not theirs");
    assert!(server.room().paired().is_none());
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn once_one_agent_is_in_the_next_is_turned_away() {
    let (mut server, key, inbox, base, _root) = unpaired("second");
    server.handle(&pair_envelope(&key, "/px1/pair/begin", &begin_body("laptop"), "n1"), NOW);
    let Notice::Asking { code, .. } = inbox.recv().unwrap() else { panic!("no code") };
    server.handle(&pair_envelope(&key, "/px1/pair/prove", &prove_body(&code), "n2"), NOW);

    let other = AgentKey::from_seed(&[88u8; 32]);
    let response = server.handle(&pair_envelope(&other, "/px1/pair/begin", &begin_body("phone"), "n3"), NOW);
    assert_eq!(response.status, 403, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["error"]["code"], codes::SESSION_ALREADY_ACTIVE);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn pairing_cannot_be_started_without_proving_the_key() {
    let (mut server, _key, _inbox, base, _root) = unpaired("unsigned");
    let raw = b"POST /px1/pair/begin HTTP/1.1\r\nx-px-proto: px1\r\ncontent-length: 16\r\n\r\n{\"name\":\"laptop\"}";
    let response = server.handle(raw, NOW);
    assert_eq!(response.status, 401);
    assert_eq!(body_of(&response)["error"]["code"], codes::AUTH_BAD_SIGNATURE);
    std::fs::remove_dir_all(&base).ok();
}

// -------------------------------------------------------------------------------------------------------------
// Tools. The point of these tests is the order: what is decided before the tool is touched, and what is written
// down before it runs.
// -------------------------------------------------------------------------------------------------------------

const FIND: &str = r#"{"schema":1,"name":"find","version":"0.1.0","summary":"Search a folder","access":"read","commands":[{"name":"grep","summary":"Find lines","args":[{"name":"text","kind":"text","summary":"the text to look for","required":true},{"name":"path","kind":"path","summary":"where to look","default":"."}]}]}"#;
const SCRIBE: &str = r#"{"schema":1,"name":"scribe","version":"0.1.0","summary":"Write a note","access":"write","commands":[{"name":"note","summary":"Write it down","args":[{"name":"what","kind":"text","summary":"what to write","required":true}]}]}"#;

/// A sink the test owns, so the audit lines can be read back rather than assumed.
struct Log(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl proxtrace_core::audit::Sink for Log {
    fn append(&mut self, line: &str) -> Result<(), String> {
        self.0.lock().unwrap().push(line.to_string());
        Ok(())
    }
    fn flush(&mut self) -> Result<(), String> {
        Ok(())
    }
}

fn server_with(
    tag: &str,
    policy: Policy,
    host: FakeHost,
) -> (Server, AgentKey, std::sync::Arc<std::sync::Mutex<Vec<String>>>, std::path::PathBuf, String) {
    let base = temp_root(tag);
    let root = std::fs::canonicalize(base.join("ws")).unwrap().to_string_lossy().to_string();
    let key = AgentKey::from_seed(&[tag.len() as u8; 32]);
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut kernel = Kernel::new(
        Jail::new(&root, cfg!(windows)),
        policy,
        Chain::new(Box::new(Log(std::sync::Arc::clone(&lines)))),
        Box::new(ThisMachine),
        100,
    );
    kernel.set_state(State::Admitted);
    let room = PairingRoom::already_paired("test agent".to_string(), key.public_bytes());
    let (notices, _inbox) = std::sync::mpsc::channel();
    let server = saying_yes(Server::new(kernel, room, SESSION, notices, Box::new(host)));
    (server, key, lines, base, root)
}

fn call_body(tool: &str, command: &str, args: serde_json::Value) -> Vec<u8> {
    serde_json::json!({ "tool": tool, "command": command, "args": args }).to_string().into_bytes()
}

#[test]
fn an_admitted_agent_can_see_what_tools_exist() {
    let (mut server, key, _lines, base, _root) = server_with("tools_list", read_write_policy(), FakeHost::with(FIND));
    let response = server.handle(&envelope(&key, "GET", "/px1/tools", b"", NOW, "n1"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    let tools = body_of(&response)["result"]["tools"].as_array().unwrap().clone();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "find");
    assert_eq!(tools[0]["access"], "read");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_call_is_written_down_before_the_tool_runs_and_again_when_it_finishes() {
    let host = FakeHost::with(FIND);
    let counter = host.clone();
    let (mut server, key, lines, base, _root) = server_with("tools_call", read_write_policy(), host);

    let body = call_body("find", "grep", serde_json::json!({ "text": "TODO" }));
    let response = server.handle(&envelope(&key, "POST", "/px1/tools/call", &body, NOW, "n1"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["result"]["found"], 1);
    assert_eq!(counter.count(), 1, "the tool was not reached exactly once");

    let written = lines.lock().unwrap().join("\n");
    let intent = written.find("tool.intent").expect("no intent line");
    let done = written.find("tool.done").expect("no done line");
    assert!(intent < done, "the record was written after the act:\n{}", written);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_tool_that_writes_is_refused_by_a_read_only_session() {
    let host = FakeHost::with(SCRIBE);
    let counter = host.clone();
    let (mut server, key, _lines, base, _root) = server_with("tools_write", Policy::deny_all().allowing(Cap::Read), host);

    let body = call_body("scribe", "note", serde_json::json!({ "what": "hello" }));
    let response = server.handle(&envelope(&key, "POST", "/px1/tools/call", &body, NOW, "n1"), NOW);
    assert_eq!(response.status, 403, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["error"]["code"], codes::POLICY_DENIED);
    assert_eq!(counter.count(), 0, "a refused call still reached the tool");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_missing_argument_never_reaches_the_tool() {
    let host = FakeHost::with(FIND);
    let counter = host.clone();
    let (mut server, key, _lines, base, _root) = server_with("tools_missing", read_write_policy(), host);

    let body = call_body("find", "grep", serde_json::json!({}));
    let response = server.handle(&envelope(&key, "POST", "/px1/tools/call", &body, NOW, "n1"), NOW);
    assert_eq!(response.status, 400, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["error"]["code"], proxtrace_core::tool::MISSING_ARG);
    assert_eq!(counter.count(), 0, "a malformed call still reached the tool");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_path_argument_is_admitted_before_the_tool_sees_it() {
    let host = FakeHost::with(FIND);
    let counter = host.clone();
    let (mut server, key, _lines, base, _root) = server_with("tools_escape", read_write_policy(), host);

    let body = call_body("find", "grep", serde_json::json!({ "text": "x", "path": "..\\..\\Windows" }));
    let response = server.handle(&envelope(&key, "POST", "/px1/tools/call", &body, NOW, "n1"), NOW);
    assert_eq!(response.status, 403, "{:?}", body_of(&response));
    let code = body_of(&response)["error"]["code"].as_str().unwrap().to_string();
    assert!(code.starts_with("px1.jail."), "{}", code);
    assert_eq!(counter.count(), 0, "a refused path still reached the tool");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_tool_nobody_installed_is_refused() {
    let (mut server, key, _lines, base, _root) = server_with("tools_unknown", read_write_policy(), FakeHost::with(FIND));
    let body = call_body("rm-rf", "go", serde_json::json!({}));
    let response = server.handle(&envelope(&key, "POST", "/px1/tools/call", &body, NOW, "n1"), NOW);
    assert_eq!(response.status, 403);
    assert_eq!(body_of(&response)["error"]["code"], codes::UNKNOWN_TOOL);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_tool_that_says_no_keeps_its_own_reason() {
    let mut host = FakeHost::with(FIND);
    host.refuse = Some(proxtrace_core::errors::ToolError::new("px1.tool.stuck", "the tool stopped answering"));
    let (mut server, key, lines, base, _root) = server_with("tools_refuse", read_write_policy(), host);

    let body = call_body("find", "grep", serde_json::json!({ "text": "x" }));
    let response = server.handle(&envelope(&key, "POST", "/px1/tools/call", &body, NOW, "n1"), NOW);
    assert_eq!(response.status, 503);
    assert_eq!(body_of(&response)["error"]["code"], "px1.tool.stuck");

    // A failed call is still recorded as having been attempted.
    let written = lines.lock().unwrap().join("\n");
    assert!(written.contains("tool.intent"), "{}", written);
    assert!(written.contains("tool.failed"), "{}", written);
    std::fs::remove_dir_all(&base).ok();
}

/// The tools an agent needs to work without falling back to a shell: ask what a path is, make a folder, change one
/// piece of text, and delete a file that can still come back.
#[test]
fn a_stat_says_what_is_there_without_reading_it() {
    let (mut server, key, base, root) = server_for("stat", read_write_policy());
    let body = read_body("hello.txt");
    let response = server.handle(&envelope(&key, "POST", "/px1/fs/stat", &body, NOW, "n1"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    let answer = body_of(&response);
    assert_eq!(answer["result"]["size"], 24);
    assert_eq!(answer["result"]["dir"], false);
    assert_eq!(answer["result"]["path"], "hello.txt");

    let folder = server.handle(&envelope(&key, "POST", "/px1/fs/stat", &read_body("."), NOW, "n2"), NOW);
    assert_eq!(folder.status, 200, "{:?}", body_of(&folder));
    assert_eq!(body_of(&folder)["result"]["dir"], true);
    let _ = root;
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_made_folder_is_a_folder_and_it_cannot_be_made_outside() {
    let (mut server, key, base, root) = server_for("mkdir", read_write_policy());
    let response = server.handle(&envelope(&key, "POST", "/px1/fs/mkdir", &read_body("notes/deep"), NOW, "n1"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    assert!(std::path::Path::new(&root).join("notes/deep").is_dir());

    let escape = server.handle(&envelope(&key, "POST", "/px1/fs/mkdir", &read_body("../outside"), NOW, "n2"), NOW);
    assert_eq!(escape.status, 403, "a folder was made outside the workspace: {:?}", body_of(&escape));
    // Either half of the folder line refusing is a refusal: one is a path that walks out, the other a path that
    // resolves out. The code names which, and both are correct.
    let code = body_of(&escape)["error"]["code"].as_str().unwrap_or("").to_string();
    assert!(
        code == "px1.jail.outside_root" || code == "px1.jail.parent_escape",
        "{} was not a jail refusal",
        code
    );
    assert!(!std::path::Path::new(&root).parent().unwrap().join("outside").exists());
    std::fs::remove_dir_all(&base).ok();
}

/// Reading a file that is not there. Found against the running program, over the tunnel, by an agent doing exactly
/// this: it got `500 px1.kernel.platform` with "system error 2", which is a machine error for a fact about the folder.
#[test]
fn reading_a_file_that_is_not_there_is_a_404_with_its_own_code() {
    let (mut server, key, base, _root) = server_for("missing", read_write_policy());
    let body = br#"{"path":"gone.txt"}"#.to_vec();
    let answer = server.handle(&envelope(&key, "POST", "/px1/fs/read", &body, NOW, "n1"), NOW);
    assert_eq!(answer.status, 404, "{:?}", body_of(&answer));
    assert_eq!(body_of(&answer)["error"]["code"], "px1.fs.not_found");
    // And nothing about the machine is in the answer: an error number is not a fact an agent can act on.
    assert!(body_of(&answer)["error"].get("detail").is_none(), "{:?}", body_of(&answer));
    std::fs::remove_dir_all(&base).ok();
}

/// The surgical edit, and the two ways it refuses: text that is not there, and text that is there more than once when
/// one place was asked for.
#[test]
fn an_edit_changes_one_place_or_nothing_at_all() {
    let (mut server, key, base, root) = server_for("edit", read_write_policy());
    let file = std::path::Path::new(&root).join("hello.txt");
    std::fs::write(&file, "alpha\nbeta\nalpha\n").unwrap();

    // Two places, one asked for: refused, and the file is untouched.
    let body = br#"{"path":"hello.txt","find":"alpha","replace":"gamma"}"#.to_vec();
    let refused = server.handle(&envelope(&key, "POST", "/px1/fs/edit", &body, NOW, "n1"), NOW);
    assert_eq!(refused.status, 409, "{:?}", body_of(&refused));
    assert_eq!(body_of(&refused)["error"]["code"], "px1.fs.no_single_match");
    assert!(body_of(&refused)["error"]["detail"].as_str().unwrap().contains("appears 2 times"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "alpha\nbeta\nalpha\n");

    // Two places, two asked for: done, and it says how many.
    let body = br#"{"path":"hello.txt","find":"alpha","replace":"gamma","count":2}"#.to_vec();
    let done = server.handle(&envelope(&key, "POST", "/px1/fs/edit", &body, NOW, "n2"), NOW);
    assert_eq!(done.status, 200, "{:?}", body_of(&done));
    assert_eq!(body_of(&done)["result"]["places"], 2);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "gamma\nbeta\ngamma\n");

    // Text that is not there at all: refused, and the reason says so rather than pretending it succeeded.
    let body = br#"{"path":"hello.txt","find":"delta","replace":"epsilon"}"#.to_vec();
    let missing = server.handle(&envelope(&key, "POST", "/px1/fs/edit", &body, NOW, "n3"), NOW);
    assert_eq!(missing.status, 409);
    assert!(body_of(&missing)["error"]["detail"].as_str().unwrap().contains("not in this file"));
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_deleted_file_is_gone_from_the_disk_and_stays_gone() {
    // Nothing puts it back any more, which is why delete is a capability of its own and starts at deny.
    let base = temp_root("delete");
    let root = std::fs::canonicalize(base.join("ws")).unwrap().to_string_lossy().to_string();
    let key = AgentKey::from_seed(&[7u8; 32]);
    let room = PairingRoom::already_paired("test agent".to_string(), key.public_bytes());
    let (notices, _inbox) = std::sync::mpsc::channel();
    let mut kernel = Kernel::new(
        Jail::new(&root, cfg!(windows)),
        Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write).allowing(Cap::Delete),
        Chain::new(Box::new(VecSink::default())),
        Box::new(ThisMachine),
        100,
    );
    kernel.set_state(State::Admitted);
    let mut server = saying_yes(Server::new(kernel, room, SESSION, notices, Box::new(FakeHost::default())));
    let file = std::path::Path::new(&root).join("hello.txt");
    assert!(file.exists());

    let response = server.handle(&envelope(&key, "POST", "/px1/fs/delete", &read_body("hello.txt"), NOW, "n1"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["result"]["bytes"], 24);
    assert!(!file.exists(), "the file is still there");

    // And nothing offers to bring it back: the route that used to is gone, so the answer is a 404 rather than a 200.
    let undo = server.handle(&envelope(&key, "POST", "/px1/undo", b"", NOW, "n2"), NOW);
    assert_eq!(undo.status, 404, "{:?}", body_of(&undo));
    assert!(!file.exists(), "the file came back");
    std::fs::remove_dir_all(&base).ok();
}

/// O-14. One delete on the wire, and the count is the whole of the difference between a file and a folder.
#[test]
fn one_delete_takes_a_file_and_a_folder_only_when_the_count_matches() {
    let base = temp_root("folders");
    let root = std::fs::canonicalize(base.join("ws")).unwrap().to_string_lossy().to_string();
    let key = AgentKey::from_seed(&[9u8; 32]);
    let room = PairingRoom::already_paired("test agent".to_string(), key.public_bytes());
    let (notices, _inbox) = std::sync::mpsc::channel();
    let policy = Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write).allowing(Cap::Delete);
    let mut server = saying_yes(Server::new(
        kernel_over(&root, policy),
        room,
        SESSION,
        notices,
        Box::new(FakeHost::default()),
    ));
    let ws = std::path::Path::new(&root);
    std::fs::create_dir_all(ws.join("demo/deeper")).unwrap();
    std::fs::write(ws.join("demo/one.md"), b"one").unwrap();
    std::fs::write(ws.join("demo/deeper/two.md"), b"two").unwrap();
    std::fs::write(ws.join("solo.md"), b"solo").unwrap();

    // A file needs nothing but its path, and the answer is the bytes.
    let body = serde_json::to_vec(&serde_json::json!({ "path": "solo.md" })).unwrap();
    let response = server.handle(&envelope(&key, "POST", "/px1/fs/delete", &body, NOW, "r0"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["result"]["bytes"], 4);
    assert!(!ws.join("solo.md").exists());

    // A folder without a number is a refusal that hands the number back — not a guess, and not a 400: the caller asked
    // a reasonable question and the answer is a count.
    let blind = serde_json::to_vec(&serde_json::json!({ "path": "demo" })).unwrap();
    let response = server.handle(&envelope(&key, "POST", "/px1/fs/delete", &blind, NOW, "r2"), NOW);
    assert_eq!(response.status, 409, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["error"]["code"], "px1.fs.expect");
    assert!(ws.join("demo/one.md").exists(), "a refused act deleted something");

    let wrong = serde_json::to_vec(&serde_json::json!({ "path": "demo", "expect": 1 })).unwrap();
    let response = server.handle(&envelope(&key, "POST", "/px1/fs/delete", &wrong, NOW, "r3"), NOW);
    assert_eq!(response.status, 409, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["error"]["code"], "px1.fs.count_mismatch");
    assert!(ws.join("demo/one.md").exists(), "a refused act deleted something");

    let right = serde_json::to_vec(&serde_json::json!({ "path": "demo", "expect": 3 })).unwrap();
    let response = server.handle(&envelope(&key, "POST", "/px1/fs/delete", &right, NOW, "r4"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["result"]["files"], 2);
    assert_eq!(body_of(&response)["result"]["folders"], 2);
    assert!(!ws.join("demo").exists(), "the folder is still there");
    std::fs::remove_dir_all(&base).ok();
}

/// The one thing that did not merge: a request that carries a count is a request to take a folder, and it asks the
/// person even when the row is set to `auto`. "With my consent" and "while I am out" are different promises.
#[test]
fn a_folder_delete_asks_even_when_the_row_says_auto() {
    let base = temp_root("folders-ask");
    let root = std::fs::canonicalize(base.join("ws")).unwrap().to_string_lossy().to_string();
    let key = AgentKey::from_seed(&[7u8; 32]);
    let room = PairingRoom::already_paired("test agent".to_string(), key.public_bytes());
    let (notices, _inbox) = std::sync::mpsc::channel();
    let policy = Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write).allowing(Cap::Delete);
    // The row says auto, and the person at the desk says no. A folder still does not go, which is the proof it asked.
    let mut perms = ToolPerms::new();
    perms.set("fs.delete", Mode::Auto);
    let server = Server::new(
        kernel_over(&root, policy),
        room,
        SESSION,
        notices,
        Box::new(FakeHost::default()),
    )
    .answering_to(AskDesk::always(Answer::Deny), std::sync::Arc::new(std::sync::Mutex::new(perms)));
    let mut server = server;
    let ws = std::path::Path::new(&root);
    std::fs::create_dir_all(ws.join("demo")).unwrap();
    std::fs::write(ws.join("demo/one.md"), b"one").unwrap();

    let body = serde_json::to_vec(&serde_json::json!({ "path": "demo", "expect": 1 })).unwrap();
    let response = server.handle(&envelope(&key, "POST", "/px1/fs/delete", &body, NOW, "t1"), NOW);
    assert_eq!(response.status, 403, "{:?}", body_of(&response));
    assert!(ws.join("demo/one.md").exists(), "it went without asking");

    // A plain file under the same row does run, because the rule is about folders and not about the tool.
    let one = serde_json::to_vec(&serde_json::json!({ "path": "demo/one.md" })).unwrap();
    let response = server.handle(&envelope(&key, "POST", "/px1/fs/delete", &one, NOW, "t2"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn deleting_needs_the_delete_capability_and_not_merely_write() {
    let (mut server, key, base, _root) = server_for("nodelete", read_write_policy());
    let response = server.handle(&envelope(&key, "POST", "/px1/fs/delete", &read_body("hello.txt"), NOW, "n1"), NOW);
    assert_eq!(response.status, 403, "{:?}", body_of(&response));
    assert_eq!(body_of(&response)["error"]["code"], codes::POLICY_DENIED);
    std::fs::remove_dir_all(&base).ok();
}

/// An agent that asks what it can do gets the truth: the capabilities, the budget, the tools that exist, and the
/// machine's shape without anything about the person on it.
#[test]
fn a_session_can_say_what_it_is_capable_of() {
    let (mut server, key, base, _root) = server_for("self", read_write_policy());
    let response = server.handle(&envelope(&key, "GET", "/px1/self", b"", NOW, "n1"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    let answer = body_of(&response);
    let result = &answer["result"];
    assert_eq!(result["session"], SESSION);
    assert_eq!(result["state"], "admitted");
    assert_eq!(result["caps"]["read"], "allow");
    assert_eq!(result["caps"]["write"], "allow");
    assert_eq!(result["caps"]["delete"], "deny");
    assert_eq!(result["caps"]["net"], "deny");
    // The catalogue is the tools that exist, and it is not empty.
    let builtin = result["builtin"].as_array().expect("a list of built-in tools");
    assert!(builtin.len() >= 10, "{:?}", builtin);
    let names: Vec<&str> = builtin.iter().filter_map(|tool| tool["name"].as_str()).collect();
    for expected in ["fs.read", "fs.write", "fs.edit", "fs.stat", "fs.mkdir", "fs.delete", "self"] {
        assert!(names.contains(&expected), "{} is missing from {}", expected, names.join(", "));
    }
    assert!(result["left"].as_u64().unwrap_or(0) > 0);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn sys_info_says_what_the_machine_is_and_nothing_about_the_person_on_it() {
    let (mut server, key, base, _root) = server_for("sysinfo", read_write_policy());
    let response = server.handle(&envelope(&key, "GET", "/px1/sys/info", b"", NOW, "n1"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    let result = body_of(&response)["result"].clone();
    assert_eq!(result["os"], std::env::consts::OS);
    assert_eq!(result["arch"], std::env::consts::ARCH);
    assert!(result["cpus"].as_u64().unwrap_or(0) >= 1);
    // No path, no workspace name, no token, and no account name. The fields that exist are the ones listed here, so
    // a field added later has to be argued for in this line rather than arriving quietly.
    let mut keys: Vec<&str> = result.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["arch", "cpus", "host", "os"], "{:?}", keys);
    // The account name is the one thing this can leak by accident, so it is checked by name as well as by count.
    let account = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default();
    if !account.is_empty() {
        assert!(!body_of(&response).to_string().contains(&account), "the answer carried the account name");
    }
    std::fs::remove_dir_all(&base).ok();
}

/// The search tool, over the wire. The point of it existing is that an agent does not have to open a shell to find a
/// line, so the test is about the answer being usable: which file, which line, and the text.
#[test]
fn a_search_finds_a_line_and_says_which_file_it_was_in() {
    let (mut server, key, base, _root) = server_for("search", read_write_policy());
    let raw = envelope(
        &key,
        "POST",
        "/px1/fs/search",
        br#"{"path":"","needle":"hello"}"#,
        NOW,
        "n1",
    );
    let response = server.handle(&raw, NOW);
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    let hits = body["result"]["hits"].as_array().expect("hits");
    assert_eq!(hits.len(), 1, "{}", body);
    assert_eq!(hits[0]["path"], "hello.txt");
    assert_eq!(hits[0]["line"], 1);
    assert_eq!(hits[0]["text"], "hello from the workspace");
    assert_eq!(body["result"]["stopped_early"], false);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_search_for_nothing_is_refused_rather_than_answered_with_the_whole_folder() {
    let (mut server, key, base, _root) = server_for("search-empty", read_write_policy());
    let raw = envelope(&key, "POST", "/px1/fs/search", br#"{"path":"","needle":"  "}"#, NOW, "n1");
    let response = server.handle(&raw, NOW);
    assert_eq!(response.status, 400);
    assert_eq!(body_of(&response)["error"]["code"], "px1.search.empty");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_search_does_not_reach_a_file_the_policy_keeps_out() {
    let (mut server, key, base, root) = server_for("search-ignored", read_write_policy());
    // The same words in two files, one of them kept out. Only one may come back.
    std::fs::write(std::path::Path::new(&root).join("keep.txt"), b"the same words").unwrap();
    std::fs::write(std::path::Path::new(&root).join("kept-out.txt"), b"the same words").unwrap();
    server.kernel().set_ignores(vec!["kept-out.txt".to_string()]);

    let raw = envelope(&key, "POST", "/px1/fs/search", br#"{"path":"","needle":"same words"}"#, NOW, "n1");
    let response = server.handle(&raw, NOW);
    assert_eq!(response.status, 200);
    let hits = body_of(&response)["result"]["hits"].as_array().cloned().unwrap_or_default();
    assert_eq!(hits.len(), 1, "{:?}", hits);
    assert_eq!(hits[0]["path"], "keep.txt");
    std::fs::remove_dir_all(&base).ok();
}

/// `env.get` is the tool that stops an agent writing to `C:\Windows\Temp`, and the one that must never answer with a
/// token. Both halves are here.
#[test]
fn an_environment_variable_is_read_only_if_it_is_on_the_list() {
    let (mut server, key, base, _root) = server_for("env", read_write_policy_env());
    // A name that is certainly set, and that any agent needs to find a program.
    let raw = envelope(&key, "POST", "/px1/env/get", br#"{"name":"PATH"}"#, NOW, "n1");
    let response = server.handle(&raw, NOW);
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(body["result"]["name"], "PATH");
    assert!(!body["result"]["value"].as_str().unwrap_or("").is_empty());
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_variable_that_is_not_on_the_list_or_names_a_secret_is_refused() {
    let (mut server, key, base, _root) = server_for("env-refused", read_write_policy_env());
    for (at, (body, code)) in [
        (&br#"{"name":"USERPROFILE"}"#[..], "px1.env.not_allowed"),
        (br#"{"name":"GITHUB_TOKEN"}"#, "px1.env.secret_name"),
    ]
    .into_iter()
    .enumerate()
    {
        // A fresh nonce each time: a replay is a different refusal, and this test is not about that one.
        let raw = envelope(&key, "POST", "/px1/env/get", body, NOW, &format!("n{}", at));
        let response = server.handle(&raw, NOW);
        assert_eq!(response.status, 403, "{}", String::from_utf8_lossy(body));
        assert_eq!(body_of(&response)["error"]["code"], code);
    }
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn without_the_env_row_the_whole_thing_is_out_of_reach() {
    // The default session allows reading the workspace and nothing about the machine.
    let (mut server, key, base, _root) = server_for("env-denied", read_write_policy());
    let raw = envelope(&key, "POST", "/px1/env/get", br#"{"name":"PATH"}"#, NOW, "n1");
    let response = server.handle(&raw, NOW);
    assert_eq!(response.status, 403);
    assert_eq!(body_of(&response)["error"]["code"], codes::POLICY_DENIED);
    // And the list of names is not answered either, so an agent cannot map the machine by asking twice.
    let list = server.handle(&envelope(&key, "GET", "/px1/env", b"", NOW, "n2"), NOW);
    assert_eq!(list.status, 403);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn a_move_renames_over_the_wire_and_a_second_call_onto_the_same_name_is_a_conflict() {
    let (mut server, key, base, root) = server_for("move", read_write_policy());
    let raw = envelope(&key, "POST", "/px1/fs/move", br#"{"from":"hello.txt","to":"moved.txt"}"#, NOW, "n1");
    let response = server.handle(&raw, NOW);
    assert_eq!(response.status, 200, "{}", String::from_utf8_lossy(&response.body));
    assert!(std::path::Path::new(&root).join("moved.txt").is_file());
    assert!(!std::path::Path::new(&root).join("hello.txt").exists());

    // Moving something that is not there is a platform error, and moving onto a name that is taken is a conflict the
    // agent can see and fix.
    std::fs::write(std::path::Path::new(&root).join("other.txt"), b"other").unwrap();
    let onto = server.handle(
        &envelope(&key, "POST", "/px1/fs/move", br#"{"from":"other.txt","to":"moved.txt"}"#, NOW, "n2"),
        NOW,
    );
    assert_eq!(onto.status, 409);
    assert_eq!(body_of(&onto)["error"]["code"], "px1.fs.exists");
    std::fs::remove_dir_all(&base).ok();
}

/// The default session plus the two rows the environment tools need, and nothing else.
fn read_write_policy_env() -> Policy {
    Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write).allowing(Cap::Env)
}

// -------------------------------------------------------------------------------------------------------------
// The permission list: which tools run unasked, which wait for a person, and what a person can say.
// -------------------------------------------------------------------------------------------------------------

/// A server whose writes are under the test's control, with a desk the test answers itself.
fn permitted(tag: &str) -> (Server, AgentKey, AskDesk, std::path::PathBuf) {
    let base = temp_root(tag);
    let root = std::fs::canonicalize(base.join("ws")).unwrap().to_string_lossy().to_string();
    let key = AgentKey::from_seed(&[tag.len() as u8; 32]);
    let room = PairingRoom::already_paired("test agent".to_string(), key.public_bytes());
    let (notices, _inbox) = std::sync::mpsc::channel();
    let server = Server::new(kernel_over(&root, read_write_policy()), room, SESSION, notices, Box::new(FakeHost::default()));
    let (server, desk) = permitting(server, ToolPerms::new());
    (server, key, desk, base)
}

/// Answer the next ask, whichever thread is waiting on it, and give back the line the person was shown.
fn answer_next(desk: &AskDesk, answer: Answer) -> String {
    let (line, _detail) = answer_next_both(desk, answer);
    line
}

/// The same, keeping the second line as well: on a shell call a person reads two lines, and a test about the second
/// one has to be able to see it.
fn answer_next_both(desk: &AskDesk, answer: Answer) -> (String, Option<String>) {
    for _ in 0..600 {
        if let Some(ask) = desk.head() {
            let line = ask.line();
            let detail = ask.detail_line();
            assert!(desk.answer(ask.id, answer), "the ask was gone before it could be answered");
            return (line, detail);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("nothing was ever asked");
}

#[test]
fn a_write_waits_for_a_person_and_lands_when_they_say_yes() {
    let (mut server, key, desk, base) = permitted("perm-yes");
    let file = base.join("ws").join("made-by-a-person.txt");
    let wire = envelope(&key, "POST", "/px1/fs/write", &write_body("made-by-a-person.txt", "hello"), NOW, "p1");

    // The request is held, so it has to be made from another thread — exactly as a socket would.
    let waiting = std::thread::spawn(move || server.handle(&wire, NOW));
    let line = answer_next(&desk, Answer::Accept);
    assert_eq!(line, "fs.write wants to write made-by-a-person.txt");
    let response = waiting.join().unwrap();
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "hello");
}

#[test]
fn a_write_a_person_refused_does_not_happen_and_the_agent_is_told_that_a_person_said_no() {
    let (mut server, key, desk, base) = permitted("perm-no");
    let file = base.join("ws").join("refused.txt");
    let wire = envelope(&key, "POST", "/px1/fs/write", &write_body("refused.txt", "hello"), NOW, "p2");
    let waiting = std::thread::spawn(move || server.handle(&wire, NOW));
    let line = answer_next(&desk, Answer::Deny);
    assert_eq!(line, "fs.write wants to write refused.txt");
    let response = waiting.join().unwrap();
    assert_eq!(response.status, 403);
    let body = body_of(&response);
    assert_eq!(body["error"]["code"], codes::POLICY_DENIED);
    assert_eq!(body["error"]["detail"], "fs.write: the person at the window refused this");
    assert!(!file.exists(), "a refused write must not have happened");
}

#[test]
fn a_refusal_with_a_note_carries_the_persons_sentence_to_the_agent() {
    let (mut server, key, desk, base) = permitted("perm-note");
    let wire = envelope(&key, "POST", "/px1/fs/write", &write_body("generated.json", "{}"), NOW, "p3");
    let waiting = std::thread::spawn(move || server.handle(&wire, NOW));
    answer_next(&desk, Answer::DenyNote("that file is generated; change the source instead".to_string()));
    let response = waiting.join().unwrap();
    let body = body_of(&response);
    assert_eq!(body["error"]["code"], codes::POLICY_DENIED);
    assert_eq!(
        body["error"]["detail"],
        "fs.write: the person at the window said no: that file is generated; change the source instead"
    );
    // The request itself was fine, so the hint says so: an agent that reads only the code would try a different path.
    assert!(body["error"]["hint"].as_str().unwrap_or("").contains("said why"), "{:?}", body["error"]);
    assert!(!base.join("ws").join("generated.json").exists());
}

#[test]
fn a_tool_somebody_set_to_auto_runs_without_asking_anybody() {
    let (mut server, key, desk, base) = permitted("perm-auto");
    {
        let perms = server.perms();
        let mut perms = perms.lock().unwrap();
        perms.set("fs.write", proxtrace_core::perm::Mode::Auto);
    }
    let wire = envelope(&key, "POST", "/px1/fs/write", &write_body("unasked.txt", "quiet"), NOW, "p4");
    let response = server.handle(&wire, NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    assert!(desk.head().is_none(), "an auto tool must not leave a question behind");
    assert_eq!(std::fs::read_to_string(base.join("ws").join("unasked.txt")).unwrap(), "quiet");
}

#[test]
fn a_tool_set_to_deny_does_not_run_and_nobody_is_asked() {
    let (mut server, key, desk, base) = permitted("perm-deny");
    {
        let perms = server.perms();
        let mut perms = perms.lock().unwrap();
        perms.set("fs.delete", proxtrace_core::perm::Mode::Deny);
    }
    let file = base.join("ws").join("keep.txt");
    std::fs::write(&file, "keep").unwrap();
    let wire = envelope(&key, "POST", "/px1/fs/delete", &read_body("keep.txt"), NOW, "p5");
    let response = server.handle(&wire, NOW);
    assert_eq!(response.status, 403);
    let body = body_of(&response);
    assert_eq!(body["error"]["code"], codes::POLICY_DENIED);
    assert!(body["error"]["detail"].as_str().unwrap_or("").contains("set to deny"));
    assert!(file.exists(), "a denied delete must not have happened");
    assert!(desk.head().is_none(), "deny is not a question");
}

#[test]
fn reading_is_never_a_question() {
    let (mut server, key, desk, _base) = permitted("perm-read");
    std::fs::write(_base.join("ws").join("readme.md"), "the text").unwrap();
    let response = server.handle(&envelope(&key, "POST", "/px1/fs/read", &read_body("readme.md"), NOW, "p6"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    assert!(desk.head().is_none(), "reading is what an agent is for; asking about it trains people to say yes");
}

#[test]
fn a_question_nobody_answers_becomes_a_refusal_that_says_so() {
    // A desk with nobody behind it is the case of a server started by a script. The write must not happen, and the
    // sentence must say why, so the record never shows a silent yes where a person is claimed to be.
    let base = temp_root("perm-nobody");
    let root = std::fs::canonicalize(base.join("ws")).unwrap().to_string_lossy().to_string();
    let key = AgentKey::from_seed(&[3u8; 32]);
    let room = PairingRoom::already_paired("test agent".to_string(), key.public_bytes());
    let (notices, _inbox) = std::sync::mpsc::channel();
    let mut server = Server::new(kernel_over(&root, read_write_policy()), room, SESSION, notices, Box::new(FakeHost::default()));
    let wire = envelope(&key, "POST", "/px1/fs/write", &write_body("nobody.txt", "x"), NOW, "p7");
    let response = server.handle(&wire, NOW);
    assert_eq!(response.status, 403);
    assert!(body_of(&response)["error"]["detail"]
        .as_str()
        .unwrap_or("")
        .contains("nobody is at the window"));
    assert!(!base.join("ws").join("nobody.txt").exists());
}

#[test]
fn the_question_names_the_file_so_the_person_can_answer_it() {
    let (mut server, key, desk, _base) = permitted("perm-names");
    let wire = envelope(&key, "POST", "/px1/fs/delete", &read_body("notes/todo.md"), NOW, "p8");
    let waiting = std::thread::spawn(move || server.handle(&wire, NOW));
    let line = answer_next(&desk, Answer::Deny);
    assert_eq!(line, "fs.delete wants to delete notes/todo.md");
    let response = waiting.join().unwrap();
    // The path is refused by the folder before it is ever deleted, and that is a different refusal with a different
    // code: the person answered, and the answer was not the reason it did not happen.
    assert_eq!(response.status, 403);
}

#[test]
fn a_question_does_not_stop_the_rest_of_the_window_from_working() {
    // The bug this pins, found by being the agent on the far end: while a write was waiting for a person, the whole
    // app stopped answering — the window could not even draw, because drawing read through the server's lock, and
    // the accept loop was holding it. A person who cannot see the question cannot answer it, so the app was stuck
    // until the two-minute timeout expired.
    let (mut server, key, desk, _base) = permitted("perm-not-blocking");
    let write = envelope(&key, "POST", "/px1/fs/write", &write_body("blocked.txt", "x"), NOW, "q1");
    let held = std::thread::spawn(move || server.handle(&write, NOW));
    // Wait until it is genuinely holding.
    for _ in 0..600 {
        if desk.head().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let ask = desk.head().expect("the write should be waiting for a person");

    // The desk is what the window answers with, and answering it needs nothing the held request is holding.
    let (send, recv) = std::sync::mpsc::channel();
    let answering = desk.clone();
    std::thread::spawn(move || {
        send.send(answering.answer(ask.id, Answer::Deny)).unwrap();
    });
    assert!(recv.recv_timeout(std::time::Duration::from_secs(5)).unwrap(), "the answer did not land");
    assert_eq!(held.join().unwrap().status, 403);
}

#[test]
fn two_questions_are_asked_one_at_a_time_oldest_first() {
    // Not a queue of screens: a second question waits its turn rather than appearing beside the first, because two
    // questions at once is a person answering the second one blind.
    let (server, key, desk, base) = permitted("perm-two");
    std::fs::write(base.join("ws").join("one.txt"), "one").unwrap();
    let first = envelope(&key, "POST", "/px1/fs/write", &write_body("one.txt", "changed"), NOW, "t1");
    let second = envelope(&key, "POST", "/px1/fs/write", &write_body("two.txt", "new"), NOW, "t2");
    let server = std::sync::Arc::new(std::sync::Mutex::new(server));
    let a = server.clone();
    let b = server.clone();
    let one = std::thread::spawn(move || a.lock().unwrap().handle(&first, NOW));
    for _ in 0..600 {
        if desk.head().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let two = std::thread::spawn(move || b.lock().unwrap().handle(&second, NOW));
    // The first question is still the one on the screen: the second cannot appear until it is answered.
    std::thread::sleep(std::time::Duration::from_millis(150));
    let head = desk.head().expect("one question should be up");
    assert_eq!(head.summary, "write one.txt");
    assert!(desk.answer(head.id, Answer::Accept));
    assert_eq!(one.join().unwrap().status, 200);
    for _ in 0..600 {
        match desk.head() {
            Some(ask) if ask.summary == "write two.txt" => break,
            _ => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
    let next = desk.head().expect("the second question should follow the first");
    assert_eq!(next.summary, "write two.txt");
    assert!(desk.answer(next.id, Answer::Accept));
    assert_eq!(two.join().unwrap().status, 200);
}

// -------------------------------------------------------------------------------------------------------------
// Admission: a correct code gets an agent to the door, and a person decides whether it comes in.
// -------------------------------------------------------------------------------------------------------------

#[test]
fn a_correct_code_is_not_enough_when_a_person_still_has_to_let_the_agent_in() {
    use proxtrace_core::perm::Admission;
    let (server, key, inbox, _base, root) = unpaired("admit-manual");
    let desk = AskDesk::attended();
    let admission = std::sync::Arc::new(std::sync::Mutex::new(Admission::Manual));
    let mut server = server.answering_to(desk.clone(), std::sync::Arc::new(std::sync::Mutex::new(ToolPerms::new())));
    server = server.admitting(admission);

    // Ask, and take the code off the screen the way a person would.
    let response = server.handle(&pair_envelope(&key, "/px1/pair/begin", br#"{"name":"guest"}"#, "a1"), NOW);
    assert_eq!(response.status, 200, "{:?}", body_of(&response));
    let code = match inbox.recv().expect("a notice") {
        Notice::Asking { code, .. } => code,
        other => panic!("expected a code, got {:?}", other),
    };
    // The proof waits for a person now, so it goes on its own thread.
    let server = std::sync::Arc::new(std::sync::Mutex::new(server));
    let holder = server.clone();
    let wire = pair_envelope(&key, "/px1/pair/prove", format!(r#"{{"code":"{}"}}"#, code).as_bytes(), "a2");
    let waiting = std::thread::spawn(move || holder.lock().unwrap().handle(&wire, NOW));
    let ask = loop {
        if let Some(ask) = desk.head() {
            break ask;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(ask.tool, "pair");
    assert_eq!(ask.line(), "pair wants to let guest in");
    assert!(desk.answer(ask.id, Answer::DenyNote("not this one".to_string())));
    let refused = waiting.join().unwrap();
    assert_eq!(refused.status, 403);
    let body = body_of(&refused);
    assert_eq!(body["error"]["code"], codes::POLICY_DENIED);
    assert!(body["error"]["detail"].as_str().unwrap_or("").contains("not this one"), "{:?}", body["error"]);
    // And nothing was admitted: the folder is not open to that key.
    let after = server.lock().unwrap().handle(&envelope(&key, "POST", "/px1/fs/list", &read_body("."), NOW, "a3"), NOW);
    assert_eq!(after.status, 401, "a refused agent was let in: {:?}", body_of(&after));
    let _ = root;
}

#[test]
fn a_person_letting_the_agent_in_admits_it_with_the_code_it_proved() {
    use proxtrace_core::perm::Admission;
    let (server, key, inbox, base, root) = unpaired("admit-yes");
    let desk = AskDesk::attended();
    let mut server = server
        .answering_to(desk.clone(), std::sync::Arc::new(std::sync::Mutex::new(ToolPerms::new())))
        .admitting(std::sync::Arc::new(std::sync::Mutex::new(Admission::Manual)));
    server.handle(&pair_envelope(&key, "/px1/pair/begin", br#"{"name":"guest"}"#, "b1"), NOW);
    let code = match inbox.recv().expect("a notice") {
        Notice::Asking { code, .. } => code,
        other => panic!("expected a code, got {:?}", other),
    };
    let server = std::sync::Arc::new(std::sync::Mutex::new(server));
    let wire = pair_envelope(&key, "/px1/pair/prove", format!(r#"{{"code":"{}"}}"#, code).as_bytes(), "b2");
    let holder = server.clone();
    let waiting = std::thread::spawn(move || holder.lock().unwrap().handle(&wire, NOW));
    for _ in 0..600 {
        if desk.head().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let ask = desk.head().expect("a person should be asked");
    assert!(desk.answer(ask.id, Answer::Accept));
    let admitted = waiting.join().unwrap();
    assert_eq!(admitted.status, 200, "{:?}", body_of(&admitted));
    assert_eq!(body_of(&admitted)["result"]["state"], "admitted");
    assert!(body_of(&admitted)["result"]["session"].is_string(), "the session id is how the agent signs");
    let listed = server.lock().unwrap().handle(&envelope(&key, "POST", "/px1/fs/list", &read_body("."), NOW, "b3"), NOW);
    assert_eq!(listed.status, 200, "{:?}", body_of(&listed));
    let _ = (base, root);
}

#[test]
fn a_folder_that_said_auto_admits_on_the_code_alone_and_asks_nobody() {
    use proxtrace_core::perm::Admission;
    let (server, key, inbox, _base, _root) = unpaired("admit-auto");
    let desk = AskDesk::attended();
    let mut server = server
        .answering_to(desk.clone(), std::sync::Arc::new(std::sync::Mutex::new(ToolPerms::new())))
        .admitting(std::sync::Arc::new(std::sync::Mutex::new(Admission::Auto)));
    server.handle(&pair_envelope(&key, "/px1/pair/begin", br#"{"name":"guest"}"#, "c1"), NOW);
    let code = match inbox.recv().expect("a notice") {
        Notice::Asking { code, .. } => code,
        other => panic!("expected a code, got {:?}", other),
    };
    let proved = server.handle(
        &pair_envelope(&key, "/px1/pair/prove", format!(r#"{{"code":"{}"}}"#, code).as_bytes(), "c2"),
        NOW,
    );
    assert_eq!(proved.status, 200, "{:?}", body_of(&proved));
    assert!(desk.head().is_none(), "auto means auto: nobody should have been asked");
}

/// 2.1.0. The question about a tool call has to say what the call is. `pwsh` is the reason: a person being asked to
/// allow "run pwsh run" is being asked nothing they can answer, and the whole safety of that tool is that the question
/// is worth reading.
#[test]
fn a_tool_call_question_names_the_argument_that_decides_what_it_is() {
    let (mut server, key, desk, base) = permitted("tools-question");
    let body = call_body(
        "pwsh",
        "run",
        serde_json::json!({
            "command": "Remove-Item -Recurse -Force ./src",
            "explain": "deletes the source folder and everything in it so the tree can be re-created",
        }),
    );
    let wire = envelope(&key, "POST", "/px1/tools/call", &body, NOW, "q1");
    let waiting = std::thread::spawn(move || server.handle(&wire, NOW));
    let line = answer_next(&desk, Answer::Deny);
    assert_eq!(line, "tools.call wants to run pwsh: Remove-Item -Recurse -Force ./src", "{}", line);
    let response = waiting.join().unwrap();
    assert_eq!(response.status, 403, "{:?}", body_of(&response));
    std::fs::remove_dir_all(&base).ok();
}

/// 2.2.0. A shell call has to say what it does. The person being asked to approve arbitrary code is the one who pays
/// for a command they did not understand, so the refusal happens before the question rather than after it.
#[test]
fn a_shell_call_without_an_explanation_is_refused_and_nobody_is_asked() {
    let (mut server, key, desk, base) = permitted("tools-unexplained");
    let body = call_body("pwsh", "run", serde_json::json!({ "command": "Remove-Item -Recurse ." }));
    let response = server.handle(&envelope(&key, "POST", "/px1/tools/call", &body, NOW, "e1"), NOW);
    assert_eq!(response.status, 400, "{:?}", body_of(&response));
    let said = body_of(&response).to_string();
    assert!(said.contains("px1.pwsh.no_explanation"), "{}", said);
    assert!(said.contains("did not say what the command does"), "{}", said);
    assert!(desk.head().is_none(), "a person was asked about a command whose purpose nobody had been told");
    std::fs::remove_dir_all(&base).ok();
}

/// And when it does explain itself, the question carries both lines: the command, and the agent's claim about it. The
/// claim is the agent's words on the wire, not the app's summary of them.
#[test]
fn an_explained_shell_call_shows_the_command_and_the_agents_own_sentence() {
    let (mut server, key, desk, base) = permitted("tools-explained");
    let said = "lists the build folder so I can see what the last run produced";
    let body = call_body(
        "pwsh",
        "run",
        serde_json::json!({ "command": "Get-ChildItem .\\build", "explain": said }),
    );
    let wire = envelope(&key, "POST", "/px1/tools/call", &body, NOW, "e2");
    let waiting = std::thread::spawn(move || server.handle(&wire, NOW));
    let (line, detail) = answer_next_both(&desk, Answer::Deny);
    assert_eq!(line, "tools.call wants to run pwsh: Get-ChildItem .\\build", "{}", line);
    assert_eq!(detail.as_deref(), Some(format!("it says: {}", said).as_str()));
    let response = waiting.join().unwrap();
    assert_eq!(response.status, 403, "{:?}", body_of(&response));
    std::fs::remove_dir_all(&base).ok();
}

/// A long command is shortened rather than allowed to fill the window: a question nobody can read to the end is a
/// question answered by pressing the first key that closes it.
#[test]
fn a_long_argument_is_shortened_with_an_ellipsis() {
    let (mut server, key, desk, base) = permitted("tools-question-long");
    let long = "x".repeat(500);
    let body = call_body("pwsh", "run", serde_json::json!({ "command": long, "explain": "does something long" }));
    let wire = envelope(&key, "POST", "/px1/tools/call", &body, NOW, "q2");
    let waiting = std::thread::spawn(move || server.handle(&wire, NOW));
    let line = answer_next(&desk, Answer::Deny);
    assert!(line.ends_with('…'), "{}", line);
    // A shell command is allowed more of the question than a path is, because "Remove-Item -Recurse .\build -Force
    // -ErrorAction Stop" is past the old limit and a command cut in the middle is a command nobody can judge. It is
    // still bounded, and the window cuts it to its own width after this.
    assert!(line.chars().count() < 200, "the question is {} characters long", line.chars().count());
    let _ = waiting.join().unwrap();
    std::fs::remove_dir_all(&base).ok();
}

/// 2.1.1. A tool call is judged by the name of the tool, so two tools can have two answers. Before this, every
/// program shared one row and the seven tools that shipped in 2.1.0 had no row at all.
#[test]
fn two_tools_can_have_two_answers_because_the_gate_asks_about_the_tool_by_name() {
    let host = FakeHost::with(FIND);
    let (server, key, _lines, base, _root) = server_with("perm_per_tool", read_write_policy(), host);
    let (mut server, _desk) = permitting(server, ToolPerms::new());
    {
        let held = server.perms();
        let mut perms = held.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // `find` runs without asking and `pwsh` is refused outright: one row each, and the two disagree.
        perms.set("find", Mode::Auto);
        perms.set("pwsh", Mode::Deny);
    }
    let allowed = call_body("find", "grep", serde_json::json!({ "text": "TODO" }));
    let response = server.handle(&envelope(&key, "POST", "/px1/tools/call", &allowed, NOW, "t1"), NOW);
    assert_eq!(response.status, 200, "find was caught by a rule about pwsh: {:?}", body_of(&response));

    let refused = call_body("pwsh", "run", serde_json::json!({ "command": "Get-Location" }));
    let response = server.handle(&envelope(&key, "POST", "/px1/tools/call", &refused, NOW, "t2"), NOW);
    assert_eq!(response.status, 403, "{:?}", body_of(&response));
    let said = body_of(&response).to_string();
    assert!(said.contains("pwsh is set to deny"), "the refusal named the route rather than the tool: {}", said);
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn chat_signed_roundtrip_replay_tampering_and_pause() {
    let (mut server, key, base, _root) = server_for("chat", read_write_policy());
    let chat = server.chat();
    chat.lock().unwrap().send("Bonjour, vérifie les accents.".into()).unwrap();
    let poll = envelope(&key, "POST", "/px1/chat/poll", br#"{"after":0}"#, NOW, "chat-poll");
    let response = server.handle(&poll, NOW);
    assert_eq!(response.status, 200);
    assert_eq!(body_of(&response)["result"]["messages"][0]["text"], "Bonjour, vérifie les accents.");
    assert_eq!(server.handle(&poll, NOW).status, 401);
    let reply = envelope(&key, "POST", "/px1/chat/send", "{\"text\":\"Reçu, je vérifie.\"}".as_bytes(), NOW, "chat-reply");
    assert_eq!(server.handle(&reply, NOW).status, 200);
    assert_eq!(chat.lock().unwrap().drain(), vec!["Reçu, je vérifie."]);
    let ack = envelope(&key, "POST", "/px1/chat/poll", br#"{"after":1}"#, NOW, "chat-ack");
    assert_eq!(body_of(&server.handle(&ack, NOW))["result"]["messages"], serde_json::json!([]));
    let mut tampered = envelope(&key, "POST", "/px1/chat/poll", br#"{"after":0}"#, NOW, "chat-tamper");
    *tampered.last_mut().unwrap() = b' ';
    assert_eq!(server.handle(&tampered, NOW).status, 401);
    let escape = envelope(&key, "POST", "/px1/chat/send", br#"{"text":"\u001b[2J"}"#, NOW, "chat-escape");
    assert_eq!(server.handle(&escape, NOW).status, 400);
    server.kernel().set_state(State::Paused);
    let paused = envelope(&key, "POST", "/px1/chat/poll", br#"{"after":1}"#, NOW, "chat-paused");
    assert_eq!(server.handle(&paused, NOW).status, 403);
    std::fs::remove_dir_all(base).ok();
}

fn host_body(timeout_ms: u64) -> Vec<u8> {
    #[cfg(windows)]
    let (program, args) = (std::path::PathBuf::from(std::env::var("SystemRoot").unwrap()).join("System32/cmd.exe"), vec!["/D", "/C", "echo host-ok & exit 7"]);
    #[cfg(not(windows))]
    let (program, args) = (std::path::PathBuf::from("/bin/sh"), vec!["-c", "echo host-ok; exit 7"]);
    serde_json::to_vec(&serde_json::json!({"program":program,"args":args,"cwd":std::env::temp_dir(),"privilege":"user","timeout_ms":timeout_ms,"explain":"print a fixed test message and return 7"})).unwrap()
}

#[test]
fn host_disabled_by_default_and_revoked_approval_cannot_be_reused() {
    let (mut server, key, base, _) = server_for("host-epoch", read_write_policy());
    let raw = envelope(&key, "POST", "/px1/host/exec", &host_body(5000), NOW, "host-disabled");
    assert_eq!(server.handle(&raw, NOW).status, 403);
    let host = server.host();
    host.lock().unwrap().grant().unwrap();
    let raw = envelope(&key, "POST", "/px1/host/exec", &host_body(5000), NOW, "host-approved");
    let checked = server.precheck(&raw, NOW).ok().unwrap();
    assert!(server.gate(&checked, NOW).is_none());
    host.lock().unwrap().revoke();
    host.lock().unwrap().grant().unwrap();
    assert_eq!(server.answer(checked, NOW).status, 403);
    assert!(host.lock().unwrap().status()["job"].is_null());
    std::fs::remove_dir_all(base).ok();
}

#[test]
fn host_always_asks_and_signed_command_returns_real_output() {
    let (mut server, key, base, _) = server_for("host-real", read_write_policy());
    server.host().lock().unwrap().grant().unwrap();
    let raw = envelope(&key, "POST", "/px1/host/exec", &host_body(5000), NOW, "host-exec");
    let checked = server.precheck(&raw, NOW).ok().unwrap();
    let deny = AskDesk::always(Answer::Deny);
    assert!(proxtrace_server::gate(&checked, &server.modes(), &deny, NOW).is_some());
    assert!(server.host().lock().unwrap().status()["job"].is_null());
    assert!(server.gate(&checked, NOW).is_none());
    let response = server.answer(checked, NOW);
    if proxtrace_platform::controlled::elevated().unwrap() {
        assert_eq!(response.status, 403, "an elevated host must not accept remote execution");
    } else {
        assert_eq!(response.status, 200, "{:?}", body_of(&response));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let raw = envelope(&key, "GET", "/px1/host/status", b"", NOW, &format!("host-poll-{:?}", std::time::Instant::now()));
            let status = body_of(&server.handle(&raw, NOW));
            if status["result"]["job"]["state"] == "finished" {
                assert_eq!(status["result"]["job"]["code"], 7);
                assert_eq!(status["result"]["job"]["audit_completion"], true);
                assert!(status["result"]["job"]["stdout"].as_str().unwrap().contains("host-ok"));
                break;
            }
            assert!(std::time::Instant::now() < deadline, "command failed to finish");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    std::fs::remove_dir_all(base).ok();
}

#[test]
fn host_full_mode_bypasses_asks_but_not_revocation_or_privilege() {
    let (mut server, key, base, _) = server_for("host-auto", read_write_policy());
    let host = server.host();
    host.lock().unwrap().activate(proxtrace_core::access::Grant::full(30, false).unwrap()).unwrap();
    let raw = envelope(&key, "POST", "/px1/host/exec", &host_body(5000), NOW, "auto-stale");
    let checked = server.precheck(&raw, NOW).ok().unwrap();
    let deny = AskDesk::always(Answer::Deny);
    assert!(proxtrace_server::gate(&checked, &server.modes(), &deny, NOW).is_none());
    host.lock().unwrap().revoke();
    assert_eq!(server.answer(checked, NOW).status, 403);
    host.lock().unwrap().activate(proxtrace_core::access::Grant::full(30, false).unwrap()).unwrap();
    let raw = envelope(&key, "POST", "/px1/host/exec", &host_body(5000), NOW, "auto-real");
    let checked = server.precheck(&raw, NOW).ok().unwrap();
    assert!(proxtrace_server::gate(&checked, &server.modes(), &deny, NOW).is_none());
    let response = server.answer(checked, NOW);
    let elevated = proxtrace_platform::controlled::elevated().unwrap();
    assert_eq!(response.status, if elevated { 403 } else { 200 });
    if !elevated {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let status = host.lock().unwrap().status();
            if status["job"]["state"] == "finished" {
                assert_eq!(status["job"]["code"], 7);
                assert_eq!(status["job"]["audit_completion"], true);
                assert!(status["job"]["stdout"].as_str().unwrap().contains("host-ok"));
                break;
            }
            assert!(std::time::Instant::now() < deadline, "automatic command did not complete");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    host.lock().unwrap().revoke();
    std::fs::remove_dir_all(base).ok();
}

#[test]
fn host_desktop_requires_distinct_grants_and_invalidates_stale_tickets() {
    let (mut server, key, base, _) = server_for("host-desktop", read_write_policy());
    let host = server.host();
    let body = br#"{"action":"capture"}"#;
    let raw = envelope(&key, "POST", "/px1/host/desktop", body, NOW, "desk-off");
    assert_eq!(server.handle(&raw, NOW).status, 403);
    host.lock().unwrap().grant().unwrap();
    let raw = envelope(&key, "POST", "/px1/host/desktop", body, NOW, "desk-exec-only");
    assert_eq!(server.handle(&raw, NOW).status, 403);
    host.lock().unwrap().activate(proxtrace_core::access::Grant::supervised(60, "observe", false).unwrap()).unwrap();
    let raw = envelope(&key, "POST", "/px1/host/desktop", body, NOW, "desk-ask");
    let checked = server.precheck(&raw, NOW).ok().unwrap();
    assert!(proxtrace_server::gate(&checked, &server.modes(), &AskDesk::always(Answer::Deny), NOW).is_some());
    host.lock().unwrap().activate(proxtrace_core::access::Grant::full(60, false).unwrap()).unwrap();
    let raw = envelope(&key, "POST", "/px1/host/desktop", body, NOW, "desk-auto");
    let checked = server.precheck(&raw, NOW).ok().unwrap();
    assert!(proxtrace_server::gate(&checked, &server.modes(), &AskDesk::always(Answer::Deny), NOW).is_none());
    host.lock().unwrap().revoke();
    assert_eq!(server.answer(checked, NOW).status, 403);
    std::fs::remove_dir_all(base).ok();
}

#[test]
fn host_lease_caps_a_running_command_even_without_the_ui_pump() {
    if proxtrace_platform::controlled::elevated().unwrap() { return; }
    let (mut server, key, base, _) = server_for("host-lease-timeout", read_write_policy());
    let host = server.host();
    host.lock().unwrap().activate(proxtrace_core::access::Grant::full(1, false).unwrap()).unwrap();
    let mut body: serde_json::Value = serde_json::from_slice(&host_body(5000)).unwrap();
    #[cfg(windows)]
    { body["args"] = serde_json::json!(["/D", "/C", "ping -n 6 127.0.0.1 >nul"]); }
    #[cfg(not(windows))]
    { body["args"] = serde_json::json!(["-c", "sleep 5"]); }
    let body = serde_json::to_vec(&body).unwrap();
    let raw = envelope(&key, "POST", "/px1/host/exec", &body, NOW, "lease-running");
    let checked = server.precheck(&raw, NOW).ok().unwrap();
    assert!(proxtrace_server::gate(&checked, &server.modes(), &AskDesk::always(Answer::Deny), NOW).is_none());
    assert_eq!(server.answer(checked, NOW).status, 200);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        let status = host.lock().unwrap().status();
        if status["job"]["state"] == "finished" {
            assert_eq!(status["job"]["timed_out"], true);
            assert!(host.lock().unwrap().ticket().is_none());
            break;
        }
        assert!(std::time::Instant::now() < deadline, "lease failed to bound the process");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    std::fs::remove_dir_all(base).ok();
}

#[test]
fn host_mission_metadata_remains_authenticated_replay_safe_and_session_gated() {
    let (mut server, key, base, _) = server_for("host-mission-meta", read_write_policy());
    let host = server.host();
    host.lock().unwrap().grant().unwrap();
    host.lock().unwrap().revoke();
    let raw = envelope(&key, "GET", "/px1/host/mission", b"", NOW, "mission-read");
    let response = server.handle(&raw, NOW);
    assert_eq!(response.status, 200);
    let result = body_of(&response);
    assert!(result["result"]["total_events"].as_u64().unwrap() >= 2);
    assert_eq!(result["result"]["persistent"], false);
    assert_eq!(server.handle(&raw, NOW).status, 401);
    server.kernel().set_state(State::Paused);
    let raw = envelope(&key, "GET", "/px1/host/mission", b"", NOW, "mission-paused");
    assert_eq!(server.handle(&raw, NOW).status, 403);
    std::fs::remove_dir_all(base).ok();
}

#[test]
fn host_window_observation_does_not_grant_focus_or_keyboard() {
    let (mut server, key, base, _) = server_for("host-observe-only", read_write_policy());
    server.host().lock().unwrap().activate(proxtrace_core::access::Grant::supervised(60, "observe=auto", false).unwrap()).unwrap();
    for (nonce, body) in [("focus-denied", br#"{"action":"focus","window":123}"#.as_slice()), ("keys-denied", br#"{"action":"shortcut","keys":"ctrl+l"}"#.as_slice())] {
        let raw = envelope(&key, "POST", "/px1/host/desktop", body, NOW, nonce);
        assert_eq!(server.handle(&raw, NOW).status, 403);
    }
    let raw = envelope(&key, "POST", "/px1/host/desktop", br#"{"action":"windows"}"#, NOW, "windows-auto");
    let checked = server.precheck(&raw, NOW).ok().unwrap();
    assert!(proxtrace_server::gate(&checked, &server.modes(), &AskDesk::always(Answer::Deny), NOW).is_none());
    server.host().lock().unwrap().revoke();
    assert_eq!(server.answer(checked, NOW).status, 403);
    std::fs::remove_dir_all(base).ok();
}

#[test]
fn host_interactive_signed_input_returns_real_output_and_revokes_pending_lines() {
    let (mut server, key, base, _) = server_for("host-interactive", read_write_policy());
    let host = server.host();
    host.lock().unwrap().activate(proxtrace_core::access::Grant::full(30, false).unwrap()).unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&host_body(10000)).unwrap();
    value["interactive"] = serde_json::json!(true);
    #[cfg(windows)]
    { value["args"] = serde_json::json!(["/D", "/C", "set /p value="]); }
    #[cfg(not(windows))]
    { value["args"] = serde_json::json!(["-c", "read line; printf 'received:%s' \"$line\""]); }
    let body = serde_json::to_vec(&value).unwrap();
    let raw = envelope(&key, "POST", "/px1/host/exec", &body, NOW, "interactive-start");
    let response = server.handle(&raw, NOW);
    if proxtrace_platform::controlled::elevated().unwrap() { assert_eq!(response.status, 403); return; }
    assert_eq!(response.status, 200);
    let job = body_of(&response)["result"]["job"].as_u64().unwrap();
    let input = serde_json::to_vec(&serde_json::json!({"job":job,"text":"private-test-line"})).unwrap();
    let raw = envelope(&key, "POST", "/px1/host/input", &input, NOW, "interactive-send");
    assert_eq!(server.handle(&raw, NOW).status, 202);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let status = host.lock().unwrap().status();
        if status["job"]["state"] == "finished" {
            #[cfg(not(windows))]
            assert!(status["job"]["stdout"].as_str().unwrap().contains("received:private-test-line"));
            break;
        }
        assert!(std::time::Instant::now() < deadline); std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!host.lock().unwrap().mission().to_string().contains("private-test-line"));
    let raw = envelope(&key, "POST", "/px1/host/input", &input, NOW, "interactive-stale");
    let checked = server.precheck(&raw, NOW).ok().unwrap();
    host.lock().unwrap().revoke();
    assert_eq!(server.answer(checked, NOW).status, 403);
    std::fs::remove_dir_all(base).ok();
}

#[test]
fn host_uia_invoke_needs_input_and_observation_cannot_send_process_input() {
    let (mut server, key, base, _) = server_for("host-uia-grants", read_write_policy());
    server.host().lock().unwrap().activate(proxtrace_core::access::Grant::supervised(60, "observe=auto", false).unwrap()).unwrap();
    for (nonce, body) in [("uia-invoke-deny", br#"{"action":"accessibility_invoke","window":123,"runtime_id":[1,2]}"#.as_slice()), ("uia-guard-deny", br#"{"action":"text","text":"x"}"#.as_slice())] {
        assert_eq!(server.handle(&envelope(&key, "POST", "/px1/host/desktop", body, NOW, nonce), NOW).status, 403);
    }
    let raw = envelope(&key, "POST", "/px1/host/input", br#"{"job":1,"text":"x"}"#, NOW, "uia-no-exec");
    assert_eq!(server.handle(&raw, NOW).status, 403);
    std::fs::remove_dir_all(base).ok();
}
