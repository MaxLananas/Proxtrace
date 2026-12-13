//! The edges, run as a program.
//!
//! Three things are checked here that cannot be checked by calling into the code: that a person can install a
//! tunnel helper and be told the truth about what was installed, that an update is refused when it should be and
//! reported when it should be, and that the note handed to an agent is printed by the app rather than assembled by
//! hand.
//!
//! Every test starts the real binary and reads its output. Nothing here reaches the network: the one test that
//! needs an http address serves it from a socket on loopback, so a machine with no network still runs the suite.

use ed25519_dalek::{Signer, SigningKey};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The seed of the development key. It has to match `DEV_SEED` in `crates/app/src/trust.rs`, and when it does not,
/// the test that signs a pin fails with "the pin itself was not signed by the key this build carries", which is the
/// loud version of the same mistake.
const DEV_SEED: [u8; 32] = [0x50; 32];

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("proxtrace-edge-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Outcome {
    code: i32,
    out: String,
    err: String,
}

impl Outcome {
    fn said(&self, needle: &str) -> bool {
        self.out.contains(needle) || self.err.contains(needle)
    }

    fn everything(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }
}

fn run(app_dir: &Path, args: &[&str]) -> Outcome {
    run_program(Path::new(env!("CARGO_BIN_EXE_proxtrace")), app_dir, args)
}

/// The same, with the program given rather than assumed. Uninstalling deletes the program it is running from, so the
/// test that deletes one has to run a copy: running the built binary would delete the build.
fn run_program(program: &Path, app_dir: &Path, args: &[&str]) -> Outcome {
    // Linux refuses to execute a file another thread of this process still holds open for writing, which happens when
    // a test copies a program and starts it while a fork from a concurrently running test inherits the write handle.
    // The error is `ExecutableFileBusy` and it goes away on the next attempt, so it is retried rather than explained.
    let mut attempt = 0;
    let output = loop {
        match Command::new(program).env("PROXTRACE_APP_DIR", app_dir).args(args).output() {
            Ok(output) => break output,
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 40 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => panic!("the app did not start: {}", e),
        }
    };
    Outcome {
        code: output.status.code().unwrap_or(-1),
        out: String::from_utf8_lossy(&output.stdout).to_string(),
        err: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

fn blake3_of(bytes: &[u8]) -> String {
    proxtrace_tunnel::verify::hash(bytes)
}

fn pinned(version: &str, bytes: &[u8], seed: [u8; 32]) -> serde_json::Value {
    let signing = SigningKey::from_bytes(&seed);
    let digest = blake3_of(bytes);
    let signature = signing.sign(proxtrace_tunnel::verify::statement(version, &digest).as_bytes());
    serde_json::json!({
        "schema": 1,
        "version": version,
        "blake3": digest,
        "signature": proxtrace_core::auth::b64_encode(&signature.to_bytes()),
    })
}

/// A manifest about the program itself, which is a different sentence from a pin about a helper even though it has
/// the same fields. 2.0.0 gave the two their own first line, so a test that signs an update with the helper statement
/// is a test of the refusal rather than of an update.
fn signed_update(version: &str, bytes: &[u8], seed: [u8; 32]) -> serde_json::Value {
    let signing = SigningKey::from_bytes(&seed);
    let digest = blake3_of(bytes);
    let signature = signing.sign(proxtrace_tunnel::verify::update_statement(version, &digest).as_bytes());
    serde_json::json!({
        "schema": 1,
        "version": version,
        "blake3": digest,
        "signature": proxtrace_core::auth::b64_encode(&signature.to_bytes()),
    })
}

/// One version above the one this test binary was built from, so the update tests do not have to be edited every
/// time the app's own version changes.
fn newer_than_this_build() -> String {
    let current = env!("CARGO_PKG_VERSION");
    let mut parts: Vec<u64> = current.split('.').map(|part| part.parse().unwrap_or(0)).collect();
    while parts.len() < 3 {
        parts.push(0);
    }
    let last = parts.len() - 1;
    parts[last] += 1;
    parts.iter().map(|part| part.to_string()).collect::<Vec<_>>().join(".")
}

fn write_pin(dir: &Path, name: &str, value: &serde_json::Value) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, value.to_string()).unwrap();
    path
}

#[test]
fn with_nothing_installed_the_app_says_so_and_says_which_key_it_has() {
    let app = scratch("nothing");
    let outcome = run(&app, &["helper"]);
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    assert!(outcome.said("version: none"), "{}", outcome.everything());
    // A development build must not look like a release build in its own output.
    assert!(outcome.said("development") || outcome.said("trust:"), "{}", outcome.everything());
}

#[test]
fn a_file_that_matches_its_pin_is_installed() {
    let app = scratch("installed");
    let helper = b"this is a tunnel helper, or at least it claims to be";
    let pin = write_pin(&app, "tunnel.json", &pinned("2026.12.0", helper, DEV_SEED));
    let source = app.join("downloaded-helper");
    std::fs::write(&source, helper).unwrap();

    let outcome = run(
        &app,
        &["helper", "add", "--from", source.to_str().unwrap(), "--pin", pin.to_str().unwrap()],
    );
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    assert!(outcome.said("installed: 2026.12.0"), "{}", outcome.everything());

    // And the next run reports it without being told where it is.
    let again = run(&app, &["helper"]);
    assert!(again.said("version: 2026.12.0"), "{}", again.everything());
    assert!(again.said("blake3: "), "{}", again.everything());
    let installed = app.join("helper").join(if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" });
    assert_eq!(std::fs::read(&installed).unwrap(), helper);

    // The install is in the app's own record, twice: what it was about to do, and what it did. That record is a
    // chain in the same shape as a session's, so it can be checked the same way.
    let ledger = std::fs::read_to_string(app.join("audit/installs.jsonl")).unwrap();
    let lines: Vec<String> = ledger.lines().map(|line| line.to_string()).collect();
    assert_eq!(lines.len(), 2, "{}", ledger);
    assert!(ledger.contains("helper.install.asked"), "{}", ledger);
    assert!(ledger.contains("helper.install.done"), "{}", ledger);
    assert!(proxtrace_core::audit::verify(&lines).is_ok(), "the record of the install does not verify:\n{}", ledger);
}

#[test]
fn an_install_that_is_refused_leaves_no_record_saying_it_happened() {
    let app = scratch("norecord");
    let pin = write_pin(&app, "tunnel.json", &pinned("2026.12.0", b"the file we meant", DEV_SEED));
    let source = app.join("downloaded-helper");
    std::fs::write(&source, b"a file we did not mean").unwrap();
    let outcome =
        run(&app, &["helper", "add", "--from", source.to_str().unwrap(), "--pin", pin.to_str().unwrap()]);
    assert_eq!(outcome.code, 1, "{}", outcome.everything());
    // What was about to happen is recorded, and nothing says it happened.
    let ledger = std::fs::read_to_string(app.join("audit/installs.jsonl")).unwrap_or_default();
    assert!(ledger.contains("helper.install.asked"), "{}", ledger);
    assert!(!ledger.contains("helper.install.done"), "{}", ledger);
}

#[test]
fn a_file_that_is_not_the_one_pinned_is_not_installed() {
    let app = scratch("tampered");
    let pin = write_pin(&app, "tunnel.json", &pinned("2026.12.0", b"the file we meant", DEV_SEED));
    let source = app.join("downloaded-helper");
    std::fs::write(&source, b"a file we did not mean").unwrap();

    let outcome = run(
        &app,
        &["helper", "add", "--from", source.to_str().unwrap(), "--pin", pin.to_str().unwrap()],
    );
    assert_eq!(outcome.code, 1, "{}", outcome.everything());
    assert!(outcome.said("not the one the pin describes"), "{}", outcome.everything());
    assert!(!app.join("helper").join("installed.json").exists());
}

#[test]
fn a_pin_signed_by_another_key_installs_nothing() {
    let app = scratch("otherkey");
    let helper = b"a helper signed by somebody else";
    let pin = write_pin(&app, "tunnel.json", &pinned("2026.12.0", helper, [9u8; 32]));
    let source = app.join("downloaded-helper");
    std::fs::write(&source, helper).unwrap();

    let outcome = run(
        &app,
        &["helper", "add", "--from", source.to_str().unwrap(), "--pin", pin.to_str().unwrap()],
    );
    assert_eq!(outcome.code, 1, "{}", outcome.everything());
    assert!(outcome.said("not signed by the key"), "{}", outcome.everything());
}

/// Both ends of the pin format, in one test. If the thing that writes a pin and the thing that reads one ever drift
/// apart, this fails rather than the first release failing.
#[test]
fn a_pin_made_by_this_build_is_accepted_by_this_build() {
    let app = scratch("roundtrip");
    let helper = b"a helper this build pinned for itself";
    let source = app.join("candidate-helper");
    std::fs::write(&source, helper).unwrap();

    let made = run(&app, &["helper", "pin", "--from", source.to_str().unwrap(), "--version", "9.9.9"]);
    assert_eq!(made.code, 0, "{}", made.everything());
    assert!(made.err.contains("development key"), "the warning belongs on stderr: {}", made.everything());

    let pin = app.join("tunnel.json");
    std::fs::write(&pin, &made.out).unwrap();
    let installed = run(
        &app,
        &["helper", "add", "--from", source.to_str().unwrap(), "--pin", pin.to_str().unwrap()],
    );
    assert_eq!(installed.code, 0, "{}", installed.everything());
    assert!(installed.said("installed: 9.9.9"), "{}", installed.everything());
}

#[test]
fn an_https_address_is_fetched_by_curl_and_a_failure_says_which_address_and_why() {
    // Nothing here reaches the network: the port is closed, so this is the error path. What it proves is that an
    // https address is attempted through curl at all, and that a failure names the address rather than the shell.
    let app = scratch("https");
    let pin = write_pin(&app, "tunnel.json", &pinned("2026.12.0", b"whatever", DEV_SEED));
    let outcome = run(
        &app,
        &["helper", "add", "--from", "https://127.0.0.1:1/cloudflared.exe", "--pin", pin.to_str().unwrap()],
    );
    assert_eq!(outcome.code, 1, "{}", outcome.everything());
    assert!(outcome.said("https://127.0.0.1:1/cloudflared.exe"), "{}", outcome.everything());
    // The refusal is one of the two honest ones: the fetch failed, or there is no curl to try with.
    assert!(
        outcome.said("could not be fetched") || outcome.said("no curl on this machine"),
        "{}",
        outcome.everything()
    );
    assert!(!app.join("helper").join("installed.json").exists());
}

#[test]
fn the_same_version_is_not_an_update() {
    let app = scratch("sameversion");
    let payload = b"the program we already have";
    let mut manifest = signed_update(env!("CARGO_PKG_VERSION"), payload, DEV_SEED);
    manifest["payload"] = serde_json::json!("next.bin");
    let path = write_pin(&app, "update.json", &manifest);
    std::fs::write(app.join("next.bin"), payload).unwrap();

    let outcome = run(&app, &["update", "--from", path.to_str().unwrap(), "--check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    assert!(outcome.said("is what you have"), "{}", outcome.everything());
}

#[test]
fn a_newer_update_is_checked_and_not_applied_when_asked_only_to_check() {
    let app = scratch("newer");
    let payload = b"a newer program, honest";
    let mut manifest = signed_update(&newer_than_this_build(), payload, DEV_SEED);
    manifest["payload"] = serde_json::json!("next.bin");
    manifest["notes"] = serde_json::json!("starts faster");
    let path = write_pin(&app, "update.json", &manifest);
    std::fs::write(app.join("next.bin"), payload).unwrap();

    let outcome = run(&app, &["update", "--from", path.to_str().unwrap(), "--check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    assert!(outcome.said("is newer"), "{}", outcome.everything());
    assert!(outcome.said("checked only"), "{}", outcome.everything());
    assert!(outcome.said("starts faster"), "{}", outcome.everything());
    // The check did not touch the program that ran it.
    assert!(!Path::new(env!("CARGO_BIN_EXE_proxtrace")).with_extension("old").exists());
}

#[test]
fn a_payload_that_does_not_match_the_signed_update_is_refused() {
    let app = scratch("payload");
    let payload = b"the file the manifest describes";
    let mut manifest = signed_update(&newer_than_this_build(), payload, DEV_SEED);
    manifest["payload"] = serde_json::json!("next.bin");
    let path = write_pin(&app, "update.json", &manifest);
    // Same name, different bytes: the case a mirror with a bug, or worse, would produce.
    std::fs::write(app.join("next.bin"), b"the file that actually arrived").unwrap();

    let outcome = run(&app, &["update", "--from", path.to_str().unwrap(), "--check"]);
    assert_eq!(outcome.code, 1, "{}", outcome.everything());
    assert!(outcome.said("not the one the signed update describes"), "{}", outcome.everything());
}

#[test]
fn an_update_that_answers_no_ends_there() {
    let app = scratch("saysno");
    let payload = b"a newer program";
    let mut manifest = signed_update(&newer_than_this_build(), payload, DEV_SEED);
    manifest["payload"] = serde_json::json!("next.bin");
    let path = write_pin(&app, "update.json", &manifest);
    std::fs::write(app.join("next.bin"), payload).unwrap();

    // No terminal, and no --yes: the question is asked, nothing answers it, and nothing is replaced.
    let outcome = run(&app, &["update", "--from", path.to_str().unwrap()]);
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    assert!(outcome.said("left alone"), "{}", outcome.everything());
    assert!(!Path::new(env!("CARGO_BIN_EXE_proxtrace")).with_extension("old").exists());
}

/// The http client, over a socket that is really there. Nothing leaves the machine: the address is loopback and the
/// server is four lines long.
#[test]
fn an_update_can_be_read_over_http() {
    let app = scratch("http");
    let payload = b"the program behind an http address";
    let mut manifest = signed_update(&newer_than_this_build(), payload, DEV_SEED);
    manifest["payload"] = serde_json::json!("next.bin");

    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    files.insert("/update.json".to_string(), manifest.to_string().into_bytes());
    files.insert("/next.bin".to_string(), payload.to_vec());
    let base = serve(files, 2);
    std::fs::write(app.join("unused"), b"keeping the folder non empty").unwrap();

    let outcome = run(&app, &["update", "--from", &format!("{}/update.json", base), "--check"]);
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    assert!(outcome.said("is newer"), "{}", outcome.everything());
    assert!(outcome.said("matching the signed update"), "{}", outcome.everything());
}

/// Answers `requests` requests with whatever the path names, then stops. Small enough to read at a glance and small
/// enough that a bug in it fails the test rather than hanging it.
fn serve(files: HashMap<String, Vec<u8>>, requests: usize) -> String {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for _ in 0..requests {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            let _ = reader.read_line(&mut request);
            let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
            // Drain the headers, so the client is not left writing into a closed socket.
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            match files.get(&path) {
                Some(body) => {
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body);
                }
                None => {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                }
            }
            let _ = stream.flush();
        }
    });
    base
}

/// The whole of it: install a helper, then open the app and let it use that helper without being told where.
///
/// The helper here is a shell script, which is not what a real one is. What the test proves is the wiring: the
/// address is found in the child's output, a tunnel is announced, and the note for the agent names the address that
/// was just printed. What it cannot prove is anything about cloudflared itself.
#[test]
#[cfg(unix)]
fn an_installed_helper_is_used_without_being_named_and_the_note_follows_the_address() {
    use std::os::unix::fs::PermissionsExt;

    let app = scratch("installedhelper");
    let script = b"#!/bin/sh\necho 'INF |  https://installed-helper.trycloudflare.com  |' >&2\nsleep 30\n";
    let pin = write_pin(&app, "tunnel.json", &pinned("2026.12.0", script, DEV_SEED));
    let source = app.join("downloaded-helper");
    std::fs::write(&source, script).unwrap();
    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o755)).unwrap();
    let installed = run(
        &app,
        &["helper", "add", "--from", source.to_str().unwrap(), "--pin", pin.to_str().unwrap()],
    );
    assert_eq!(installed.code, 0, "{}", installed.everything());

    let workspace = app.join("ws");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_proxtrace"))
        .env("PROXTRACE_APP_DIR", &app)
        .args(["serve", "--workspace", workspace.to_str().unwrap(), "--port", "0"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the app did not start");
    let stdout = child.stdout.take().unwrap();
    let mut lines = Vec::new();
    let reader = BufReader::new(stdout);
    for line in reader.lines().map_while(Result::ok) {
        lines.push(line.clone());
        if line.starts_with("Address: https://installed-helper.trycloudflare.com") {
            break;
        }
        if lines.len() > 400 {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();

    let all = lines.join("\n");
    assert!(all.contains("helper: "), "the app did not say which helper it was using:\n{}", all);
    assert!(
        all.contains("tunnel: https://installed-helper.trycloudflare.com"),
        "the address from the installed helper was not reported:\n{}",
        all
    );
    assert!(
        all.contains("handoff: everything below is for the agent"),
        "the note for the agent was not printed:\n{}",
        all
    );
    assert!(all.contains("Address: https://installed-helper.trycloudflare.com"), "{}", all);
}

/// With no tunnel there is still a note, and it says the address is reachable from this machine only.
#[test]
fn with_no_tunnel_the_note_says_the_address_is_local() {
    let app = scratch("localnote");
    let workspace = app.join("ws");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_proxtrace"))
        .env("PROXTRACE_APP_DIR", &app)
        .args(["serve", "--workspace", workspace.to_str().unwrap(), "--port", "0"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the app did not start");
    let stdout = child.stdout.take().unwrap();
    let mut all = String::new();
    let mut reader = BufReader::new(stdout);
    let mut buffer = String::new();
    // Read until the note has had its say, then stop rather than waiting for a session nobody will drive.
    for _ in 0..200 {
        buffer.clear();
        if reader.read_line(&mut buffer).unwrap_or(0) == 0 {
            break;
        }
        all.push_str(&buffer);
        if all.contains("Nothing you do is taken back afterwards") {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(all.contains("handoff:"), "{}", all);
    assert!(all.contains("this machine only"), "{}", all);
}

#[test]
fn the_note_can_be_printed_without_a_session() {
    let app = scratch("handoff");
    let outcome = run(
        &app,
        &["handoff", "--address", "https://quiet-rain.trycloudflare.com", "--tool", "px-find=find files by name"],
    );
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    assert!(outcome.said("Address: https://quiet-rain.trycloudflare.com"), "{}", outcome.everything());
    assert!(outcome.said("px-find: find files by name"), "{}", outcome.everything());
    assert!(outcome.said("/px1/pair/begin"), "{}", outcome.everything());
}

#[test]
fn a_command_the_app_does_not_know_is_said_plainly() {
    let app = scratch("unknown");
    let outcome = run(&app, &["helper", "install"]);
    assert_eq!(outcome.code, 1, "{}", outcome.everything());
    assert!(outcome.said("proxtrace helper does not know install"), "{}", outcome.everything());
}

#[test]
fn an_install_that_names_a_hash_and_gets_another_file_installs_nothing() {
    let app = scratch("expectwrong");
    let source = app.join("downloaded-helper");
    std::fs::write(&source, b"a helper nobody named").unwrap();
    let outcome = run(
        &app,
        &[
            "helper",
            "add",
            "--from",
            source.to_str().unwrap(),
            "--expect",
            "0000000000000000000000000000000000000000000000000000000000000000",
        ],
    );
    assert_eq!(outcome.code, 1, "{}", outcome.everything());
    assert!(outcome.said("not the file you asked for"), "{}", outcome.everything());
    assert!(!app.join("helper").join("installed.json").exists());
    // The record says an install was asked for, and not that one happened.
    let ledger = std::fs::read_to_string(app.join("audit/installs.jsonl")).unwrap_or_default();
    assert!(ledger.contains("helper.install.asked"), "{}", ledger);
    assert!(!ledger.contains("helper.install.done"), "{}", ledger);
}

#[test]
fn an_install_with_no_pin_fetches_puts_the_file_in_place_and_says_what_the_hash_proves() {
    let app = scratch("download");
    let helper = b"a helper, fetched rather than pinned";
    let source = app.join("downloaded-helper");
    std::fs::write(&source, helper).unwrap();

    let outcome = run(&app, &["helper", "add", "--from", source.to_str().unwrap()]);
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    // The sentence that stops somebody believing a download was a signature.
    assert!(outcome.said("proves where the file came from and not who built it"), "{}", outcome.everything());
    assert!(outcome.said("blake3: "), "{}", outcome.everything());
    assert!(outcome.said("installed: downloaded "), "{}", outcome.everything());

    let installed = app.join("helper").join(if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" });
    assert_eq!(std::fs::read(&installed).unwrap(), helper);

    // It is used from then on without being named, which is the whole point of installing it.
    let again = run(&app, &["helper"]);
    assert!(again.said("version: downloaded "), "{}", again.everything());
    assert!(again.said("blake3: "), "{}", again.everything());

    let ledger = std::fs::read_to_string(app.join("audit/installs.jsonl")).unwrap();
    let lines: Vec<String> = ledger.lines().map(|line| line.to_string()).collect();
    assert_eq!(lines.len(), 2, "{}", ledger);
    assert!(proxtrace_core::audit::verify(&lines).is_ok(), "{}", ledger);
}

/// Start `serve`, read the lines up to the point a person would have to do something, and stop it. The printed mode
/// is a server, so it never ends on its own.
fn serve_until(app_dir: &Path, workspace: &Path, extra: &[&str], path_env: Option<&Path>) -> String {
    use std::io::{BufRead, BufReader};

    let mut command = Command::new(env!("CARGO_BIN_EXE_proxtrace"));
    command
        .env("PROXTRACE_APP_DIR", app_dir)
        .arg("serve")
        .arg("--workspace")
        .arg(workspace)
        .arg("--port")
        .arg("0")
        .args(extra)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(path) = path_env {
        command.env("PATH", path);
    }
    let mut child = command.spawn().expect("the app should start");
    let stdout = child.stdout.take().expect("stdout");
    let mut text = String::new();
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        text.push_str(&line);
        text.push('\n');
        if line.starts_with("handoff:") || line.starts_with("tunnel: none") {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    text
}

#[test]
fn a_cloudflared_already_on_the_path_is_used_rather_than_downloaded_again() {
    let app = scratch("onpath");
    let bin = app.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let helper = bin.join(if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" });
    std::fs::write(
        &helper,
        "#!/bin/sh\necho 'INF |  https://found-on-path.trycloudflare.com  |' >&2\nsleep 5\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let ws = app.join("ws");
    std::fs::create_dir_all(&ws).unwrap();

    // The path is set to that one folder, so this cannot find a real cloudflared by accident.
    let text = serve_until(&app, &ws, &[], Some(&bin));
    assert!(text.contains("found on your path"), "{}", text);
    assert!(text.contains("found-on-path.trycloudflare.com"), "{}", text);
}

#[test]
fn a_file_of_the_right_name_that_cannot_be_run_is_not_a_helper() {
    let app = scratch("notexec");
    let bin = app.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let helper = bin.join(if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" });
    std::fs::write(&helper, "this is data with the right name").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Present, not executable. On unix that is the difference between a program and a note.
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let ws = app.join("ws");
    std::fs::create_dir_all(&ws).unwrap();

    let text = serve_until(&app, &ws, &[], Some(&bin));
    if cfg!(unix) {
        assert!(!text.contains("found on your path"), "{}", text);
        assert!(text.contains("tunnel: none"), "{}", text);
    }
}

#[test]
fn with_nobody_to_answer_the_app_says_what_to_run_and_fetches_nothing() {
    let app = scratch("nohelper");
    let ws = app.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let empty = app.join("empty-bin");
    std::fs::create_dir_all(&empty).unwrap();

    // stdin is closed, which is what a scheduler or a CI job looks like. Nothing may be downloaded on a guess, and the
    // line that comes back is the instruction rather than a question nobody can answer.
    let text = serve_until(&app, &ws, &[], Some(&empty));
    assert!(text.contains("tunnel: none"), "{}", text);
    assert!(text.contains("proxtrace helper add"), "{}", text);
    assert!(!text.contains("y or n"), "a question was asked with nobody to answer:\n{}", text);
    assert!(!app.join("helper").exists(), "something was downloaded without a yes");
}

/// A report is a file a person sends, and it has to be worth sending: useful facts in, identifying facts out.
#[test]
fn a_report_is_written_where_it_was_asked_for_and_leaves_nothing_personal_in_it() {
    let app = scratch("report");
    let workspace = app.join("ws");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(app.join("audit")).unwrap();
    // Something a real session leaves behind: the record holds the paths and the text of an operation.
    let record = serde_json::json!({
        "seq": 0, "at_ms": 1770000000000u64, "kind": "fs.write",
        "detail": "C:\\Users\\someone\\private-taxes\\amounts.csv 221 bytes token=NOTAREALTOKEN", "prev": "", "rec": "x"
    });
    let record_dir = app.join("audit/0123456789abcdef");
    std::fs::create_dir_all(&record_dir).unwrap();
    std::fs::write(record_dir.join("session.jsonl"), format!("{}\n", record)).unwrap();

    let out = app.join("report.txt");
    let outcome = run(
        &app,
        &["report", "--output", out.to_str().unwrap(), "--note", "the window came up garbled"],
    );
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    assert!(outcome.said("nothing has been sent"), "{}", outcome.everything());
    assert!(outcome.said("https://github.com/goldggs/Proxtrace/issues/new"), "{}", outcome.everything());

    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("the window came up garbled"), "the person's own words belong in it:\n{}", text);
    assert!(text.contains("fs.write"), "what kind of thing happened belongs in it:\n{}", text);
    assert!(text.contains(env!("CARGO_PKG_VERSION")), "{}", text);
    assert!(text.contains("os: "), "{}", text);
    for secret in ["someone", "private-taxes", "amounts.csv", "NOTAREALTOKEN", "C:\\Users"] {
        assert!(!text.contains(secret), "{} reached the report:\n{}", secret, text);
    }
}

#[test]
fn the_report_command_takes_no_words_it_does_not_understand() {
    let app = scratch("reportflags");
    let outcome = run(&app, &["report", "--shout"]);
    assert_ne!(outcome.code, 0, "{}", outcome.everything());
    assert!(outcome.said("--shout is not a flag"), "{}", outcome.everything());
}

/// Uninstall asks first, and an answer that is not yes deletes nothing at all.
#[test]
fn uninstalling_without_an_answer_leaves_everything_alone() {
    let app = scratch("uninstallno");
    std::fs::create_dir_all(app.join("audit/0123456789abcdef")).unwrap();
    std::fs::write(app.join("settings.json"), b"{}").unwrap();
    std::fs::write(app.join("audit/0123456789abcdef/session.jsonl"), b"a\n").unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_proxtrace"))
        .env("PROXTRACE_APP_DIR", &app)
        .arg("uninstall")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the app did not start");
    child.stdin.take().unwrap().write_all(b"n\n").unwrap();
    let output = child.wait_with_output().unwrap();
    let said = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(said.contains("y or n"), "the question was not asked:\n{}", said);
    assert!(said.contains("nothing was deleted"), "{}", said);
    assert!(said.contains("not in that list"), "it should say which folders it will not touch:\n{}", said);
    assert!(app.join("settings.json").exists(), "settings were deleted after a no");
    assert!(app.join("audit/0123456789abcdef/session.jsonl").exists(), "the record was deleted after a no");
}

/// With `--yes` the app's own folder goes and the folders that were opened to agents stay, byte for byte.
#[test]
fn uninstalling_deletes_the_apps_own_folder_and_never_a_workspace() {
    let app = scratch("uninstallyes");
    let exe = app.join(if cfg!(windows) { "proxtrace.exe" } else { "proxtrace" });
    copy_program(env!("CARGO_BIN_EXE_proxtrace"), &exe);
    std::fs::create_dir_all(app.join("audit/0123456789abcdef")).unwrap();
    std::fs::write(app.join("settings.json"), br#"{"privacy":"open"}"#).unwrap();
    std::fs::write(app.join("audit/0123456789abcdef/session.jsonl"), b"one\n").unwrap();

    // Two folders that belong to the person, one of which the app has a policy for.
    let workspace = std::env::temp_dir().join(format!("proxtrace-keep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&workspace);
    std::fs::create_dir_all(workspace.join("src")).unwrap();
    std::fs::write(workspace.join("src/main.rs"), b"fn main() {}\n").unwrap();
    let policy = app.join("workspaces");
    std::fs::create_dir_all(&policy).unwrap();
    std::fs::write(policy.join("one.json"), format!("{{\"name\":\"{}\"}}", workspace.display())).unwrap();

    let outcome = run_program(&exe, &app, &["uninstall", "--yes"]);
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    assert!(outcome.said("deleted: everything in"), "{}", outcome.everything());

    // Everything the program kept is gone, including the policy file inside the folder it deleted.
    assert!(!app.join("settings.json").exists(), "settings survived");
    assert!(!app.join("audit").exists(), "the record survived");
    assert!(!app.join("workspaces").exists(), "the per-folder policies survived");
    assert!(!exe.exists(), "the program survived");

    // And the workspace is exactly as it was.
    assert_eq!(std::fs::read(workspace.join("src/main.rs")).unwrap(), b"fn main() {}\n");
    let _ = std::fs::remove_dir_all(&workspace);
}

/// The install entry is a Windows list, and on anything else the app says so instead of pretending.
#[test]
fn registering_for_the_installed_apps_list_says_when_there_is_no_such_list() {
    let app = scratch("register");
    let outcome = run(&app, &["register"]);
    if cfg!(windows) {
        assert_eq!(outcome.code, 0, "{}", outcome.everything());
        assert!(outcome.said("installed apps"), "{}", outcome.everything());
    } else {
        assert_ne!(outcome.code, 0, "{}", outcome.everything());
        assert!(outcome.said("windows list"), "{}", outcome.everything());
    }
}

/// Started with no arguments and no terminal — a script, a pipe, a scheduled task — the program says what it is and
/// what to do, and does not sit waiting for a screen it cannot draw.
#[test]
fn with_no_arguments_and_no_terminal_it_says_what_it_needs_and_leaves() {
    let app = scratch("noargs");
    let outcome = run(&app, &[]);
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    assert!(outcome.said("proxtrace --workspace DIR"), "{}", outcome.everything());
    assert!(outcome.said("with a terminal it shows a window"), "{}", outcome.everything());
    // The usage is still all there, because that is the answer to "what can this do".
    assert!(outcome.said("proxtrace uninstall"), "{}", outcome.everything());
}

/// And with a terminal attached, which is what a double-click is, there is a window: the folders this machine has
/// opened, and a line for making a new one. `q` leaves it.
#[test]
#[cfg(unix)]
fn with_no_arguments_and_a_terminal_the_window_offers_the_folders_it_knows() {
    // `script` is what gives a child a terminal here. Where it is not installed, the test says so and stops rather
    // than failing for a reason that has nothing to do with the program.
    if Command::new("script").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("skipped: there is no script(1) on this machine to make a terminal with");
        return;
    }
    let app = scratch("launcher");
    // A folder this machine has opened before, so the list has something in it.
    let workspace = app.join("ws");
    std::fs::create_dir_all(&workspace).unwrap();
    let history = serde_json::json!({
        "schema": 1,
        "last": workspace.display().to_string(),
        "opened": [{"path": workspace.display().to_string(), "times": 3, "at_ms": 20u64}],
    });
    std::fs::write(app.join("opened.json"), history.to_string()).unwrap();

    let output = Command::new("script")
        .arg("-qec")
        .arg(env!("CARGO_BIN_EXE_proxtrace"))
        .arg("/dev/null")
        .env("PROXTRACE_APP_DIR", &app)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            // One key, so the window closes rather than the test sitting there.
            child.stdin.take().unwrap().write_all(b"q").unwrap();
            child.wait_with_output()
        })
        .expect("the app did not start");
    let said = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(said.contains("Which folder should the agent work in?"), "{:?}", said);
    assert!(said.contains("Create a new folder"), "{:?}", said);
    assert!(said.contains("ws"), "the folder it had opened before was not on the list: {:?}", said);
    assert!(said.contains("opened 3 times"), "the list said nothing about it: {:?}", said);
    assert!(output.status.success(), "{:?}", said);
}

/// The tools a session can call, listed for a person: the built-in ones, and a program in the folder that nobody has
/// approved, which is not the same as a program that will run.
#[test]
fn the_tools_command_lists_what_exists_and_what_still_needs_a_decision() {
    let app = scratch("toolslist");
    let folder = app.join("tools");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a-program"), b"this is not really a tool").unwrap();

    let outcome = run(&app, &["tools"]);
    assert_eq!(outcome.code, 0, "{}", outcome.everything());
    for name in ["fs.read", "fs.write", "fs.edit", "fs.stat", "fs.mkdir", "fs.delete", "self", "sys.info"] {
        assert!(outcome.said(name), "{} was not listed:\n{}", name, outcome.everything());
    }
    assert!(outcome.said("a-program"), "{}", outcome.everything());
    // A file that will not describe itself is not a tool, and the window says so rather than offering to approve it.
    assert!(outcome.said("not a tool"), "{}", outcome.everything());
    // Nothing is approved, so nothing says ready: the folder is a list, not a permission.
    assert!(!outcome.said("ready"), "{}", outcome.everything());
}

/// An approval is about one exact file. A program replaced with different bytes goes back to "needs approval", which is
/// the whole reason the list holds hashes rather than paths.
#[test]
fn a_tool_whose_bytes_changed_is_no_longer_approved() {
    let app = scratch("toolchanged");
    let folder = app.join("tools");
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join("a-program");
    std::fs::write(&program, b"version one").unwrap();
    let approved = serde_json::json!({
        "schema": 1,
        "approved": [{
            "name": "a-program",
            "path": program.display().to_string(),
            "blake3": proxtrace_tunnel::verify::hash(b"version one"),
            "at_ms": 1,
        }],
    });
    std::fs::write(app.join("tools.json"), approved.to_string()).unwrap();
    assert!(run(&app, &["tools"]).said("ready"), "an approved program should say ready");

    std::fs::write(&program, b"version two").unwrap();
    let outcome = run(&app, &["tools"]);
    assert!(outcome.said("changed since approval"), "{}", outcome.everything());
}

/// Copy a program to a path and make sure the write is closed and visible before anything runs it. Uninstalling deletes
/// the program it is running from, so this is the only test that runs a copy rather than the built binary.
fn copy_program(from: &str, to: &Path) {
    let staging = to.with_extension("staging");
    std::fs::copy(from, &staging).unwrap();
    // Renaming a file that was only just written is also how the write handle stops being a reason for Linux to refuse
    // to execute the name.
    std::fs::rename(&staging, to).unwrap();
}

/// A policy is kept per folder, under a folder named by the hash of the workspace path, so the test reads whichever
/// one was written rather than recomputing the name.
fn the_policy_file(app_dir: &Path) -> PathBuf {
    let spaces = app_dir.join("workspaces");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&spaces).expect("the app wrote no policy folder") {
        let entry = entry.unwrap();
        // YAML since 1.11.0 (O-12). The JSON is accepted here too, so a test that fails does so on what it is
        // testing rather than on a file name.
        for name in ["policy.yaml", "policy.json"] {
            let candidate = entry.path().join(name);
            if candidate.is_file() {
                found.push(candidate);
            }
        }
    }
    assert_eq!(found.len(), 1, "expected one policy file, found {:?}", found);
    found.remove(0)
}

/// 1.9.0 removed lending. The two commands are gone and both refuse out loud, because a person who typed one of them
/// believes a folder was handed to an agent — silence would leave them believing it. `--lend` refuses the same way, and
/// the policy file no longer has a line for it.
#[test]
fn lending_is_gone_and_says_so_rather_than_doing_nothing() {
    let dir = scratch("lend-gone");
    let app = dir.join("app");
    let workspace = dir.join("work");
    let papers = dir.join("papers");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&papers).unwrap();
    let workspace = workspace.to_string_lossy().to_string();
    let papers = papers.to_string_lossy().to_string();

    for command in ["lend", "unlend"] {
        let refused = run(&app, &[command, &papers, "paperwork", "--workspace", &workspace]);
        assert_ne!(refused.code, 0, "{} was accepted", command);
        assert!(refused.said("lending was removed in 1.9.0"), "{}", refused.everything());
        assert!(refused.said("nothing is lent"), "{}", refused.everything());
    }

    let flag = run(&app, &["policy", "--lend", &papers, "--workspace", &workspace]);
    assert_ne!(flag.code, 0, "--lend was accepted");
    assert!(flag.said("lending was removed in 1.9.0"), "{}", flag.everything());

    // Nothing was written about a folder, and the summary has no line claiming one. (`lent:` was the line; the word
    // cannot appear anywhere in the summary because the row it described is gone.)
    let summary = run(&app, &["policy", "--workspace", &workspace]);
    assert_eq!(summary.code, 0, "{}", summary.everything());
    assert!(!summary.said("lent:"), "{}", summary.out);
    let policy = std::fs::read_to_string(the_policy_file(&app)).unwrap();
    // The key, not the word: the temp folder this test uses is called `lend-gone`, and the workspace path is in the file.
    assert!(!policy.contains("lend:") && !policy.contains("- lend"), "{}", policy);
}

/// A policy file written before 1.9.0 loads, is rewritten without the lend, and the command line says why once.
#[test]
fn a_policy_file_that_asks_for_lending_is_loaded_without_it_and_the_reason_is_printed() {
    let dir = scratch("lend-file");
    let app = dir.join("app");
    let workspace = dir.join("work");
    std::fs::create_dir_all(&workspace).unwrap();
    let workspace = workspace.to_string_lossy().to_string();

    // Make the app write its own policy first, then put lending into it by hand, the way an older build left it.
    let first = run(&app, &["policy", "--workspace", &workspace]);
    assert_eq!(first.code, 0, "{}", first.everything());
    let file = the_policy_file(&app);
    // The file is YAML now; JSON is a subset of it, so this test still writes it as JSON by hand and the app reads it
    // as YAML, which is exactly the compatibility the migration promises.
    let mut value: serde_json::Value =
        serde_norway::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    value["allow"] = serde_json::json!(["read", "write", "lend"]);
    value["lend"] = serde_json::json!(["/somewhere/papers"]);
    std::fs::write(&file, serde_json::to_string_pretty(&value).unwrap()).unwrap();

    let second = run(&app, &["policy", "--workspace", &workspace]);
    assert_eq!(second.code, 0, "{}", second.everything());
    // Both the summary and the sentence the load wrote: the file was changed, so the change is said out loud here too.
    assert!(second.said("lending was removed in 1.9.0"), "{}", second.everything());

    // The file was rewritten, so the next run has nothing to say and nothing to drop.
    let after = std::fs::read_to_string(&file).unwrap();
    assert!(!after.contains("lend:") && !after.contains("- lend"), "{}", after);
    let again = run(&app, &["policy", "--workspace", &workspace]);
    assert_eq!(again.code, 0, "{}", again.everything());
    assert!(!again.said("lending was removed"), "{}", again.everything());
}

/// The fingerprint of the development key this build carries, as `proxtrace key` prints it.
const DEV_FINGERPRINT: &str = "3EF0 8959";

#[test]
fn an_update_signed_by_a_key_this_machine_never_saw_is_refused_with_both_fingerprints() {
    let app = scratch("keychange");
    let payload = b"a newer program";
    let mut manifest = signed_update(&newer_than_this_build(), payload, DEV_SEED);
    manifest["payload"] = serde_json::json!("next.bin");
    let path = write_pin(&app, "update.json", &manifest);
    std::fs::write(app.join("next.bin"), payload).unwrap();

    // This machine last accepted a different key, so this manifest is signed by somebody else as far as it knows.
    std::fs::write(
        app.join("keys.json"),
        serde_json::json!({ "schema": 1, "release": "9C11 0022", "history": ["9C11 0022"] }).to_string(),
    )
    .unwrap();

    let refused = run(&app, &["update", "--from", path.to_str().unwrap(), "--check"]);
    assert_eq!(refused.code, 1, "{}", refused.everything());
    assert!(refused.said("signed by a different key"), "{}", refused.everything());
    assert!(refused.said("9C11 0022"), "{}", refused.everything());
    assert!(refused.said(DEV_FINGERPRINT), "{}", refused.everything());
    // A refusal is not a lower grade of update: it did not fall back to checking the hash and calling it a day.
    assert!(!refused.said("matching the signed update"), "{}", refused.everything());

    // Saying so on purpose is the way through, and it is one command with the fingerprint typed into it.
    let trusted = run(&app, &["key", "trust", "3ef08959", "--yes"]);
    assert_eq!(trusted.code, 0, "{}", trusted.everything());
    assert!(trusted.said("accepted by hand"), "{}", trusted.everything());

    let accepted = run(&app, &["update", "--from", path.to_str().unwrap(), "--check"]);
    assert_eq!(accepted.code, 0, "{}", accepted.everything());
    assert!(accepted.said("checked only"), "{}", accepted.everything());
}

#[test]
fn a_key_change_is_not_accepted_by_a_command_that_only_reads() {
    let app = scratch("keyread");
    let before = run(&app, &["key"]);
    assert_eq!(before.code, 0, "{}", before.everything());
    assert!(before.said("release key:"), "{}", before.everything());
    assert!(before.said("nothing yet"), "{}", before.everything());

    // Without --yes it explains and stops. Nothing is written, so the next answer is the same as the first.
    let might = run(&app, &["key", "trust", "9C11 0022"]);
    assert_eq!(might.code, 0, "{}", might.everything());
    assert!(might.said("add --yes"), "{}", might.everything());
    let after = run(&app, &["key"]);
    assert!(after.said("nothing yet"), "{}", after.everything());

    // A fingerprint that is not one is refused rather than pinned.
    let nonsense = run(&app, &["key", "trust", "hello", "--yes"]);
    assert_ne!(nonsense.code, 0, "{}", nonsense.everything());
    assert!(nonsense.said("is not a fingerprint"), "{}", nonsense.everything());
}

/// O-12. A machine that has been running an earlier build has `settings.json`, and the upgrade must not lose it.
///
/// The whole promise in one test: the old file is read, the new file is written, the old one is still on disk under a
/// name that cannot be mistaken for the live one, the conversion is said once, and the second run says nothing.
#[test]
fn an_old_json_settings_file_is_converted_rather_than_refused_or_lost() {
    let dir = scratch("config-upgrade");
    let app = dir.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(
        app.join("settings.json"),
        r#"{"schema":1,"privacy":"full","motion":false,"sound":true,"pairing":"manual","port":0,"helper":null,"tools":[],"limits":{"memory_mb":512,"job_memory_mb":2048,"cpu_percent":50,"processes":32,"seconds":30}}"#,
    )
    .unwrap();

    let first = run(&app, &["settings"]);
    assert_eq!(first.code, 0, "{}", first.everything());
    // What the person had is still what the person has.
    assert!(first.said("privacy: full"), "the old setting was not applied:\n{}", first.everything());
    assert!(first.said("motion: off"), "{}", first.everything());

    let yaml = app.join("settings.yaml");
    let kept = app.join("settings.json.migrated");
    assert!(yaml.exists(), "the yaml was not written");
    assert!(!app.join("settings.json").exists(), "the old file is still under the name that looks live");
    assert!(kept.exists(), "the old file was thrown away rather than kept");
    let text = std::fs::read_to_string(&yaml).unwrap();
    assert!(text.starts_with("# proxtrace."), "the new file does not say what it is:\n{}", text);
    assert!(text.contains("privacy: full"), "{}", text);
    // And it says so, once, in the place a person reads.
    assert!(first.said("settings.json was read and written as settings.yaml"), "{}", first.everything());

    // The second run reads the yaml and has nothing to say about any of it.
    let second = run(&app, &["settings"]);
    assert_eq!(second.code, 0, "{}", second.everything());
    assert!(second.said("privacy: full"), "{}", second.everything());
    assert!(!second.said("was read and written as"), "the conversion was said twice:\n{}", second.everything());

    // A folder's policy behaves the same way: written as yaml, old json kept beside it.
    let workspace = dir.join("work");
    std::fs::create_dir_all(&workspace).unwrap();
    let workspace = workspace.to_string_lossy().to_string();
    let made = run(&app, &["policy", "--workspace", &workspace]);
    assert_eq!(made.code, 0, "{}", made.everything());
    let policy = the_policy_file(&app);
    assert_eq!(policy.extension().and_then(|e| e.to_str()), Some("yaml"), "{:?}", policy);
}
