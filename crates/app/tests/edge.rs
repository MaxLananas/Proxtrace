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
    let output = Command::new(env!("CARGO_BIN_EXE_proxtrace"))
        .env("PROXTRACE_APP_DIR", app_dir)
        .args(args)
        .output()
        .expect("the app did not start");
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
    let mut manifest = pinned(env!("CARGO_PKG_VERSION"), payload, DEV_SEED);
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
    let mut manifest = pinned(&newer_than_this_build(), payload, DEV_SEED);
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
    let mut manifest = pinned(&newer_than_this_build(), payload, DEV_SEED);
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
    let mut manifest = pinned(&newer_than_this_build(), payload, DEV_SEED);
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
    let mut manifest = pinned(&newer_than_this_build(), payload, DEV_SEED);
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
        if all.contains("Every write can be taken back") {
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
