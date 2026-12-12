//! How the app and a tool talk.
//!
//! One request per line, one response per line, over the tool's own streams. A line protocol rather than anything
//! framed, because both ends are Rust and both ends are allowed to be boring. A tool that prints something else on
//! stdout breaks the contract, so the reader treats an unreadable line as a failed call rather than as noise.
//!
//! The tool is a separate process on purpose. It has its own memory, its own crashes, and its own exit, and killing
//! it costs nothing the app cannot restart. What it does not have is a sandbox: a tool runs with the rights of the
//! person who installed it, which is what the install prompt is for.

use proxtrace_core::errors::ToolError;
use proxtrace_core::tool::{Manifest, MANIFEST_SCHEMA};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};

/// The command every tool answers, which is how the app learns what the tool is before using it.
pub const DESCRIBE: &str = "describe";
pub const PROTOCOL: &str = "pxtool1";
pub const BAD_REQUEST: &str = "px1.tool.bad_request";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    pub command: String,
    #[serde(default)]
    pub args: Map<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Response {
    pub id: String,
    pub ok: bool,
    #[serde(default)]
    pub result: Value,
    #[serde(default)]
    pub error: Value,
}

impl Response {
    pub fn ok(id: &str, result: Value) -> Self {
        Response { id: id.to_string(), ok: true, result, error: Value::Null }
    }

    pub fn err(id: &str, error: ToolError) -> Self {
        Response { id: id.to_string(), ok: false, result: Value::Null, error: error.to_json() }
    }
}

/// What a tool implements. Two methods, because a tool that needs more than two is three tools.
pub trait Tool {
    fn manifest(&self) -> Manifest;
    fn call(&mut self, command: &str, args: &Map<String, Value>) -> Result<Value, ToolError>;
}

/// Answer one line. Kept separate from the loop so a test can drive it without pipes.
pub fn answer(tool: &mut dyn Tool, line: &str) -> Response {
    let request: Request = match serde_json::from_str(line) {
        Ok(request) => request,
        Err(_) => {
            return Response::err(
                "-",
                ToolError::new(BAD_REQUEST, "that line is not a request this tool can read")
                    .hint("send one json object per line"),
            )
        }
    };

    let manifest = tool.manifest();
    if request.command == DESCRIBE {
        return Response::ok(
            &request.id,
            json!({ "protocol": PROTOCOL, "schema": MANIFEST_SCHEMA, "manifest": manifest }),
        );
    }

    let Some(command) = manifest.command(&request.command) else {
        return Response::err(
            &request.id,
            ToolError::new(
                "px1.tool.unknown_command",
                format!("{} has no command called '{}'", manifest.name, request.command),
            )
            .hint(format!("it has: {}", manifest.commands.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "))),
        );
    };

    // Arguments are checked against the manifest before the tool's own code runs, so a malformed call costs a
    // string comparison rather than a process doing half a job.
    if let Err(error) = manifest.check_args(command, &request.args) {
        return Response::err(&request.id, error);
    }

    match tool.call(&request.command, &request.args) {
        Ok(result) => Response::ok(&request.id, result),
        Err(error) => Response::err(&request.id, error),
    }
}

/// Read requests until the stream ends, answering each. Returns when the app closes the pipe, which is how a tool
/// is asked to stop.
pub fn serve(tool: &mut dyn Tool, input: impl BufRead, output: &mut impl Write) -> std::io::Result<()> {
    for line in input.lines() {
        let line = match line {
            Ok(line) => line,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        let response = answer(tool, &line);
        let encoded = serde_json::to_string(&response).unwrap_or_else(|_| r#"{"id":"-","ok":false}"#.to_string());
        writeln!(output, "{}", encoded)?;
        output.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo {
        manifest: Manifest,
        calls: u32,
    }

    impl Tool for Echo {
        fn manifest(&self) -> Manifest {
            self.manifest.clone()
        }
        fn call(&mut self, command: &str, args: &Map<String, Value>) -> Result<Value, ToolError> {
            self.calls += 1;
            Ok(json!({ "command": command, "args": args, "n": self.calls }))
        }
    }

    fn echo() -> Echo {
        let text = json!({
            "schema": 1,
            "name": "echo",
            "version": "0.1.0",
            "summary": "Says back what it was given",
            "access": "read",
            "commands": [{
                "name": "say",
                "summary": "Repeat the text",
                "args": [{ "name": "text", "kind": "text", "summary": "what to say", "required": true }]
            }]
        })
        .to_string();
        Echo { manifest: Manifest::parse(&text).unwrap(), calls: 0 }
    }

    fn line(request: Value) -> String {
        request.to_string()
    }

    #[test]
    fn describe_answers_with_the_manifest_and_never_calls_the_tool() {
        let mut tool = echo();
        let response = answer(&mut tool, &line(json!({ "id": "1", "command": "describe" })));
        assert!(response.ok);
        assert_eq!(response.result["manifest"]["name"], "echo");
        assert_eq!(response.result["protocol"], PROTOCOL);
        assert_eq!(tool.calls, 0, "describe ran the tool");
    }

    #[test]
    fn a_good_call_reaches_the_tool() {
        let mut tool = echo();
        let response = answer(
            &mut tool,
            &line(json!({ "id": "2", "command": "say", "args": { "text": "hello" } })),
        );
        assert!(response.ok, "{:?}", response.error);
        assert_eq!(response.result["n"], 1);
        assert_eq!(tool.calls, 1);
    }

    #[test]
    fn a_call_missing_its_argument_never_reaches_the_tool() {
        let mut tool = echo();
        let response = answer(&mut tool, &line(json!({ "id": "3", "command": "say", "args": {} })));
        assert!(!response.ok);
        assert_eq!(response.error["code"], "px1.tool.missing_arg");
        assert_eq!(tool.calls, 0, "a refused call still ran the tool");
    }

    #[test]
    fn a_command_that_does_not_exist_is_refused_with_the_list() {
        let mut tool = echo();
        let response = answer(&mut tool, &line(json!({ "id": "4", "command": "shout" })));
        assert!(!response.ok);
        assert_eq!(response.error["code"], "px1.tool.unknown_command");
        assert!(response.error["hint"].as_str().unwrap().contains("say"));
    }

    #[test]
    fn rubbish_on_stdin_is_answered_rather_than_fatal() {
        let mut tool = echo();
        let response = answer(&mut tool, "this is not json");
        assert!(!response.ok);
        assert_eq!(response.error["code"], BAD_REQUEST);
    }

    #[test]
    fn the_loop_answers_every_line_and_stops_at_the_end_of_the_pipe() {
        let mut tool = echo();
        let input = b"{\"id\":\"1\",\"command\":\"describe\"}\n\n{\"id\":\"2\",\"command\":\"say\",\"args\":{\"text\":\"hi\"}}\n".to_vec();
        let mut output = Vec::new();
        serve(&mut tool, std::io::Cursor::new(input), &mut output).unwrap();
        let text = String::from_utf8(output).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "blank lines should not be answered: {}", text);
        assert!(lines[0].contains("\"ok\":true"));
        assert!(lines[1].contains("\"n\":1"));
    }
}
