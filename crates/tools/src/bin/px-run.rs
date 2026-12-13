//! Run a project's own test, build, format and lint steps — and never anything else.
//!
//! The model does not pass a command line to this tool. It asks for `test`, `build`, `format` or `lint`, and this file
//! decides which program that is by looking at what kind of project is in the folder. `cargo test` comes out of this
//! source, not out of a language model, which is the whole difference between a runner and a shell:
//!
//! * `shell` + command string = the agent composes authority it was never granted;
//! * `run test` = the agent asks for one of four named acts, and this file knows exactly what each one runs.
//!
//! The catching-up is real, though, and it belongs in the manifest rather than in a footnote: a test suite runs the
//! project's code, and a project's code can do anything the person who started it can do. That is why the app asks a
//! person before a tool call and why `run` shows `cargo test` in the question rather than the word "test".
//!
//! ```text
//! px-run /path/to/folder
//! {"id":"1","command":"steps"}                      # what would run here, without running it
//! {"id":"2","command":"test","args":{"path":"."}}
//! ```

use proxtrace_core::errors::ToolError;
use proxtrace_core::tool::Manifest;
use proxtrace_tools::place::{number, optional_text, Place};
use proxtrace_tools::process::{self, Env};
use proxtrace_tools::protocol::{serve, Tool};
use serde_json::{json, Map, Value};
use std::io::BufReader;
use std::path::Path;
use std::time::Duration;

const MANIFEST: &str = r#"{
  "schema": 1,
  "name": "run",
  "version": "0.1.0",
  "summary": "Run a project's tests, build, formatter or linter, chosen by looking at the project",
  "access": "write",
  "timeout_ms": 240000,
  "commands": [
    {
      "name": "steps",
      "summary": "Say what test, build, format and lint would run here, without running anything",
      "args": [{ "name": "path", "kind": "path", "summary": "the project folder", "default": "." }]
    },
    {
      "name": "test",
      "summary": "Run the tests",
      "args": [
        { "name": "path", "kind": "path", "summary": "the project folder", "default": "." },
        { "name": "timeout", "kind": "number", "summary": "seconds to allow, up to 240", "default": 240 }
      ]
    },
    {
      "name": "build",
      "summary": "Build the project",
      "args": [
        { "name": "path", "kind": "path", "summary": "the project folder", "default": "." },
        { "name": "timeout", "kind": "number", "summary": "seconds to allow, up to 240", "default": 240 }
      ]
    },
    {
      "name": "format",
      "summary": "Run the formatter the project already uses",
      "args": [
        { "name": "path", "kind": "path", "summary": "the project folder", "default": "." },
        { "name": "timeout", "kind": "number", "summary": "seconds to allow, up to 240", "default": 240 }
      ]
    },
    {
      "name": "lint",
      "summary": "Run the linter the project already uses",
      "args": [
        { "name": "path", "kind": "path", "summary": "the project folder", "default": "." },
        { "name": "timeout", "kind": "number", "summary": "seconds to allow, up to 240", "default": 240 }
      ]
    }
  ]
}"#;

pub const NO_PROJECT: &str = "px1.run.no_project";
pub const NOT_SUPPORTED: &str = "px1.run.not_supported";

/// What kind of project this is, decided by the files somebody's project actually has at its top level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Cargo,
    Npm,
    Python,
    Go,
}

impl Kind {
    fn name(&self) -> &'static str {
        match self {
            Kind::Cargo => "cargo",
            Kind::Npm => "npm",
            Kind::Python => "python",
            Kind::Go => "go",
        }
    }
}

/// The program and arguments for one step, or `None` when this kind of project has no such step.
///
/// The list is the surface of the tool. Four kinds, four steps, and every entry written here rather than assembled
/// from anything an agent said.
fn plan(kind: Kind, step: &str) -> Option<Vec<String>> {
    let words: &[&str] = match (kind, step) {
        (Kind::Cargo, "test") => &["cargo", "test"],
        (Kind::Cargo, "build") => &["cargo", "build"],
        (Kind::Cargo, "format") => &["cargo", "fmt"],
        (Kind::Cargo, "lint") => &["cargo", "clippy", "--all-targets", "--", "-D", "warnings"],
        (Kind::Npm, "test") => &["npm", "test", "--silent"],
        (Kind::Npm, "build") => &["npm", "run", "build", "--silent"],
        (Kind::Npm, "format") => &["npm", "run", "format", "--silent"],
        (Kind::Npm, "lint") => &["npm", "run", "lint", "--silent"],
        (Kind::Python, "test") => &["python", "-m", "pytest", "-q"],
        // Python has no build, format or lint step that is the same on two machines, and guessing would run somebody
        // else's tool against a project that never asked for it.
        (Kind::Python, _) => return None,
        (Kind::Go, "test") => &["go", "test", "./..."],
        (Kind::Go, "build") => &["go", "build", "./..."],
        (Kind::Go, "format") => &["gofmt", "-l", "."],
        (Kind::Go, "lint") => &["go", "vet", "./..."],
        _ => return None,
    };
    let mut argv: Vec<String> = words.iter().map(|word| word.to_string()).collect();
    // On windows `npm` is a batch file, and a batch file has to be named as one.
    if cfg!(windows) && argv[0] == "npm" {
        argv[0] = "npm.cmd".to_string();
    }
    Some(argv)
}

struct Run {
    place: Place,
}

impl Run {
    /// The kind of project, from the files at the top of the folder. Order matters as much as the list: a repository
    /// with a `package.json` and a `Cargo.toml` is a rust workspace that also has a front end, and `cargo test` is the
    /// step that answers the question somebody actually asked.
    fn kind_of(&self, dir: &Path) -> Option<Kind> {
        let has = |name: &str| dir.join(name).exists();
        if has("Cargo.toml") {
            Some(Kind::Cargo)
        } else if has("package.json") {
            Some(Kind::Npm)
        } else if has("pyproject.toml") || has("setup.py") || has("pytest.ini") {
            Some(Kind::Python)
        } else if has("go.mod") {
            Some(Kind::Go)
        } else {
            None
        }
    }

    fn folder(&self, args: &Map<String, Value>) -> Result<std::path::PathBuf, ToolError> {
        let asked = optional_text(args, "path").unwrap_or_else(|| ".".to_string());
        let dir = self.place.existing(&asked)?;
        if !dir.is_dir() {
            return Err(ToolError::new("px1.run.not_a_folder", format!("run: {}: that is a file", asked))
                .hint("give the folder the project is in"));
        }
        Ok(dir)
    }

    fn steps(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let dir = self.folder(args)?;
        let Some(kind) = self.kind_of(&dir) else {
            return Err(ToolError::new(
                NO_PROJECT,
                format!("run: {}: there is no project here", dir.display()),
            )
            .hint("this looks for Cargo.toml, package.json, pyproject.toml, setup.py, pytest.ini or go.mod"));
        };
        let mut steps = Map::new();
        for step in ["test", "build", "format", "lint"] {
            match plan(kind, step) {
                Some(argv) => {
                    steps.insert(step.to_string(), json!(argv.join(" ")));
                }
                None => {
                    steps.insert(step.to_string(), Value::Null);
                }
            }
        }
        Ok(json!({ "project": kind.name(), "path": dir.to_string_lossy(), "steps": steps }))
    }

    fn step(&self, step: &str, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let dir = self.folder(args)?;
        let Some(kind) = self.kind_of(&dir) else {
            return Err(ToolError::new(
                NO_PROJECT,
                format!("run: {}: there is no project here", dir.display()),
            )
            .hint("this looks for Cargo.toml, package.json, pyproject.toml, setup.py, pytest.ini or go.mod"));
        };
        let Some(mut argv) = plan(kind, step) else {
            return Err(ToolError::new(
                NOT_SUPPORTED,
                format!("run: a {} project has no {} step this tool knows how to run", kind.name(), step),
            )
            .hint("the project may have a script for it; ask the person at the window"));
        };
        let program = argv.remove(0);
        // The manifest's ceiling is 240 seconds; a call may ask for less and not for more.
        let seconds = number(args, "timeout").unwrap_or(240).clamp(1, 240);
        let outcome = process::run(&program, &argv, &dir, Env::Inherit, Duration::from_secs(seconds))
            .map_err(|e| ToolError::new("px1.run.cannot_start", format!("run: {}", e))
                .hint("if the project needs a tool that is not installed, that is a thing to say rather than to retry"))?;
        Ok(json!({
            "project": kind.name(),
            "ran": outcome.ran.join(" "),
            "ok": outcome.ok,
            "code": outcome.code,
            "timed_out": outcome.timed_out,
            "seconds": (outcome.ms as f64 / 1000.0 * 10.0).round() / 10.0,
            "stdout": outcome.stdout,
            "stderr": outcome.stderr,
            "truncated": outcome.truncated,
        }))
    }
}

impl Tool for Run {
    fn manifest(&self) -> Manifest {
        Manifest::parse(MANIFEST).expect("the built in manifest is valid")
    }

    fn call(&mut self, command: &str, args: &Map<String, Value>) -> Result<Value, ToolError> {
        match command {
            "steps" => self.steps(args),
            step @ ("test" | "build" | "format" | "lint") => self.step(step, args),
            other => Err(ToolError::new("px1.tool.unknown_command", format!("run has no command called {}", other))),
        }
    }
}

fn main() {
    let root = match std::env::args().nth(1) {
        Some(root) => root,
        None => {
            eprintln!("usage: px-run WORKSPACE");
            std::process::exit(2);
        }
    };
    let place = match Place::new("run", &root) {
        Ok(place) => place,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(2);
        }
    };
    let mut run = Run { place };
    let _ = run.manifest();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    if let Err(e) = serve(&mut run, BufReader::new(stdin.lock()), &mut stdout) {
        eprintln!("px-run: {}", e);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxtrace_core::tool::Access;

    fn workspace(tag: &str, marker: Option<&str>) -> (Run, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("proxtrace-run-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        if let Some(name) = marker {
            std::fs::write(base.join(name), "x").unwrap();
        }
        let place = Place::new("run", &base.to_string_lossy()).unwrap();
        (Run { place }, base)
    }

    fn args(pairs: &[(&str, Value)]) -> Map<String, Value> {
        let mut map = Map::new();
        for (key, value) in pairs {
            map.insert(key.to_string(), value.clone());
        }
        map
    }

    #[test]
    fn the_manifest_lists_five_commands_and_access_that_matches_what_it_does() {
        let (run, _dir) = workspace("manifest", Some("Cargo.toml"));
        let manifest = run.manifest();
        assert_eq!(manifest.name, "run");
        // Running the tests runs the project's code, which writes files. Read-only access would be a lie.
        assert_eq!(manifest.access, Access::Write);
        assert_eq!(manifest.commands.len(), 5);
        assert!(manifest.call_timeout_ms() >= 120_000, "a test suite does not finish in the default ten seconds");
    }

    #[test]
    fn each_kind_of_project_gets_its_own_commands_and_every_step_comes_out_of_this_source() {
        assert_eq!(plan(Kind::Cargo, "test"), Some(vec!["cargo".to_string(), "test".to_string()]));
        assert_eq!(plan(Kind::Cargo, "lint").unwrap()[1], "clippy");
        assert_eq!(plan(Kind::Go, "test").unwrap(), vec!["go", "test", "./..."]);
        assert_eq!(plan(Kind::Python, "test").unwrap(), vec!["python", "-m", "pytest", "-q"]);
        assert!(plan(Kind::Python, "format").is_none(), "python has no formatter this tool should assume");
        assert!(plan(Kind::Npm, "build").is_some());
    }

    #[test]
    fn steps_says_what_would_run_without_running_anything() {
        let (mut run, _dir) = workspace("steps", Some("go.mod"));
        let said = run.call("steps", &args(&[])).unwrap();
        assert_eq!(said["project"], "go");
        assert_eq!(said["steps"]["test"], "go test ./...");
        assert_eq!(said["steps"]["format"], "gofmt -l .");
    }

    #[test]
    fn a_folder_with_no_project_in_it_says_which_files_it_looked_for() {
        let (mut run, _dir) = workspace("empty", None);
        let error = run.call("test", &args(&[])).unwrap_err();
        assert_eq!(error.code, NO_PROJECT);
        assert!(error.to_json().to_string().contains("Cargo.toml"), "{}", error.to_json());
    }

    #[test]
    fn a_step_the_project_does_not_have_is_refused_rather_than_guessed() {
        let (mut run, _dir) = workspace("python", Some("pyproject.toml"));
        let error = run.call("format", &args(&[])).unwrap_err();
        assert_eq!(error.code, NOT_SUPPORTED);
    }

    /// A rust project whose build is a one line script, run for real: the answer carries the exit code, the end of the
    /// output and what was run, which is what an agent needs to decide what to do next.
    #[cfg(unix)]
    #[test]
    fn a_real_run_comes_back_with_its_code_output_and_command() {
        let base = std::env::temp_dir().join(format!("proxtrace-run-real-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("bin")).unwrap();
        std::fs::write(base.join("go.mod"), "module x\n").unwrap();
        // A stand-in for the go toolchain: it is the tool's job to run the program it named, and this proves it did.
        let fake = base.join("bin/faketool");
        std::fs::write(&fake, "#!/bin/sh\necho running made-up tests\nexit 0\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let place = Place::new("run", &base.to_string_lossy()).unwrap();
        let mut run = Run { place };
        // Same code path, with the program swapped for the stand-in by putting it on PATH under the name the plan uses.
        let path = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{}", base.join("bin").display(), path));
        std::fs::rename(&fake, base.join("bin/go")).unwrap();
        let said = run.call("test", &args(&[])).unwrap();
        std::env::set_var("PATH", path);
        assert_eq!(said["ran"], "go test ./...");
        assert_eq!(said["ok"], true, "{:?}", said);
        assert!(said["stdout"].as_str().unwrap().contains("made-up tests"), "{:?}", said);
    }
}
