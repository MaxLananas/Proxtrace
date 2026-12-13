//! Starting a program, keeping its output to a sensible size, and not hanging when it does not stop.
//!
//! Two tools need this and they need the same things from it, so it is one file: a working directory inside the
//! folder, a deadline, and the **end** of the output rather than the beginning. That last one is a judgement: a
//! compiler's error is at the bottom, a test runner's summary is at the bottom, and the first 64 KB of a failing build
//! is usually the word "Compiling" repeated four hundred times.
//!
//! Output goes to a temporary file rather than to a pipe. A pipe fills up and the child blocks writing to it while the
//! parent waits for it to exit, which is the classic way a tool hangs for exactly as long as its deadline; a file has
//! no such opinion, and capping the read afterwards costs nothing.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How much of the end of a program's output is kept. Big enough for a compiler's worst day, small enough that the
/// answer fits through a line protocol without becoming a problem of its own.
pub const TAIL_BYTES: u64 = 64 * 1024;

/// What a program did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// The exit code, or `None` when it was killed or a signal ended it.
    pub code: Option<i32>,
    pub ok: bool,
    pub timed_out: bool,
    /// The last [`TAIL_BYTES`] of each stream, decoded leniently: a test that emits invalid utf-8 should still have
    /// its summary read.
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub ms: u64,
    /// The command line, so the answer says what was run rather than only what came out.
    pub ran: Vec<String>,
}

/// Which environment variables a program gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Env {
    /// Everything this tool was given. What a build needs: `PATH`, `CARGO_HOME`, `TMPDIR`, and whatever the project's
    /// own tooling reads.
    Inherit,
    /// A fixed list. What a shell gets, because an environment is not part of a folder and an agent that can read
    /// `AWS_SECRET_ACCESS_KEY` through `$env:` has been given more than a workspace.
    Whitelist,
}

/// The names a whitelisted child keeps. Everything here is either needed to start a process at all or is a location
/// rather than a secret.
pub const KEPT: [&str; 16] = [
    "PATH",
    "PATHEXT",
    "ComSpec",
    "COMSPEC",
    "SystemRoot",
    "SYSTEMROOT",
    "windir",
    "TEMP",
    "TMP",
    "TMPDIR",
    "HOME",
    "USERPROFILE",
    "LOCALAPPDATA",
    "APPDATA",
    "PSModulePath",
    "LANG",
];

/// Run one program and wait, but not for ever.
pub fn run(program: &str, argv: &[String], cwd: &Path, env: Env, deadline: Duration) -> Result<Outcome, String> {
    let stamp = std::process::id() as u64
        ^ std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
    let out_path: PathBuf = std::env::temp_dir().join(format!("proxtrace-out-{:x}", stamp));
    let err_path: PathBuf = std::env::temp_dir().join(format!("proxtrace-err-{:x}", stamp));
    let out_file = std::fs::File::create(&out_path).map_err(|e| format!("cannot make a place for output: {}", e))?;
    let err_file = std::fs::File::create(&err_path).map_err(|e| format!("cannot make a place for output: {}", e))?;

    let mut command = Command::new(program);
    command
        .args(argv)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::from(out_file))
        .stderr(Stdio::from(err_file));
    if env == Env::Whitelist {
        command.env_clear();
        for name in KEPT {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }

    let started = Instant::now();
    let mut child = command
        .spawn()
        .map_err(|e| format!("{} could not be started: {}", program, e))?;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if started.elapsed() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(format!("{} could not be waited for: {}", program, e));
            }
        }
    };

    let (stdout, out_cut) = tail(&out_path);
    let (stderr, err_cut) = tail(&err_path);
    let _ = std::fs::remove_file(&out_path);
    let _ = std::fs::remove_file(&err_path);
    let code = status.and_then(|status| status.code());
    let mut ran = vec![program.to_string()];
    ran.extend(argv.iter().cloned());
    Ok(Outcome {
        code,
        ok: matches!(code, Some(0)),
        timed_out,
        stdout,
        stderr,
        truncated: out_cut || err_cut,
        ms: started.elapsed().as_millis() as u64,
        ran,
    })
}

/// The end of a file, decoded leniently. `true` means something was dropped off the front of it.
fn tail(path: &Path) -> (String, bool) {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return (String::new(), false),
    };
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let cut = size > TAIL_BYTES;
    if cut {
        let _ = file.seek(SeekFrom::Start(size - TAIL_BYTES));
    }
    let mut bytes = Vec::new();
    let _ = file.read_to_end(&mut bytes);
    (String::from_utf8_lossy(&bytes).to_string(), cut)
}

#[cfg(test)]
mod tests {
    // Every test in here runs a real program, so they are unix only; on windows the module is empty and the import
    // would be an unused one, which this workspace treats as an error.
    #[cfg(unix)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_program_that_succeeds_says_so_and_its_output_comes_back() {
        let dir = std::env::temp_dir();
        let outcome = run("/bin/sh", &["-c".to_string(), "echo hello".to_string()], &dir, Env::Inherit, Duration::from_secs(5))
            .expect("sh runs on this machine");
        assert!(outcome.ok);
        assert_eq!(outcome.stdout.trim(), "hello");
        assert_eq!(outcome.ran[0], "/bin/sh");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_overstays_its_deadline_is_killed_and_that_is_not_an_error_about_the_tool() {
        let dir = std::env::temp_dir();
        let outcome = run(
            "/bin/sh",
            &["-c".to_string(), "sleep 5".to_string()],
            &dir,
            Env::Inherit,
            Duration::from_millis(150),
        )
        .expect("sh runs on this machine");
        assert!(outcome.timed_out, "{:?}", outcome);
        assert!(!outcome.ok);
        assert!(outcome.ms < 3000, "it took {} ms to give up", outcome.ms);
    }

    #[cfg(unix)]
    #[test]
    fn a_whitelisted_child_keeps_a_path_and_loses_a_secret() {
        let dir = std::env::temp_dir();
        std::env::set_var("PROXTRACE_TEST_SECRET", "should-not-survive");
        let outcome = run(
            "/bin/sh",
            &["-c".to_string(), "echo \"[$PROXTRACE_TEST_SECRET]\"".to_string()],
            &dir,
            Env::Whitelist,
            Duration::from_secs(5),
        )
        .expect("sh runs on this machine");
        assert_eq!(outcome.stdout.trim(), "[]", "a variable that is not on the kept list reached the child");
    }

    #[cfg(unix)]
    #[test]
    fn only_the_end_of_a_long_output_is_kept_and_the_answer_says_so() {
        let dir = std::env::temp_dir();
        let outcome = run(
            "/bin/sh",
            &["-c".to_string(), "yes proxtrace | head -n 200000".to_string()],
            &dir,
            Env::Inherit,
            Duration::from_secs(20),
        )
        .expect("sh runs on this machine");
        assert!(outcome.truncated, "a 1 MB output was kept whole");
        assert!(outcome.stdout.len() as u64 <= TAIL_BYTES + 64, "kept {} bytes", outcome.stdout.len());
    }
}
