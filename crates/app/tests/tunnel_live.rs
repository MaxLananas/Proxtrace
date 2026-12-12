//! The public road, once, by hand.
//!
//! Every other test in this repository talks to the app over loopback. This one does not: it starts the app with a
//! real tunnel helper, waits for a `*.trycloudflare.com` address, and then reaches that address from the outside
//! through Cloudflare, the way an agent on another machine would.
//!
//! It is `#[ignore]`d for two reasons, and both are honest ones. It needs the internet, so it is not a test a build
//! machine can promise. And it needs a real `cloudflared`, which the app can now fetch for itself with
//! `proxtrace helper add` — so the test uses the installed helper when there is one and skips when there is not.
//!
//! Run it with:
//!
//! ```text
//! proxtrace helper add                                   # once, fetches Cloudflare's own release
//! cargo test -p proxtrace-app --test tunnel_live -- --ignored --nocapture
//! ```
//!
//! Requests are sent with `curl` rather than by hand, because https is the whole point and this repository has no TLS
//! client of its own. That is the same trade the app makes in `source.rs`, for the same reason.

use proxtrace_core::auth::{b64_encode, AgentKey, SignedRequest};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn proxtrace() -> &'static str {
    env!("CARGO_BIN_EXE_proxtrace")
}

fn app_dir() -> std::path::PathBuf {
    let dir = std::env::var("PROXTRACE_APP_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".proxtrace"));
    dir
}

fn installed_helper(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let name = if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" };
    let path = dir.join("helper").join(name);
    path.exists().then_some(path)
}

/// One signed request, sent through curl so that https is really https.
///
/// Attempted more than once, because a public tunnel is a real network: an edge that has not learned the name yet, or
/// a connection reset by something in the middle, is a thing that happens and is not a fact about the program. Every
/// attempt is signed again with a new nonce, because a nonce used twice is a replay and would be refused for a reason
/// that has nothing to do with the network.
fn send(base: &str, method: &str, target: &str, body: &[u8], session: &str, nonce_base: &str, key: &AgentKey) -> (u16, String) {
    let mut last = (0u16, String::new());
    for attempt in 0..6 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(2));
        }
        let nonce = format!("{}-{}", nonce_base, attempt);
        let (status, payload, complaint) = once(base, method, target, body, session, &nonce, key);
        if status != 0 && status < 500 {
            return (status, payload);
        }
        last = (status, format!("{} (curl said: {})", payload, complaint.trim()));
    }
    last
}

fn once(
    base: &str,
    method: &str,
    target: &str,
    body: &[u8],
    session: &str,
    nonce: &str,
    key: &AgentKey,
) -> (u16, String, String) {
    let mut request = SignedRequest::new(method, target, body, proxtrace_server::now_ms(), nonce, session);
    key.sign(&mut request);

    let mut command = Command::new("curl");
    command
        .arg("-sS")
        .arg("--max-time")
        .arg("30")
        .arg("-X")
        .arg(method)
        .arg("-H")
        .arg("x-px-proto: px1")
        .arg("-H")
        .arg(format!("x-px-agent: {}", b64_encode(&key.public_bytes())))
        .arg("-H")
        .arg(format!("x-px-ts: {}", request.ts_ms))
        .arg("-H")
        .arg(format!("x-px-nonce: {}", request.nonce))
        .arg("-H")
        .arg(format!("x-px-sig: {}", request.sig))
        .arg("-H")
        .arg(format!("x-px-session: {}", request.session_id))
        .arg("-w")
        .arg("\n%{http_code}");
    if method != "GET" {
        command.arg("--data-binary").arg("@-");
    }
    command.arg(format!("{}{}", base, target)).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = command.spawn().expect("curl should start");
    if method != "GET" {
        child.stdin.as_mut().expect("stdin").write_all(body).expect("the body should be written");
    }
    let output = child.wait_with_output().expect("curl should finish");
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    let complaint = String::from_utf8_lossy(&output.stderr).to_string();
    let (payload, status) = text.rsplit_once('\n').unwrap_or(("", "0"));
    (status.trim().parse().unwrap_or(0), payload.to_string(), complaint)
}

/// Read lines from the app on a thread, so the test can send requests while it waits.
fn lines_of(child: &mut std::process::Child) -> std::sync::mpsc::Receiver<String> {
    let stdout = child.stdout.take().expect("stdout");
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    receiver
}

/// Wait for a line that satisfies the condition, or fail with everything that was said instead.
fn until(lines: &std::sync::mpsc::Receiver<String>, seen: &mut Vec<String>, within: Duration, why: &str, ok: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        match lines.recv_timeout(left) {
            Ok(line) => {
                let hit = ok(&line);
                seen.push(line.clone());
                if hit {
                    return line;
                }
            }
            Err(_) => break,
        }
    }
    panic!("{} never happened. the app said:\n{}", why, seen.join("\n"));
}

#[test]
#[ignore = "needs the internet and a real cloudflared: run with --ignored"]
fn an_agent_pairs_and_reads_a_file_through_a_real_public_tunnel() {
    let dir = app_dir();
    let Some(helper) = installed_helper(&dir) else {
        eprintln!("skipping: no installed helper at {}/helper. run proxtrace helper add first.", dir.display());
        return;
    };

    let base = std::env::temp_dir().join(format!("proxtrace-public-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("ws")).unwrap();
    std::fs::write(base.join("ws/note.txt"), "read through a tunnel\n").unwrap();

    // The app's own folder is fresh for this test even though the helper was installed into the real one: a
    // remembered agent from an earlier run would make the room refuse a pairing request, and the symptom is a test
    // that passes once and then never again.
    let mut child = Command::new(proxtrace())
        .env("PROXTRACE_APP_DIR", &base)
        .arg("serve")
        .arg("--workspace")
        .arg(base.join("ws"))
        .arg("--helper")
        .arg(&helper)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the app should start");
    let lines = lines_of(&mut child);
    let mut seen = Vec::new();

    let announced = until(&lines, &mut seen, Duration::from_secs(90), "a public address", |line| {
        line.starts_with("tunnel: https://")
    });
    let address = announced.trim_start_matches("tunnel: ").to_string();
    assert!(address.contains("trycloudflare.com"), "{}", address);
    eprintln!("address: {}", address);

    // Cloudflare publishes the name before every edge knows it, so the first request can arrive early.
    let agent = AgentKey::from_seed(&[42u8; 32]);
    let mut paired = false;
    let mut last = String::new();
    for attempt in 0..40 {
        std::thread::sleep(Duration::from_secs(2));
        // A new nonce every time: the same one twice is a replay, and asking again with it would be refused for a
        // reason that has nothing to do with the tunnel being ready.
        let nonce = format!("tunnel-begin-{}", attempt);
        let (status, body) =
            send(&address, "POST", "/px1/pair/begin", br#"{"name":"public-agent"}"#, "pair", &nonce, &agent);
        if status == 200 {
            paired = true;
            break;
        }
        last = format!("{} {}", status, body);
    }
    assert!(
        paired,
        "the address never answered a pairing request (last answer: {}). the app said:\n{}",
        last,
        seen.join("\n")
    );

    let shown = until(&lines, &mut seen, Duration::from_secs(30), "a pairing code", |line| line.contains("the code is"));
    let code = shown.rsplit(' ').next().expect("a code after the last space").to_string();
    eprintln!("code: {}", code);

    let prove = format!(r#"{{"code":"{}"}}"#, code);
    let (status, body) = send(&address, "POST", "/px1/pair/prove", prove.as_bytes(), "pair", "tunnel-prove", &agent);
    assert_eq!(status, 200, "the code was refused: {}", body);
    until(&lines, &mut seen, Duration::from_secs(20), "an admitted session", |line| line.contains("session: admitted"));

    let session = seen
        .iter()
        .find_map(|line| line.strip_prefix("session: ses_").map(|rest| format!("ses_{}", rest)))
        .expect("the session id from the first line");

    // The product, in one request: a file inside the folder, read by an agent on the public internet.
    // The path travels in the body, and the signature covers the body: the address bar is not an argument list.
    let (status, body) = send(
        &address,
        "POST",
        "/px1/fs/read",
        br#"{"path":"note.txt"}"#,
        &session,
        "tunnel-read",
        &agent,
    );
    assert_eq!(status, 200, "reading a file through the tunnel failed: {}", body);
    let parsed: serde_json::Value = serde_json::from_str(&body).expect("the read should answer json");
    assert_eq!(parsed["result"]["text"], "read through a tunnel\n", "{}", body);

    // And a path outside the folder is still refused, over the public road, by the same jail.
    let (status, body) = send(
        &address,
        "POST",
        "/px1/fs/read",
        br#"{"path":"../secret"}"#,
        &session,
        "tunnel-escape",
        &agent,
    );
    assert!(status == 403 || status == 400, "a path outside the folder was not refused: {} {}", status, body);

    let _ = child.kill();
    let _ = child.wait();
    eprintln!("paired, read a file, and refused an escape, through {}", address);
}
