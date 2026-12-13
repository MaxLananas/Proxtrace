//! The client in `clients/` against the real program.
//!
//! A document about a protocol is a document that can be wrong for a year without anyone noticing, and a client that
//! is tested only against itself proves the same thing. This pairs with the real app through the real signing code:
//! the client makes a key, signs the canonical string with its own Ed25519, asks to be let in, gives the code a person
//! reads off the screen, keeps the session id it is handed, and then reads a file. If the canonical string, the base64,
//! the headers or the key derivation drift anywhere, this is the test that says so.
//!
//! It skips rather than fails when the tools are missing: python3 and the `blake3` package. A test that cannot run is a
//! test that should say why, not a test that turns red on somebody's machine for a reason that is not about the code.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// The repository's client, from this crate's own folder, without assuming a separator.
fn client() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|crates| crates.parent())
        .expect("the test crate is inside the repository")
        .join("clients")
        .join("proxtrace_agent.py")
}

/// python3 that can import blake3, or the reason there is none.
fn python() -> Result<String, String> {
    for name in ["python3", "python"] {
        let probe = Command::new(name).args(["-c", "import blake3, sys; sys.exit(0)"]).output();
        if let Ok(out) = probe {
            if out.status.success() {
                return Ok(name.to_string());
            }
        }
    }
    Err("no python with blake3 on this machine (pip install blake3)".to_string())
}

struct Running {
    child: Child,
    lines: Receiver<String>,
    seen: Vec<String>,
}

impl Running {
    fn start(app_dir: &std::path::Path, workspace: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_proxtrace"))
            .env("PROXTRACE_APP_DIR", app_dir)
            .arg("serve")
            .arg("--workspace")
            .arg(workspace)
            .arg("--port")
            .arg("0")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the app did not start");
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

    fn wait_for(&mut self, needle: &str, timeout: Duration) -> String {
        if let Some(line) = self.seen.iter().find(|line| line.contains(needle)) {
            return line.clone();
        }
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                panic!("the app never said {}. it said:\n{}", needle, self.seen.join("\n"));
            }
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let hit = line.contains(needle);
                    self.seen.push(line);
                    if hit {
                        return self.seen.last().unwrap().clone();
                    }
                }
                Err(_) => panic!("the app never said {}. it said:\n{}", needle, self.seen.join("\n")),
            }
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_shipped_client_pairs_with_the_real_app_and_reads_a_file() {
    let python = match python() {
        Ok(python) => python,
        Err(reason) => {
            eprintln!("skipping: {}", reason);
            return;
        }
    };
    let base = std::env::temp_dir().join(format!("proxtrace-client-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("app")).unwrap();
    std::fs::create_dir_all(base.join("ws")).unwrap();
    std::fs::write(base.join("ws/notes.txt"), "read through the client\n").unwrap();
    // The code alone admits, so the test does not need hands. What it is proving is the signature, not the desk.
    std::fs::write(base.join("app/settings.json"), r#"{"schema": 1, "pairing": "auto"}"#).unwrap();
    let key = base.join("agent.key");

    let mut running = Running::start(&base.join("app"), &base.join("ws"));
    let address = running
        .wait_for("listening: ", Duration::from_secs(20))
        .split("listening:")
        .nth(1)
        .unwrap()
        .trim()
        .to_string();

    let made = Command::new(&python).arg(client()).args(["keygen", "--key"]).arg(&key).output().unwrap();
    assert!(made.status.success(), "keygen failed: {}", String::from_utf8_lossy(&made.stderr));

    // `pair` asks a person to read the code, so it runs with its input held open until the code exists.
    let mut pairing = Command::new(&python)
        .arg(client())
        .args(["pair", "--address", &address, "--key"])
        .arg(&key)
        .args(["--name", "laptop"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let code = running.wait_for("the code is", Duration::from_secs(20));
    let code = code.rsplit(' ').next().unwrap().to_string();
    pairing.stdin.as_mut().unwrap().write_all(format!("{}\n", code).as_bytes()).unwrap();
    let paired = pairing.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&paired.stdout);
    assert!(paired.status.success(), "pairing failed: {}\n{}", said, String::from_utf8_lossy(&paired.stderr));
    assert!(said.contains("paired; session ses_"), "the client did not keep a session id: {}", said);
    assert!(key.with_extension("key.session").exists() || std::path::Path::new(&format!("{}.session", key.display())).exists());

    // And now a signed read, which is only answered if the client signed the same seven lines the app verifies.
    let read = Command::new(&python)
        .arg(client())
        .args(["read", "--address", &address, "--key"])
        .arg(&key)
        .args(["--path", "notes.txt"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&read.stdout);
    assert!(read.status.success(), "the read was refused: {}\n{}", said, String::from_utf8_lossy(&read.stderr));
    assert!(said.contains("read through the client"), "the file came back as something else: {}", said);

    // A request signed once and sent twice is refused as a replay only if the nonce is reused: the client makes a new
    // one each time, which is the thing to check — that two calls in a row both work.
    let again = Command::new(&python)
        .arg(client())
        .args(["hello", "--address", &address, "--key"])
        .arg(&key)
        .output()
        .unwrap();
    assert!(again.status.success(), "the second call failed: {}", String::from_utf8_lossy(&again.stdout));

    std::fs::remove_dir_all(&base).ok();
}
