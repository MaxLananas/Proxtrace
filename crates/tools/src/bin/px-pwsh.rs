//! Run PowerShell, on purpose, with a person in the loop.
//!
//! This is the one tool in this pack that can leave the folder, and every word around it should say so rather than
//! making it look like the others:
//!
//! * **It is arbitrary code.** `Get-ChildItem ..\..` works. `Remove-Item -Recurse C:\` works if the account allows it.
//!   The folder line is a promise the *app's own* file operations keep; a shell is the operation that opts out of it,
//!   and pretending otherwise would be the single dishonest sentence in this program.
//! * **So it asks.** Every tool call already stops at the window by default (`tools.call` is `ask`), and the question
//!   names the command rather than the word "pwsh". A person who is being asked "run pwsh: Remove-Item …" can say no.
//! * **And it is not the first thing to reach for.** `edit` changes a file, `run test` runs the tests, `find` searches;
//!   those are the tools that keep the promise. This one is for the things none of them do.
//!
//! Two more decisions worth naming. The environment is **whitelisted**, because an environment is not part of a folder
//! and `$env:AWS_SECRET_ACCESS_KEY` is not part of a workspace. And the output is the **end** of the streams, because
//! a PowerShell error is at the bottom.

use proxtrace_core::errors::ToolError;
use proxtrace_core::tool::Manifest;
use proxtrace_tools::place::{number, optional_text, text, Place};
use proxtrace_tools::process::{self, Env};
use proxtrace_tools::protocol::{serve, Tool};
use serde_json::{json, Map, Value};
use std::io::BufReader;
use std::path::PathBuf;
use std::time::Duration;

const MANIFEST: &str = r#"{
  "schema": 1,
  "name": "pwsh",
  "version": "0.1.0",
  "summary": "Run PowerShell — arbitrary code, with your rights, able to leave the workspace. Every call says what it does and asks first",
  "access": "write",
  "timeout_ms": 180000,
  "commands": [
    {
      "name": "run",
      "summary": "Run one PowerShell command line in the workspace",
      "args": [
        { "name": "command", "kind": "text", "summary": "the command, exactly as you would type it", "required": true },
        { "name": "explain", "kind": "text", "summary": "what this command does and why, in your own words; the person reads it before saying yes", "required": true },
        { "name": "cwd", "kind": "path", "summary": "the folder to start in", "default": "." },
        { "name": "timeout", "kind": "number", "summary": "seconds to allow, up to 180", "default": 120 }
      ]
    },
    {
      "name": "version",
      "summary": "Say which PowerShell is here, and where it is",
      "args": []
    }
  ]
}"#;

pub const MISSING: &str = "px1.pwsh.missing";
pub const NOTHING_TO_RUN: &str = "px1.pwsh.nothing";
/// Refused because nobody said what the command does. The app uses the same code, so an agent that reads it once has
/// read it everywhere.
pub const NO_EXPLANATION: &str = "px1.pwsh.no_explanation";

/// Where PowerShell is on this machine, if it is. Shared with `shot`, which captures the screen through it on windows.
pub use proxtrace_tools::shell::find_powershell as find_shell;

struct Pwsh {
    place: Place,
    /// Which shell to use. A field rather than a call so a test can point it at a stand-in and prove the argv, the
    /// working directory and the deadline without needing PowerShell installed.
    shell: Option<PathBuf>,
}

impl Pwsh {
    fn run(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let Some(shell) = &self.shell else {
            return Err(ToolError::new(
                MISSING,
                "pwsh: there is no PowerShell on this machine, so there is nothing to run".to_string(),
            )
            .hint("this tool needs pwsh (7) or powershell.exe; without one, the other tools still work"));
        };
        let command = text(args, "command")?;
        if command.trim().is_empty() {
            return Err(ToolError::new(NOTHING_TO_RUN, "pwsh: the command is empty"));
        }
        // Required, not optional. The person being asked to approve this is the one who pays for a command they did not
        // understand, and an agent that cannot say what a line of PowerShell does has not finished thinking about it.
        // The same check runs in the app before the question is raised; this one is for the tool called by hand.
        let explain = text(args, "explain")?.trim().to_string();
        if explain.is_empty() {
            return Err(ToolError::new(
                NO_EXPLANATION,
                "pwsh: nothing said what this command does, so it was not run".to_string(),
            )
            .hint("pass \"explain\": one sentence in your own words about what it does and why; a person is being asked to allow it"));
        }
        let cwd = self.place.existing(&optional_text(args, "cwd").unwrap_or_else(|| ".".to_string()))?;
        if !cwd.is_dir() {
            return Err(ToolError::new("px1.pwsh.not_a_folder", format!("pwsh: {}: that is a file", cwd.display())));
        }
        let seconds = number(args, "timeout").unwrap_or(120).clamp(1, 180);
        // No profile: somebody's `$PROFILE` is their machine talking, not the thing the agent asked for. No
        // interaction: a prompt nobody can see is a process that never ends.
        let argv = vec![
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-Command".to_string(),
            command.clone(),
        ];
        let outcome = process::run(
            &shell.to_string_lossy(),
            &argv,
            &cwd,
            Env::Whitelist,
            Duration::from_secs(seconds),
        )
        .map_err(|e| ToolError::new("px1.pwsh.cannot_start", format!("pwsh: {}", e)))?;
        Ok(json!({
            "command": command,
            "explain": explain,
            "cwd": cwd.to_string_lossy(),
            "shell": shell.to_string_lossy(),
            "ok": outcome.ok,
            "code": outcome.code,
            "timed_out": outcome.timed_out,
            "seconds": (outcome.ms as f64 / 1000.0 * 10.0).round() / 10.0,
            "stdout": outcome.stdout,
            "stderr": outcome.stderr,
            "truncated": outcome.truncated,
            // Said in the answer as well as in the manifest, because the answer is what gets read afterwards.
            "note": "this ran with your rights and could reach outside the workspace",
        }))
    }

    fn version(&self) -> Result<Value, ToolError> {
        let Some(shell) = &self.shell else {
            return Ok(json!({ "shell": Value::Null, "note": "there is no PowerShell on this machine" }));
        };
        let argv = vec![
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-Command".to_string(),
            "$PSVersionTable.PSVersion.ToString()".to_string(),
        ];
        let cwd = self.place.root().to_path_buf();
        let outcome = process::run(&shell.to_string_lossy(), &argv, &cwd, Env::Whitelist, Duration::from_secs(20))
            .map_err(|e| ToolError::new("px1.pwsh.cannot_start", format!("pwsh: {}", e)))?;
        Ok(json!({
            "shell": shell.to_string_lossy(),
            "version": outcome.stdout.trim(),
            "ok": outcome.ok,
        }))
    }
}

impl Tool for Pwsh {
    fn manifest(&self) -> Manifest {
        Manifest::parse(MANIFEST).expect("the built in manifest is valid")
    }

    fn call(&mut self, command: &str, args: &Map<String, Value>) -> Result<Value, ToolError> {
        match command {
            "run" => self.run(args),
            "version" => self.version(),
            other => Err(ToolError::new("px1.tool.unknown_command", format!("pwsh has no command called {}", other))),
        }
    }
}

fn main() {
    let root = match std::env::args().nth(1) {
        Some(root) => root,
        None => {
            eprintln!("usage: px-pwsh WORKSPACE");
            std::process::exit(2);
        }
    };
    let place = match Place::new("pwsh", &root) {
        Ok(place) => place,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(2);
        }
    };
    let shell = find_shell();
    if let Some(path) = &shell {
        eprintln!("px-pwsh: using {}", path.display());
    } else {
        eprintln!("px-pwsh: no PowerShell on this machine; the run command will refuse");
    }
    let mut pwsh = Pwsh { place, shell };
    let _ = pwsh.manifest();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    if let Err(e) = serve(&mut pwsh, BufReader::new(stdin.lock()), &mut stdout) {
        eprintln!("px-pwsh: {}", e);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxtrace_core::tool::Access;

    fn workspace(tag: &str) -> (Place, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("proxtrace-pwsh-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("sub")).unwrap();
        (Place::new("pwsh", &base.to_string_lossy()).unwrap(), base)
    }

    fn args(pairs: &[(&str, Value)]) -> Map<String, Value> {
        let mut map = Map::new();
        for (key, value) in pairs {
            map.insert(key.to_string(), value.clone());
        }
        map
    }

    #[test]
    fn the_manifest_says_out_loud_that_this_can_leave_the_workspace() {
        let (place, _dir) = workspace("manifest");
        let pwsh = Pwsh { place, shell: None };
        let manifest = pwsh.manifest();
        assert_eq!(manifest.name, "pwsh");
        assert_eq!(manifest.access, Access::Write);
        assert!(manifest.summary.contains("arbitrary"), "{}", manifest.summary);
        assert!(manifest.summary.contains("ask"), "{}", manifest.summary);
        assert!(manifest.call_timeout_ms() >= 120_000);
    }

    /// On a machine with no PowerShell the tool says which one it wanted rather than failing in a way that looks like
    /// a bug in the agent's command.
    #[test]
    fn without_powershell_the_run_command_refuses_and_names_what_it_wanted() {
        let (place, _dir) = workspace("missing");
        let mut pwsh = Pwsh { place, shell: None };
        let error = pwsh.call("run", &args(&[("command", json!("Get-Location")), ("explain", json!("prints where the shell is"))])).unwrap_err();
        assert_eq!(error.code, MISSING);
        let said = error.to_json().to_string();
        assert!(said.contains("pwsh"), "{}", said);
        // And the version command answers rather than failing: "not installed" is an answer.
        let version = pwsh.call("version", &args(&[])).unwrap();
        assert!(version["shell"].is_null());
    }

    #[test]
    fn an_empty_command_is_refused_rather_than_starting_a_shell_for_nothing() {
        let (place, _dir) = workspace("empty");
        let mut pwsh = Pwsh { place, shell: Some(PathBuf::from("/bin/true")) };
        let error = pwsh.call("run", &args(&[("command", json!("   ")), ("explain", json!("nothing at all"))])).unwrap_err();
        assert_eq!(error.code, NOTHING_TO_RUN);
    }

    /// The argv is fixed: a profile is not read, a prompt is not shown, and the command is one argument rather than a
    /// line a shell gets to re-read.
    #[cfg(unix)]
    #[test]
    fn the_shell_is_started_with_a_fixed_argument_list_and_in_the_folder_it_was_given() {
        let (place, dir) = workspace("argv");
        let script = dir.join("fake-pwsh");
        std::fs::write(&script, "#!/bin/sh\nprintf '%s\\n' \"$@\"\nprintf 'cwd=%s\\n' \"$(pwd)\"\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut pwsh = Pwsh { place, shell: Some(script) };
        let said = pwsh.call(
            "run",
            &args(&[
                ("command", json!("Get-Location")),
                ("explain", json!("prints the folder the shell starts in")),
                ("cwd", json!("sub")),
            ]),
        )
        .unwrap();
        let out = said["stdout"].as_str().unwrap();
        assert!(out.starts_with("-NoProfile\n-NonInteractive\n-Command\nGet-Location\n"), "{}", out);
        assert!(out.contains(&format!("cwd={}", dir.join("sub").display())), "{}", out);
        assert!(said["note"].as_str().unwrap().contains("outside the workspace"), "{}", said);
    }

    /// 2.2.0. A shell call has to say what it does. The person approving a command is the one who pays for not
    /// understanding it, so the tool refuses an unexplained one rather than running it or asking about it.
    #[test]
    fn a_command_nobody_explained_is_refused_and_the_answer_names_the_argument_to_add() {
        let (place, _dir) = workspace("unexplained");
        let mut pwsh = Pwsh { place, shell: Some(PathBuf::from("/bin/true")) };
        let error = pwsh.call("run", &args(&[("command", json!("Get-Location"))])).unwrap_err();
        assert!(
            error.code == NO_EXPLANATION || error.code == proxtrace_core::tool::MISSING_ARG,
            "{}",
            error.code
        );
        let said = error.to_json().to_string();
        assert!(said.contains("explain"), "the refusal did not name the argument to add: {}", said);
        // The manifest marks it required, so an agent that reads the tool once knows before it calls.
        let manifest = pwsh.manifest();
        let run = manifest.commands.iter().find(|c| c.name == "run").expect("no run command");
        let explain = run.args.iter().find(|arg| arg.name == "explain").expect("no explain argument");
        assert!(explain.required, "explain is optional, so nothing makes an agent say what the command does");
        assert!(explain.summary.contains("what this command does"), "{}", explain.summary);
    }

    /// A cwd that leaves the workspace is refused before the shell is started, which is the one part of the folder
    /// line this tool can still keep.
    #[test]
    fn a_working_directory_outside_the_workspace_is_refused() {
        let (place, _dir) = workspace("cwd");
        let mut pwsh = Pwsh { place, shell: Some(PathBuf::from("/bin/true")) };
        let error = pwsh.call("run", &args(&[("command", json!("x")), ("explain", json!("x")), ("cwd", json!(".."))]))
            .unwrap_err();
        assert!(error.code.starts_with("px1.jail."), "{}", error.code);
    }
}
