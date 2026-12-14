//! The window, run for real.
//!
//! Everything else in the app tests reaches the program without a terminal. This file does not: it starts the screen
//! under a pseudo terminal, presses keys, and reads what a person would have seen. It is here because the screen is
//! the product, and a screen that compiles is not a screen that draws.
//!
//! The pseudo terminal comes from `script`, which is part of util-linux and is on every Linux machine this runs on.
//! Where it is missing the tests say so and pass, rather than failing for a reason that is not about the program.

#![cfg(unix)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

fn proxtrace() -> &'static str {
    env!("CARGO_BIN_EXE_proxtrace")
}

/// A folder of its own per test, so two tests never share a settings file or a record.
fn home(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("proxtrace-living-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("ws")).unwrap();
    std::fs::write(base.join("ws/note.txt"), "before\n").unwrap();
    base
}

fn have_script() -> bool {
    Command::new("script").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

/// Run the screen with a pseudo terminal attached, pressing the given keys with a pause between them so a frame is
/// drawn in between. The pause is what makes this a test of the screen rather than a test of the key parser.
fn watch(name: &str, keys: &[&str], extra: &[&str]) -> (String, bool) {
    watch_at(name, 30, keys, extra)
}

/// The same window, taller. The Policy tab draws its four sections one under the other, so on a 30 line terminal the
/// last of them is below the fold — which is answered by a line saying so, not by pretending the page is shorter.
fn watch_at(name: &str, lines: u16, keys: &[&str], extra: &[&str]) -> (String, bool) {
    let base = home(name);
    let mut command = String::new();
    command.push_str("PROXTRACE_APP_DIR=");
    command.push_str(&base.to_string_lossy());
    // The environment is set inside the shell because `script` runs a command line, not a program.
    command.push_str(&format!(" COLUMNS=100 LINES={} ", lines));
    command.push_str(proxtrace());
    command.push_str(" --workspace ");
    command.push_str(&base.join("ws").to_string_lossy());
    for argument in extra {
        command.push(' ');
        command.push_str(argument);
    }

    // An obsolete key sequence must fail in bounded time, not hang CI forever.
    let command = format!("timeout 15s env {}", command);
    let mut child = Command::new("script")
        .arg("-qec")
        .arg(&command)
        .arg("/dev/null")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("script should start");

    // Drain while typing. A full PTY output pipe otherwise freezes redraws and
    // batches all queued keys into a single tick, hiding intermediate panels.
    let mut stdout = child.stdout.take().expect("stdout");
    let mut stderr = child.stderr.take().expect("stderr");
    let out = std::thread::spawn(move || { let mut bytes = Vec::new(); stdout.read_to_end(&mut bytes).unwrap(); bytes });
    let err = std::thread::spawn(move || { let mut bytes = Vec::new(); stderr.read_to_end(&mut bytes).unwrap(); bytes });
    let mut stdin = child.stdin.take().expect("stdin");
    // These tests exercise the retained panels, not the conversation editor where
    // numbers and q are ordinary text. Enter the panels explicitly first.
    std::thread::sleep(Duration::from_millis(350));
    let _ = stdin.write_all(b"/panels\r");
    let _ = stdin.flush();
    for key in keys {
        std::thread::sleep(Duration::from_millis(350));
        let _ = stdin.write_all(key.as_bytes());
        let _ = stdin.flush();
    }
    drop(stdin);

    let status = child.wait().expect("script should finish");
    let mut text = String::from_utf8_lossy(&out.join().unwrap()).to_string();
    text.push_str(&String::from_utf8_lossy(&err.join().unwrap()));
    // A run that never quits is a failure worth seeing rather than a hang worth waiting for.
    let _ = Path::new("/dev/null");
    (text, status.success())
}

#[test]
fn the_window_draws_the_session_and_the_keys_move_between_tabs() {
    if !have_script() {
        eprintln!("no script on this machine, so the window cannot be shown to a pseudo terminal");
        return;
    }
    let (text, ok) = watch("tabs", &["2", "4", "3", "1", "q"], &[]);
    assert!(ok, "the window did not close cleanly:\n{}", text);

    // The frame itself: a title, the four tabs, and the keys that do something.
    assert!(text.contains("proxtrace"), "no title:\n{}", text);
    for tab in ["Session", "Policy", "Tools", "Settings"] {
        assert!(text.contains(tab), "the {} tab was not drawn:\n{}", tab, text);
    }
    assert!(text.contains("/help"), "the conversation help shortcut was not drawn:\n{}", text);

    // And each tab has a body of its own, drawn when its key was pressed. Policy and Settings are drawn as vertical
    // sections, so the three names down the left are there even for the rows the body is not showing.
    for section in ["What may be done", "Paths", "Kept out", "Unasked"] {
        assert!(text.contains(section), "the policy rail does not name {:?}:\n{}", section, text);
    }
    for section in ["The window", "Who gets in", "This machine", "Trust and tools"] {
        assert!(text.contains(section), "the settings rail does not name {:?}:\n{}", section, text);
    }
    assert!(text.contains("Privacy"), "the settings body was never drawn:\n{}", text);
    // The tools tab lists what an agent can actually call, which is the answer to "what can this thing do".
    assert!(text.contains("fs.edit"), "the tools tab was never drawn:\n{}", text);
    assert!(text.contains("Built in"), "the built-in tools were not marked as Built in:\n{}", text);
    assert!(text.contains("nothing has happened yet"), "the session said nothing:\n{}", text);
    // The session id is on the Session tab, because it is the one fact an agent cannot work out for itself: without it
    // a real agent can pair and then sign nothing.
    assert!(text.contains("ses_"), "the session id was nowhere on the screen:\n{}", text);

    // The tunnel is stopped with the window, which is the promise the app makes about closing it.
    assert!(text.contains("session closed"), "the window did not say it had closed:\n{}", text);
}

#[test]
fn the_window_shows_the_address_the_helper_announced() {
    if !have_script() {
        return;
    }
    let base = home("address");
    let helper = base.join("helper");
    std::fs::write(
        &helper,
        "#!/bin/sh\necho 'INF |  https://drawn-address.trycloudflare.com  |' >&2\nsleep 20\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // Two keys rather than one, because the address arrives while the window is already open and the frame that
    // shows it is the frame drawn after it arrived.
    let (text, ok) = watch("address-run", &["1", "q"], &["--helper", &helper.to_string_lossy()]);
    assert!(ok, "the window did not close cleanly:\n{}", text);
    // The header gives the address a fixed width and cuts a long one with an ellipsis, so the test looks for the
    // part that survives the cut.
    assert!(
        text.contains("drawn-address"),
        "the address the helper announced was not on the window:\n{}",
        text
    );
}

#[test]
fn with_no_helper_the_note_is_made_for_the_local_address_and_says_it_is_local() {
    // There is no tunnel to wait for, so a note that arrived only with a tunnel address would never arrive at all.
    // The local one is still worth copying: an agent on this machine is the common case while somebody is trying
    // the thing out, and it is the case where "this address is this machine only" is the sentence that matters.
    let (text, ok) = watch("no-helper", &["1", "q"], &["--helper", "none"]);
    assert!(ok, "the window did not close cleanly:\n{}", text);
    assert!(
        text.contains("127.0.0.1") || text.contains("localhost"),
        "the local address was not on the window:\n{}",
        text
    );
}

#[test]
fn the_policy_command_says_what_a_folder_allows_and_refuses_what_it_cannot_enforce() {
    let base = home("policy");
    let ws = base.join("ws");
    let app = base.to_string_lossy().to_string();

    let read = |args: &[&str]| -> (String, bool) {
        let out = Command::new(proxtrace())
            .args(args)
            .env("PROXTRACE_APP_DIR", &app)
            .output()
            .expect("the program should run");
        let mut text = String::from_utf8_lossy(&out.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        (text, out.status.success())
    };

    let (text, ok) = read(&["policy", "--workspace", &ws.to_string_lossy()]);
    assert!(ok, "reading the policy failed:\n{}", text);
    assert!(text.contains("allowed: read, write"), "the first policy is not the one described:\n{}", text);

    let (text, ok) = read(&["policy", "--workspace", &ws.to_string_lossy(), "--allow", "delete"]);
    assert!(ok, "allowing delete failed:\n{}", text);
    assert!(text.contains("delete"), "delete was not allowed:\n{}", text);

    // A capability this build does not enforce is refused rather than promised.
    let (text, ok) = read(&["policy", "--workspace", &ws.to_string_lossy(), "--allow", "network"]);
    assert!(!ok, "a capability with nothing behind it was accepted:\n{}", text);
    assert!(text.contains("not a capability this build enforces"), "{}", text);

    let (text, ok) = read(&["policy", "--workspace", &ws.to_string_lossy(), "--ignore", ".git", "--ignore", "target"]);
    assert!(ok, "{}", text);
    assert!(text.contains("kept out: .git, target"), "{}", text);

    // A second call adds to that list rather than replacing it, which is what a person means by naming one more
    // thing to keep out, and `--no-ignore` takes one away without reciting the rest.
    let (text, ok) = read(&["policy", "--workspace", &ws.to_string_lossy(), "--ignore", "secrets"]);
    assert!(ok, "{}", text);
    assert!(text.contains("kept out: .git, target, secrets"), "a pattern replaced the list instead of joining it: {}", text);
    let (text, ok) = read(&["policy", "--workspace", &ws.to_string_lossy(), "--no-ignore", "target"]);
    assert!(ok, "{}", text);
    assert!(text.contains("kept out: .git, secrets"), "{}", text);
    assert!(!text.contains("target"), "the pattern that was taken away is still there: {}", text);

    // An export goes somewhere the agent cannot write, or it is refused.
    let inside = ws.join("policy.json");
    let (text, ok) = read(&[
        "policy",
        "--workspace",
        &ws.to_string_lossy(),
        "--export",
        &inside.to_string_lossy(),
    ]);
    assert!(!ok, "an export inside the workspace was written:\n{}", text);
    assert!(text.contains("could be rewritten by the agent"), "{}", text);
    assert!(!inside.exists(), "the refused export left a file behind");

    let outside = base.join("policy-export.yaml");
    let (text, ok) = read(&[
        "policy",
        "--workspace",
        &ws.to_string_lossy(),
        "--export",
        &outside.to_string_lossy(),
    ]);
    assert!(ok, "{}", text);
    let written = std::fs::read_to_string(&outside).unwrap();
    // O-12: YAML, opening with the sentence that says what the file is. The keys are the same ones.
    assert!(written.starts_with("# proxtrace."), "the export does not say what it is:\n{}", written);
    assert!(written.contains("schema:"), "the export is not the document it claims:\n{}", written);
    assert!(written.contains("ignore:"), "the export left out the ignore list:\n{}", written);
    // And it imports back, which is the only property an export has to have.
    let (text, ok) = read(&["settings", "--import", &outside.to_string_lossy()]);
    assert!(ok, "the yaml export would not import:\n{}", text);
}

#[test]
fn the_window_says_what_it_did_about_the_installed_apps_entry() {
    // Windows is where the entry exists, and this machine is not Windows, so the honest thing to check here is that
    // the app neither claims an entry it did not write nor fails to start over it. The Windows path is the same call.
    let (text, ok) = watch("register-note", &["q"], &[]);
    assert!(ok, "the window did not close cleanly:\n{}", text);
    assert!(
        !text.contains("installed apps entry could not be written"),
        "the app complained about a per-platform gap on a platform that has no such list:\n{}",
        text
    );
}

#[test]
fn the_permission_list_can_be_read_and_changed_from_the_command_line() {
    let base = home("perms");
    std::fs::create_dir_all(base.join("ws")).unwrap();
    let ws = base.join("ws");
    let app = base.to_string_lossy().to_string();
    let read = |args: &[&str]| -> (String, bool) {
        let out = Command::new(proxtrace())
            .args(args)
            .env("PROXTRACE_APP_DIR", &app)
            .output()
            .expect("the program should run");
        let mut text = String::from_utf8_lossy(&out.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        (text, out.status.success())
    };

    // Every tool is listed, not only the ones somebody changed: a list of changes cannot tell you that a tool which
    // should be asking is not.
    let (text, ok) = read(&["policy", "--workspace", &ws.to_string_lossy()]);
    assert!(ok, "reading the policy failed:\n{}", text);
    assert!(text.contains("fs.read auto"), "reading should run unasked:\n{}", text);
    assert!(text.contains("fs.write ask"), "writing should wait for a person:\n{}", text);

    let (text, ok) = read(&["policy", "--workspace", &ws.to_string_lossy(), "--tool", "fs.write:deny"]);
    assert!(ok, "denying a tool failed:\n{}", text);
    assert!(text.contains("fs.write deny"), "the change is not in force:\n{}", text);

    // The file keeps only the change, so the next read shows the tool as denied rather than the default.
    let (text, ok) = read(&["policy", "--workspace", &ws.to_string_lossy()]);
    assert!(ok, "{}", text);
    assert!(text.contains("fs.write deny"), "the change did not survive the file:\n{}", text);

    let (text, ok) = read(&["policy", "--workspace", &ws.to_string_lossy(), "--no-tool", "fs.write"]);
    assert!(ok, "{}", text);
    assert!(text.contains("fs.write ask"), "going back to the default did not:\n{}", text);

    // A word that is not a mode is refused rather than guessed at.
    let (text, ok) = read(&["policy", "--workspace", &ws.to_string_lossy(), "--tool", "fs.write:maybe"]);
    assert!(!ok, "a mode nobody can act on was accepted:\n{}", text);
    assert!(text.contains("is not auto, ask or deny"), "{}", text);
}

#[test]
fn the_policy_tab_lists_what_each_tool_does_unasked() {
    // Three `]` presses walk the rail to the last section, which is the one with the tools in it. Since 1.10.0 the body
    // draws one section at a time (O-13), so the question this test asks is whether the tools are the page — not
    // whether they are somewhere below the fold.
    // What this test can prove on a pseudo terminal is that the tab draws and that the rail names its four sections.
    // What the *page* holds is proved where it can be read without a race: `live.rs`'s
    // `the_last_section_draws_the_tools_and_nothing_else`, which asserts the section's name, its sentence and its rows
    // against a real frame. This harness reads the frame from *before* the key it just sent, so a page reached on the
    // last press is a page the transcript may never show.
    let (text, ok) = watch_at("modes", 44, &["2", "]", "q"], &[]);
    assert!(ok, "the window did not close cleanly:\n{}", text);
    for wanted in ["What may be done", "Paths", "Kept out", "Unasked"] {
        assert!(text.contains(wanted), "the rail does not name {:?}:\n{}", wanted, text);
    }
    // The footer is covered where it can be seen: a hint owns the bottom line for a few seconds after the session
    // starts, so the key guide is tested in the screen crate where the hint is empty.
}

#[test]
fn settings_are_written_once_and_read_back_by_the_next_run() {
    let base = home("settings");
    let app = base.to_string_lossy().to_string();

    let run = |args: &[&str]| -> (String, bool) {
        let out = Command::new(proxtrace()).args(args).env("PROXTRACE_APP_DIR", &app).output().expect("runs");
        let mut text = String::from_utf8_lossy(&out.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        (text, out.status.success())
    };

    // The first run of the app records secrets as secrets, because that is the setting to choose with a default.
    let (text, ok) = run(&["settings"]);
    assert!(ok, "{}", text);
    assert!(text.contains("privacy: redacted"), "the first setting is not the one described:\n{}", text);
    assert!(text.contains("motion: on"), "{}", text);

    let (text, ok) = run(&["settings", "--privacy", "full", "--motion", "off"]);
    assert!(ok, "{}", text);
    assert!(text.contains("privacy: full"), "{}", text);
    assert!(text.contains("motion: off"), "{}", text);

    let (text, ok) = run(&["settings"]);
    assert!(ok, "{}", text);
    assert!(text.contains("privacy: full"), "the setting did not survive the run:\n{}", text);
    assert!(text.contains("motion: off"), "the setting did not survive the run:\n{}", text);

    // O-12: the file a person opens is YAML, and it says so at the top.
    let stored = std::fs::read_to_string(base.join("settings.yaml")).unwrap();
    assert!(stored.starts_with("# proxtrace."), "the settings file does not say what it is:\n{}", stored);
    let parsed: serde_json::Value = serde_norway::from_str(&stored).expect("settings should be yaml");
    assert_eq!(parsed["privacy"], "full");
    assert_eq!(parsed["motion"], false);
}

#[test]
fn an_import_naming_something_the_app_does_not_know_is_refused_whole() {
    let base = home("import");
    let app = base.to_string_lossy().to_string();

    let run = |args: &[&str]| -> (String, bool) {
        let out = Command::new(proxtrace()).args(args).env("PROXTRACE_APP_DIR", &app).output().expect("runs");
        let mut text = String::from_utf8_lossy(&out.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        (text, out.status.success())
    };

    let (_, ok) = run(&["settings", "--privacy", "redacted"]);
    assert!(ok, "the setting that must not change could not be written");

    let strange = base.join("strange.json");
    std::fs::write(&strange, r#"{"schema": 1, "settings": {"privacy": "full", "surprise": true}}"#).unwrap();
    let (text, ok) = run(&["settings", "--import", &strange.to_string_lossy()]);
    assert!(!ok, "a document with a key this version does not know was accepted:\n{}", text);
    assert!(text.contains("surprise"), "the refusal did not name the key:\n{}", text);

    // Nothing changed: not the key it did not know, and not the one it did.
    let (text, ok) = run(&["settings"]);
    assert!(ok, "{}", text);
    assert!(text.contains("privacy: redacted"), "a refused import still changed the settings:\n{}", text);

    let wrong_schema = base.join("wrong-schema.json");
    std::fs::write(&wrong_schema, r#"{"schema": 2, "settings": {"privacy": "full"}}"#).unwrap();
    let (text, ok) = run(&["settings", "--import", &wrong_schema.to_string_lossy()]);
    assert!(!ok, "a document from a version that does not exist was accepted:\n{}", text);
    assert!(text.contains("version 2"), "the refusal did not name the version:\n{}", text);
    assert!(text.contains("refused rather than half read"), "{}", text);
}

#[test]
fn a_settings_file_the_app_cannot_read_is_said_out_loud_rather_than_ignored() {
    let base = home("broken");
    let app = base.to_string_lossy().to_string();
    std::fs::write(base.join("settings.yaml"), "port: [not closed\n").unwrap();
    let out = Command::new(proxtrace()).arg("settings").env("PROXTRACE_APP_DIR", &app).output().expect("runs");
    let text = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!out.status.success(), "a broken settings file was accepted");
    assert!(text.contains("settings.yaml"), "the refusal did not say which file:\n{}", text);
}

/// Start `serve`, read what it says for a moment, and stop it. The printed mode is a server, so it does not end on
/// its own; what this is interested in is the lines before the first request.
fn serve_for_a_moment(app: &std::path::Path, workspace: &Path, tool: &Path) -> String {
    use std::io::{BufRead, BufReader};

    let mut child = Command::new(proxtrace())
        .arg("serve")
        .arg("--workspace")
        .arg(workspace)
        .arg("--tool")
        .arg(tool)
        .arg("--port")
        .arg("0")
        .env("PROXTRACE_APP_DIR", app)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the app should start");

    let stdout = child.stdout.take().expect("stdout");
    let mut text = String::new();
    let mut lines = BufReader::new(stdout).lines();
    while let Some(Ok(line)) = lines.next() {
        text.push_str(&line);
        text.push('\n');
        if line.starts_with("pairing:") {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    text
}

#[test]
fn a_tool_that_nobody_approved_is_not_started_and_the_reason_is_printed() {
    let base = home("unapproved");
    let program = base.join("a-program");
    std::fs::write(&program, b"#!/bin/sh\nexit 0\n").unwrap();
    let text = serve_for_a_moment(&base, &base.join("ws"), &program);
    // The app is still a session; it just has no tools in it, and says which file was left out and why.
    assert!(text.contains("has not been approved"), "{}", text);
    assert!(text.contains("tools: none"), "{}", text);
}

/// The tool that ships with the app, from the same build as this test. Nothing is built here: a nested cargo inside a
/// test competes with the build that started it.
fn px_find() -> Option<PathBuf> {
    let mut path = std::env::current_exe().expect("a test executable has a path");
    path.pop();
    path.pop();
    path.push(format!("px-find{}", std::env::consts::EXE_SUFFIX));
    if path.exists() {
        Some(path)
    } else {
        eprintln!("skipping: {} was not built, run cargo test --workspace", path.display());
        None
    }
}

#[test]
fn a_tool_that_was_approved_runs_and_the_approval_is_by_hash_of_the_file() {
    let Some(program) = px_find() else { return };
    let base = home("approved");
    let app = base.to_string_lossy().to_string();

    // Not approved yet, so naming it does not start it.
    let before = serve_for_a_moment(&base, &base.join("ws"), &program);
    assert!(before.contains("has not been approved"), "{}", before);

    let trust = Command::new(proxtrace())
        .arg("tool")
        .arg(&program)
        .arg("--trust")
        .env("PROXTRACE_APP_DIR", &app)
        .output()
        .expect("runs");
    assert!(
        trust.status.success(),
        "the approval failed: {}{}",
        String::from_utf8_lossy(&trust.stdout),
        String::from_utf8_lossy(&trust.stderr)
    );
    let said = String::from_utf8_lossy(&trust.stdout).to_string();
    // The name is the one the tool answers to, not the name of the file.
    assert!(said.contains("approved: find as "), "{}", said);
    // The sentence that keeps the app honest about what a hash is.
    assert!(said.contains("not what it does"), "{}", said);

    let stored = std::fs::read_to_string(base.join("tools.json")).unwrap();
    assert!(stored.contains("\"find\""), "{}", stored);
    assert!(stored.contains("\"blake3\""), "{}", stored);

    let allowed = serve_for_a_moment(&base, &base.join("ws"), &program);
    assert!(allowed.contains("find ("), "the approved tool was not offered:\n{}", allowed);
    assert!(!allowed.contains("has not been approved"), "{}", allowed);

    // Changing the file changes the hash, so the approval no longer describes it. A tool that was rebuilt overnight
    // is a different program until a person says otherwise.
    let mut bytes = std::fs::read(&program).unwrap();
    bytes.push(0);
    std::fs::write(&program, bytes).unwrap();
    let refused = serve_for_a_moment(&base, &base.join("ws"), &program);
    assert!(refused.contains("has not been approved"), "a changed file was still trusted:\n{}", refused);
}

#[test]
fn the_program_says_which_version_it_is() {
    // The version is not decoration. An update is checked against a signed manifest naming a version, so the version a
    // running program reports is the thing the next one is compared with. The only way to know what you are running
    // is for it to answer this.
    let out = Command::new(proxtrace()).arg("--version").output().expect("runs");
    assert!(out.status.success());
    let said = String::from_utf8_lossy(&out.stdout).to_string();
    assert_eq!(said.trim(), format!("proxtrace {}", env!("CARGO_PKG_VERSION")));
}
