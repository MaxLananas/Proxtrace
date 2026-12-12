//! Boundary seven: every failure corrects the agent.
//!
//! The shape is fixed: a code, a plain message, a hint, the usage line, and a call the agent can run right now.
//! The assumption behind it is that the caller will hallucinate, so a failure should cost one turn, not a
//! spiral. Kept under about five lines, because a wall of usage text is its own problem.

use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub tool: String,
    pub args: Vec<String>,
}

impl Call {
    pub fn new(tool: &str, args: &[&str]) -> Self {
        Call { tool: tool.to_string(), args: args.iter().map(|s| s.to_string()).collect() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolError {
    pub code: &'static str,
    pub message: String,
    pub hint: Option<String>,
    pub usage: Option<String>,
    pub suggestion: Option<Call>,
    pub examples: Vec<String>,
}

impl ToolError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        ToolError {
            code,
            message: message.into(),
            hint: None,
            usage: None,
            suggestion: None,
            examples: Vec::new(),
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    pub fn usage(mut self, usage: impl Into<String>) -> Self {
        self.usage = Some(usage.into());
        self
    }
    pub fn suggest(mut self, call: Call) -> Self {
        self.suggestion = Some(call);
        self
    }
    pub fn example(mut self, example: impl Into<String>) -> Self {
        self.examples.push(example.into());
        self
    }

    /// The wire shape from the record. `suggestion` is the field that turns a failed turn into a working one.
    pub fn to_json(&self) -> Value {
        json!({
            "code": self.code,
            "message": self.message,
            "hint": self.hint,
            "usage": self.usage,
            "suggestion": self.suggestion.as_ref().map(|c| json!({ "tool": c.tool, "args": c.args })),
            "examples": self.examples,
        })
    }

    /// The gap between what an agent typed and what the tool takes. Corrected, not scolded.
    pub fn unknown_flag(tool: &str, flag: &str, usage: &str, correction: Call) -> Self {
        ToolError::new("px1.tool.unknown_flag", format!("{}: unrecognised option '{}'", tool, flag))
            .hint(format!("{} does not take that option in this workspace", tool))
            .usage(usage)
            .suggest(correction)
    }

    /// The most common agent error by a wide margin, so it gets the most useful answer.
    pub fn unknown_path(tool: &str, asked: &str, nearest: Option<&str>) -> Self {
        let mut e = ToolError::new("px1.tool.unknown_path", format!("{}: {}: no such file", tool, asked));
        e = match nearest {
            Some(near) => e
                .hint(format!("the nearest existing path is {}", near))
                .suggest(Call { tool: tool.to_string(), args: vec![near.to_string()] }),
            None => e.hint("the path does not exist; list the directory to see what does"),
        };
        e
    }

    /// Three identical failures change what the app says, because repeating the same advice is useless.
    pub fn stuck(tool: &str, attempts: u32, hint: impl Into<String>) -> Self {
        ToolError::new("px1.tool.stuck", format!("{} has failed the same way {} times", tool, attempts))
            .hint(hint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_shape_matches_the_record() {
        let e = ToolError::unknown_flag("grep", "--recursive", "grep [-rnilw] PATTERN [PATH]", Call::new("grep", &["-rn", "TODO", "src"]));
        let j = e.to_json();
        for key in ["code", "message", "hint", "usage", "suggestion", "examples"] {
            assert!(j.get(key).is_some(), "missing {}", key);
        }
        assert_eq!(j["suggestion"]["tool"], "grep");
    }

    #[test]
    fn a_correction_is_runnable() {
        let e = ToolError::unknown_path("cat", "srv/main.rs", Some("src/main.rs"));
        let j = e.to_json();
        assert_eq!(j["suggestion"]["args"][0], "src/main.rs");
    }
}
