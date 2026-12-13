//! Running a real tool, through the app, the way a person would.
//!
//! Every test starts the real binary and reads what it prints. The tool under test is a separate program on disk
//! with a folder, so the pipe, the handshake, the deadline and the refusal path are all exercised for real.

use std::path::PathBuf;
use std::process::Command;

/// The tool binary, built on demand if this test was run for one package rather than the whole workspace. Cargo puts
/// every bin in the same folder as the test executable's parent.
fn px_find() -> Option<PathBuf> {
    let mut path = std::env::current_exe().expect("a test executable has a path");
    path.pop(); // deps
    path.pop(); // debug
    path.push(format!("px-find{}", std::env::consts::EXE_SUFFIX));

    // No nested cargo here on purpose: running a build from inside a test competes with the build that started
    // the test, and the symptom is a test that fails once under load and never again. Skipping loudly is honest.
    if path.exists() {
        Some(path)
    } else {
        eprintln!("skipping: {} was not built, run cargo test --workspace", path.display());
        None
    }
}

/// A tool from the pack, by name. Same skip-if-not-built rule as above and the same reason.
fn packed(name: &str) -> Option<PathBuf> {
    let mut path = std::env::current_exe().expect("a test executable has a path");
    path.pop();
    path.pop();
    path.push(format!("{}{}", name, std::env::consts::EXE_SUFFIX));
    if path.exists() {
        Some(path)
    } else {
        eprintln!("skipping: {} was not built, run cargo test --workspace", path.display());
        None
    }
}

fn workspace(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("proxtrace-runner-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("src")).unwrap();
    std::fs::write(base.join("src/one.rs"), "fn main() {}\n// TODO: write this\n").unwrap();
    std::fs::write(base.join("src/two.rs"), "fn other() {}\n").unwrap();
    std::fs::canonicalize(&base).unwrap()
}

struct Outcome {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(arguments: &[&str]) -> Outcome {
    let output = Command::new(env!("CARGO_BIN_EXE_proxtrace"))
        .args(arguments)
        .env("PROXTRACE_APP_DIR", std::env::temp_dir().join("proxtrace-tool-tests"))
        .output()
        .expect("the app did not start");
    Outcome {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

#[test]
fn a_tool_says_what_it_is_before_anything_else_happens() {
    let root = workspace("describe");
    let Some(tool) = px_find() else { return };
    let out = run(&[
        "tool",
        tool.to_str().unwrap(),
        "--workspace",
        root.to_str().unwrap(),
        "--describe",
    ]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains("\"name\": \"find\""), "{}", out.stdout);
    assert!(out.stdout.contains("\"access\": \"read\""), "{}", out.stdout);
    assert!(out.stdout.contains("\"name\": \"grep\""), "{}", out.stdout);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_call_comes_back_with_what_the_tool_found() {
    let root = workspace("call");
    let Some(tool) = px_find() else { return };
    let out = run(&[
        "tool",
        tool.to_str().unwrap(),
        "--workspace",
        root.to_str().unwrap(),
        "--call",
        "grep",
        "text=TODO",
    ]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains("src/one.rs"), "{}", out.stdout);
    assert!(!out.stdout.contains("src/two.rs"), "{}", out.stdout);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_missing_argument_is_refused_with_the_arguments_own_code() {
    let root = workspace("missing");
    let Some(tool) = px_find() else { return };
    let out = run(&[
        "tool",
        tool.to_str().unwrap(),
        "--workspace",
        root.to_str().unwrap(),
        "--call",
        "grep",
    ]);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("px1.tool.missing_arg"), "{}", out.stderr);
    assert!(out.stderr.contains("text"), "{}", out.stderr);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn an_escape_is_refused_before_the_tool_does_any_work() {
    let root = workspace("escape");
    let Some(tool) = px_find() else { return };
    let out = run(&[
        "tool",
        tool.to_str().unwrap(),
        "--workspace",
        root.to_str().unwrap(),
        "--call",
        "grep",
        "text=x",
        "path=..",
    ]);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("px1.jail."), "{}", out.stderr);
    std::fs::remove_dir_all(&root).ok();
}

/// A tool that stops answering is stopped, and the app says so in the terms the agent needs: the tool, not the
/// folder.
#[test]
#[cfg(unix)]
fn a_tool_that_never_answers_is_stopped() {
    use std::os::unix::fs::PermissionsExt;

    let root = workspace("stuck");
    let script = root.join("hangs.sh");
    std::fs::write(
        &script,
        r#"#!/bin/sh
read line
echo '{"id":"1","ok":true,"result":{"protocol":"pxtool1","manifest":{"schema":1,"name":"hangs","version":"0.1.0","summary":"never answers","access":"read","commands":[{"name":"wait","summary":"wait forever","args":[]}]}}}'
sleep 60
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let started = std::time::Instant::now();
    let out = run(&[
        "tool",
        script.to_str().unwrap(),
        "--workspace",
        root.to_str().unwrap(),
        "--call",
        "wait",
        "--timeout",
        "300",
    ]);
    let waited = started.elapsed();

    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("px1.tool.stuck"), "{}", out.stderr);
    assert!(waited < std::time::Duration::from_secs(5), "the deadline was not honoured: {:?}", waited);
    std::fs::remove_dir_all(&root).ok();
}

// -------------------------------------------------------------------------------------------------------------
// The whole loop, through the app: pair, see what tools exist, call one.
// -------------------------------------------------------------------------------------------------------------

mod loop_through_the_app {
    use super::*;

    /// What the app wrote to its session record, wherever the per-folder record lives.
    fn session_record(app: &std::path::Path) -> String {
        let mut all = String::new();
        if let Ok(entries) = std::fs::read_dir(app.join("audit")) {
            for entry in entries.flatten() {
                if let Ok(text) = std::fs::read_to_string(entry.path().join("session.jsonl")) {
                    all.push_str(&text);
                }
            }
        }
        all
    }
    use proxtrace_core::auth::{b64_encode, AgentKey, SignedRequest};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::mpsc::{channel, Receiver};
    use std::time::{Duration, Instant};

    struct Running {
        child: std::process::Child,
        lines: Receiver<String>,
        seen: Vec<String>,
    }

    impl Running {
        fn start(app_dir: &std::path::Path, workspace: &std::path::Path, tool: &std::path::Path) -> Self {
            let mut child = Command::new(env!("CARGO_BIN_EXE_proxtrace"))
                .env("PROXTRACE_APP_DIR", app_dir)
                .arg("serve")
                .arg("--workspace")
                .arg(workspace)
                .arg("--port")
                .arg("0")
                .arg("--tool")
                .arg(tool)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("the app did not start");
            // Calling a program waits for a person, so this test is the person: ten yeses typed at the prompt, which
            // is exactly what somebody at a terminal would type. A server whose input ends instead gets refusals, and
            // that path has its own test.
            {
                let mut stdin = child.stdin.take().expect("stdin");
                std::thread::spawn(move || {
                    for _ in 0..10 {
                        if stdin.write_all(b"y\n").is_err() {
                            break;
                        }
                        let _ = stdin.flush();
                        std::thread::sleep(Duration::from_millis(20));
                    }
                });
            }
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

        fn expect(&mut self, prefix: &str) -> String {
            if let Some(line) = self.seen.iter().find(|line| line.starts_with(prefix)) {
                return line.trim_start_matches(prefix).trim().to_string();
            }
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    panic!("the app never printed {}", prefix);
                }
                match self.lines.recv_timeout(left) {
                    Ok(line) => {
                        let hit = line.starts_with(prefix);
                        self.seen.push(line);
                        if hit {
                            return self.seen.last().unwrap().trim_start_matches(prefix).trim().to_string();
                        }
                    }
                    Err(_) => panic!("the app never printed {}", prefix),
                }
            }
        }

        fn code_on_screen(&mut self) -> String {
            let line = {
                let mut found = None;
                for line in &self.seen {
                    if line.contains("the code is") {
                        found = Some(line.clone());
                    }
                }
                found
            };
            let line = match line {
                Some(line) => line,
                None => {
                    let deadline = Instant::now() + Duration::from_secs(15);
                    loop {
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            panic!("no code was ever shown");
                        }
                        match self.lines.recv_timeout(left) {
                            Ok(line) => {
                                let hit = line.contains("the code is");
                                self.seen.push(line);
                                if hit {
                                    break self.seen.last().unwrap().clone();
                                }
                            }
                            Err(_) => panic!("no code was ever shown"),
                        }
                    }
                }
            };
            line.rsplit(' ').next().unwrap().to_string()
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn ask(address: &str, raw: &[u8]) -> (u16, String) {
        let mut stream = std::net::TcpStream::connect(address.trim_start_matches("http://")).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        stream.write_all(raw).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let status = reply.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
        (status, reply)
    }

    fn signed(key: &AgentKey, method: &str, target: &str, body: &[u8], session: &str, nonce: &str) -> Vec<u8> {
        let mut request = SignedRequest::new(method, target, body, proxtrace_server::now_ms(), nonce, session);
        key.sign(&mut request);
        let mut raw = format!(
            "{} {} HTTP/1.1\r\nx-px-proto: px1\r\nx-px-agent: {}\r\nx-px-ts: {}\r\nx-px-nonce: {}\r\nx-px-sig: {}\r\nx-px-session: {}\r\ncontent-length: {}\r\n\r\n",
            method, target, b64_encode(&key.public_bytes()), request.ts_ms, request.nonce, request.sig, request.session_id, body.len()
        )
        .into_bytes();
        raw.extend_from_slice(body);
        raw
    }

    #[test]
    fn pair_then_list_tools_then_call_one() {
        let (app, workspace) = {
            let base = std::env::temp_dir().join(format!("proxtrace-loop-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            std::fs::create_dir_all(base.join("app")).unwrap();
            std::fs::create_dir_all(base.join("ws/src")).unwrap();
            std::fs::write(base.join("ws/src/lib.rs"), "// TODO: finish the thing\n").unwrap();
            (base.join("app"), base.join("ws"))
        };
        let root = std::fs::canonicalize(&workspace).unwrap();
        let Some(tool) = super::px_find() else { return };

        // A tool is approved by a person, once, before it exists as far as an agent is concerned. This is the
        // boundary the app puts between a path someone typed and a program that runs with their rights.
        let approved = Command::new(env!("CARGO_BIN_EXE_proxtrace"))
            .env("PROXTRACE_APP_DIR", &app)
            .arg("tool")
            .arg(&tool)
            .arg("--trust")
            .output()
            .expect("the approval did not run");
        assert!(
            approved.status.success(),
            "the tool could not be approved: {}{}",
            String::from_utf8_lossy(&approved.stdout),
            String::from_utf8_lossy(&approved.stderr)
        );

        let mut running = Running::start(&app, &root, &tool);
        let address = running.expect("listening:");
        let session = running.expect("session:");
        let tools_line = running.expect("tools:");
        // The name printed is the one the agent has to call, which is the name in the tool's own manifest, not the
        // name of the file on disk.
        assert!(tools_line.contains("find ("), "{}", tools_line);

        let agent = AgentKey::from_seed(&[5u8; 32]);
        let begin = b"{\"name\":\"laptop\"}".to_vec();
        let (status, _) = ask(&address, &signed(&agent, "POST", "/px1/pair/begin", &begin, "pair", "n1"));
        assert_eq!(status, 200);
        let code = running.code_on_screen();
        let prove = format!("{{\"code\":\"{}\"}}", code).into_bytes();
        let (status, _) = ask(&address, &signed(&agent, "POST", "/px1/pair/prove", &prove, "pair", "n2"));
        assert_eq!(status, 200);

        let (status, reply) = ask(&address, &signed(&agent, "GET", "/px1/tools", &[], &session, "n3"));
        assert_eq!(status, 200, "{}", reply);
        assert!(reply.contains("\"find\""), "{}", reply);

        let body = br#"{"tool":"find","command":"grep","args":{"text":"TODO"}}"#.to_vec();
        let (status, reply) = ask(&address, &signed(&agent, "POST", "/px1/tools/call", &body, &session, "n4"));
        assert_eq!(status, 200, "{}", reply);
        assert!(reply.contains("src/lib.rs"), "{}", reply);

        // And it is in the record, which is the half nobody can check by looking at the reply.
        let audit = session_record(&app);
        assert!(audit.contains("tool.intent"), "{}", audit);
        assert!(audit.contains("tool.done"), "{}", audit);

        std::fs::remove_dir_all(app.parent().unwrap()).ok();
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 2.1.0, the tool pack. The point of these is not that `edit` works — its own tests prove that — but that the app
// starts it, reads its manifest, admits a path and gets an answer back, which is the part that has to agree.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_edit_tool_describes_itself_to_the_app_as_a_write_tool_with_seven_commands() {
    let root = workspace("edit-describe");
    let Some(tool) = packed("px-edit") else { return };
    let out = run(&["tool", tool.to_str().unwrap(), "--workspace", root.to_str().unwrap(), "--describe"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains("\"name\": \"edit\""), "{}", out.stdout);
    assert!(out.stdout.contains("\"access\": \"write\""), "{}", out.stdout);
    for command in ["replace", "write", "insert", "mkdir", "move", "copy", "remove"] {
        assert!(out.stdout.contains(command), "{} is missing from the manifest:\n{}", command, out.stdout);
    }
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn an_edit_through_the_app_changes_the_file_it_named() {
    let root = workspace("edit-call");
    let Some(tool) = packed("px-edit") else { return };
    let out = run(&[
        "tool",
        tool.to_str().unwrap(),
        "--workspace",
        root.to_str().unwrap(),
        "--call",
        "replace",
        "path=src/two.rs",
        "find=fn other()",
        "with=fn renamed()",
    ]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let now = std::fs::read_to_string(root.join("src/two.rs")).unwrap();
    assert!(now.contains("fn renamed()"), "{}", now);
    std::fs::remove_dir_all(&root).ok();
}

/// The transfer pair, in the direction each is for: pull brings bytes out, push puts bytes in. Run against the same
/// file so the round trip is the assertion.
#[test]
fn a_file_pulled_out_of_the_workspace_can_be_pushed_back_into_it() {
    let root = workspace("transfer");
    let (Some(pull), Some(push)) = (packed("px-pull"), packed("px-push")) else { return };
    let out = run(&[
        "tool", pull.to_str().unwrap(), "--workspace", root.to_str().unwrap(), "--call", "file", "path=src/one.rs",
    ]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains("TODO"), "{}", out.stdout);

    let out = run(&[
        "tool",
        push.to_str().unwrap(),
        "--workspace",
        root.to_str().unwrap(),
        "--call",
        "file",
        "path=src/copied.rs",
        "content=fn copied() {}",
    ]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(std::fs::read_to_string(root.join("src/copied.rs")).unwrap(), "fn copied() {}");
    std::fs::remove_dir_all(&root).ok();
}

/// `run test` in a folder that is not a project refuses with the code that says why, through the whole stack. The
/// fake workspace has a `src` folder and nothing else, which is exactly the case an agent will hit.
#[test]
fn the_run_tool_says_which_files_it_would_have_looked_for() {
    let root = workspace("run-steps");
    let Some(tool) = packed("px-run") else { return };
    let out = run(&["tool", tool.to_str().unwrap(), "--workspace", root.to_str().unwrap(), "--call", "steps"]);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("px1.run.no_project"), "{}", out.stderr);
    assert!(out.stderr.contains("Cargo.toml"), "{}", out.stderr);
    std::fs::remove_dir_all(&root).ok();
}

/// A screenshot cannot be taken in a container with no display, and the tool has to say that rather than pretending.
/// What is being tested is the refusal path, not the picture.
#[test]
fn the_shot_tool_reports_whether_this_machine_can_capture_at_all() {
    let root = workspace("shot-info");
    let Some(tool) = packed("px-shot") else { return };
    let out = run(&["tool", tool.to_str().unwrap(), "--workspace", root.to_str().unwrap(), "--call", "info"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains("backend"), "{}", out.stdout);
    std::fs::remove_dir_all(&root).ok();
}
