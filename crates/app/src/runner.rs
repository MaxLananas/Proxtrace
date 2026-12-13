//! Running a tool: one process, one line at a time, and a limit on how long a question may go unanswered.
//!
//! A tool is a separate program with the rights of whoever installed it, so the app's leverage is not a sandbox.
//! It is three things, all of them real: the tool starts inside a job object so it dies with the app, every call
//! has a deadline so a hung tool costs one call rather than the whole session, and the manifest is checked before
//! the process is asked anything.
//!
//! A tool that stops is restarted by the next caller rather than silently reported as empty, because an empty
//! answer and a dead tool look identical to an agent and only one of them is true.

use proxtrace_core::errors::ToolError;
use proxtrace_core::tool::Manifest;
use proxtrace_platform::limits::JobLimits;
use proxtrace_platform::ChildGuard;
use serde_json::{Map, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How long a single call may take before the tool is treated as stuck, when nobody has said otherwise. This is the
/// same ten seconds a manifest that says nothing gets, kept here because the handshake at startup uses it too.
pub const DEFAULT_CALL_MS: u64 = proxtrace_core::tool::DEFAULT_TIMEOUT_MS;
/// How long the first handshake may take, which is slower because the process is starting.
pub const START_MS: u64 = 10_000;

pub struct ToolRunner {
    program: String,
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    stderr: Arc<Mutex<Vec<String>>>,
    guard: Option<ChildGuard>,
    manifest: Option<Manifest>,
    next_id: u64,
}

impl ToolRunner {
    /// Start a tool and ask it what it is. A tool that cannot say is not started again, because a manifest is the
    /// one thing the app will not guess at.
    pub fn start(program: &Path, root: &Path, limits: JobLimits) -> Result<ToolRunner, String> {
        let mut command = Command::new(program);
        command
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("could not start {}: {}", program.display(), e))?;

        let guard = match ChildGuard::attach(&child, &limits) {
            Ok(guard) => guard,
            Err(error) => {
                let _ = child.kill();
                return Err(format!("could not limit {}: {:?}", program.display(), error));
            }
        };

        let stdin = child.stdin.take().ok_or("the tool would not take input")?;
        let stdout = child.stdout.take().ok_or("the tool would not give output")?;
        let (sender, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });

        // The error stream is drained and the last few lines kept. A tool that dies with something to say should
        // not have its last words swallowed by a full pipe.
        let stderr = Arc::new(Mutex::new(Vec::new()));
        if let Some(pipe) = child.stderr.take() {
            let kept = Arc::clone(&stderr);
            std::thread::spawn(move || {
                for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                    let mut kept = kept.lock().unwrap();
                    if kept.len() == 20 {
                        kept.remove(0);
                    }
                    kept.push(line);
                }
            });
        }

        let mut runner = ToolRunner {
            program: program.display().to_string(),
            child,
            stdin,
            lines,
            stderr,
            guard: Some(guard),
            manifest: None,
            next_id: 1,
        };

        let described = runner.ask("describe", &Map::new(), START_MS).map_err(|e| match e {
            AskError::Refused(error) => format!("{} refused to describe itself: {}", runner.program, error.message),
            AskError::Failed(reason) => reason,
        })?;
        let text = described["manifest"].to_string();
        let manifest = Manifest::parse(&text)
            .map_err(|e| format!("{} does not describe itself properly: {}", runner.program, e.message))?;
        runner.manifest = Some(manifest);
        Ok(runner)
    }

    /// Only available once the tool has described itself, which every successful start guarantees.
    pub fn manifest(&self) -> &Manifest {
        self.manifest.as_ref().expect("a runner that started has a manifest")
    }

    /// One call, with a deadline. A refusal from the tool is passed through as the tool's own error, because an
    /// agent that asked for a missing argument should be told about the argument, not about a timeout.
    /// The deadline this tool's own manifest asks for, within the ceiling.
    pub fn deadline(&self) -> u64 {
        self.manifest.as_ref().map(|m| m.call_timeout_ms()).unwrap_or(DEFAULT_CALL_MS)
    }

    pub fn call(&mut self, command: &str, args: &Map<String, Value>, timeout_ms: u64) -> Result<Value, ToolError> {
        match self.ask(command, args, timeout_ms) {
            Ok(value) => Ok(value),
            Err(AskError::Refused(error)) => Err(error),
            Err(AskError::Failed(reason)) => Err(ToolError::new("px1.tool.stuck", reason)
                .hint("the tool was stopped, and starts again on the next call")),
        }
    }

    fn ask(&mut self, command: &str, args: &Map<String, Value>, timeout_ms: u64) -> Result<Value, AskError> {
        let id = format!("{}", self.next_id);
        self.next_id += 1;
        let request = serde_json::json!({ "id": id, "command": command, "args": args }).to_string();
        self.stdin
            .write_all(format!("{}\n", request).as_bytes())
            .and_then(|_| self.stdin.flush())
            .map_err(|e| AskError::Failed(format!("{} stopped taking input: {}", self.program, e)))?;

        let deadline = Duration::from_millis(timeout_ms);
        let started = std::time::Instant::now();
        loop {
            let left = deadline.saturating_sub(started.elapsed());
            if left.is_zero() {
                // Out of time: the job takes the process down, so a tool that is spinning cannot keep the machine
                // warm while nobody is waiting for it.
                self.stop();
                return Err(AskError::Failed(format!(
                    "{} did not answer {} within {} ms",
                    self.program, command, timeout_ms
                )));
            }
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let value: Value = match serde_json::from_str(&line) {
                        Ok(value) => value,
                        Err(_) => {
                            return Err(AskError::Failed(format!(
                                "{} wrote something that is not an answer: {}",
                                self.program,
                                shorten(&line)
                            )))
                        }
                    };
                    if value["id"] != Value::String(id.clone()) {
                        return Err(AskError::Failed(format!("{} answered a question that was not asked", self.program)));
                    }
                    if value["ok"] == Value::Bool(true) {
                        return Ok(value["result"].clone());
                    }
                    let error = &value["error"];
                    let mut refusal = ToolError::new(
                        known_code(error["code"].as_str()),
                        error["message"].as_str().unwrap_or("the tool refused without saying why"),
                    );
                    if let Some(hint) = error["hint"].as_str() {
                        if !hint.is_empty() {
                            refusal = refusal.hint(hint);
                        }
                    }
                    return Err(AskError::Refused(refusal));
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    let last = self.stderr.lock().unwrap().last().cloned().unwrap_or_default();
                    return Err(AskError::Failed(format!(
                        "{} stopped while answering {}{}",
                        self.program,
                        command,
                        if last.is_empty() { String::new() } else { format!(": {}", shorten(&last)) }
                    )));
                }
            }
        }
    }

    /// Kill the process through its job, then reap it. Safe to call twice.
    pub fn stop(&mut self) {
        if let Some(guard) = self.guard.take() {
            guard.kill();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

}

impl Drop for ToolRunner {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A refusal keeps its own code where the app knows it, so an agent is told what went wrong rather than that
/// something did. A code from a tool the app has never heard of is refused all the same, under a generic one,
/// because an agent must never be handed a code the app itself would not produce.
fn known_code(code: Option<&str>) -> &'static str {
    match code {
        Some(proxtrace_core::tool::MISSING_ARG) => proxtrace_core::tool::MISSING_ARG,
        Some(proxtrace_core::tool::BAD_ARG) => proxtrace_core::tool::BAD_ARG,
        Some(proxtrace_core::tool::UNKNOWN_ARG) => proxtrace_core::tool::UNKNOWN_ARG,
        Some("px1.tool.unknown_command") => "px1.tool.unknown_command",
        Some("px1.tool.unknown_path") => "px1.tool.unknown_path",
        Some("px1.jail.rooted") => "px1.jail.rooted",
        Some("px1.jail.parent_escape") => "px1.jail.parent_escape",
        // 2.1.0. The tools this build ships have codes of their own, and they are listed here rather than folded into
        // `px1.tool.refused` because a code an agent cannot tell apart from another code is a code it cannot act on:
        // "no project here" and "that file changed since you read it" ask for completely different next moves.
        Some("px1.jail.unknown_path") => "px1.jail.unknown_path",
        Some("px1.edit.stale") => "px1.edit.stale",
        Some("px1.edit.no_match") => "px1.edit.no_match",
        Some("px1.edit.ambiguous") => "px1.edit.ambiguous",
        Some("px1.edit.not_text") => "px1.edit.not_text",
        Some("px1.edit.exists") => "px1.edit.exists",
        Some("px1.edit.not_empty") => "px1.edit.not_empty",
        Some("px1.edit.not_a_file") => "px1.edit.not_a_file",
        Some("px1.edit.write_failed") => "px1.edit.write_failed",
        Some("px1.run.no_project") => "px1.run.no_project",
        Some("px1.run.not_supported") => "px1.run.not_supported",
        Some("px1.run.not_a_folder") => "px1.run.not_a_folder",
        Some("px1.run.cannot_start") => "px1.run.cannot_start",
        Some("px1.pwsh.missing") => "px1.pwsh.missing",
        Some("px1.pwsh.nothing") => "px1.pwsh.nothing",
        Some("px1.pwsh.not_a_folder") => "px1.pwsh.not_a_folder",
        Some("px1.pwsh.cannot_start") => "px1.pwsh.cannot_start",
        Some("px1.shot.no_capture") => "px1.shot.no_capture",
        Some("px1.shot.empty") => "px1.shot.empty",
        Some("px1.shot.cannot_start") => "px1.shot.cannot_start",
        Some("px1.shot.write_failed") => "px1.shot.write_failed",
        Some("px1.pull.not_a_file") => "px1.pull.not_a_file",
        Some("px1.pull.read_failed") => "px1.pull.read_failed",
        Some("px1.push.exists") => "px1.push.exists",
        Some("px1.push.stale") => "px1.push.stale",
        Some("px1.push.bad_base64") => "px1.push.bad_base64",
        Some("px1.push.write_failed") => "px1.push.write_failed",
        _ => "px1.tool.refused",
    }
}

fn shorten(line: &str) -> String {
    let cleaned = line.trim();
    if cleaned.chars().count() > 160 {
        format!("{}...", cleaned.chars().take(160).collect::<String>())
    } else {
        cleaned.to_string()
    }
}


enum AskError {
    /// The tool answered, and said no. Its reason travels with it.
    Refused(ToolError),
    /// The tool did not answer, or answered with something unusable.
    Failed(String),
}
