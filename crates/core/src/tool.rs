//! What a tool says about itself, and what the app checks before believing it.
//!
//! A manifest is a claim. It is written by whoever built the tool, so it is treated as untrusted input even when it
//! came from our own repository: unknown keys are refused rather than ignored, because a dropped restriction looks
//! exactly like a kept one, and a tool that declares a path argument is declaring the one place the app can still
//! check it.
//!
//! The manifest is not a description of behaviour. It says which commands exist and what they take, so the app can
//! refuse a call before starting a process and so a person can see the surface of a tool without running it. What
//! the command actually does is the tool's business, in its own code, which is why installing a tool is a decision
//! a human makes once rather than a setting they tune.

use crate::errors::ToolError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const MANIFEST_SCHEMA: u32 = 1;
/// How long a call may take when the manifest does not say. Most tools answer at once, and a tool that needs longer
/// has to say so, because the app is holding a session open while it waits.
pub const DEFAULT_TIMEOUT_MS: u64 = 10_000;
/// The longest any manifest can ask for.
///
/// Five minutes, and the number moved in 2.1.0 because it had to: a minute was chosen when the only tool was a search,
/// and the first tool that runs a test suite (`run test`) made the ceiling the limit rather than the suite. A tool that
/// wants an hour is still describing a process that outlives the call, and that is still not what a tool is here.
pub const MAX_TIMEOUT_MS: u64 = 300_000;
pub const BAD_MANIFEST: &str = "px1.tool.bad_manifest";
pub const UNKNOWN_ARG: &str = "px1.tool.unknown_flag";
pub const MISSING_ARG: &str = "px1.tool.missing_arg";
pub const BAD_ARG: &str = "px1.tool.bad_arg";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    /// Cannot change anything. Safe to offer inside a read only session.
    Read,
    /// Can change files, so the policy has to allow writing before it may run.
    Write,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArgKind {
    Text,
    Number,
    /// A path, which the app admits through the folder line before the tool ever sees it.
    Path,
    /// On or off. `false` is the same as absent.
    Flag,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arg {
    pub name: String,
    pub kind: ArgKind,
    pub summary: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub name: String,
    pub summary: String,
    #[serde(default)]
    pub args: Vec<Arg>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub name: String,
    pub version: String,
    pub summary: String,
    pub access: Access,
    pub commands: Vec<Command>,
    /// How long one call to this tool may take, if it needs longer than the ten seconds a call gets by default.
    /// Above the ceiling it is brought down to the ceiling rather than refused: a manifest that asks for too much is
    /// usually a guess about a slow machine, and a tool that would otherwise work should not be taken off the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

impl Manifest {
    /// Read and check. Every refusal names the field, because a manifest is written by a person who will have to
    /// fix it.
    pub fn parse(text: &str) -> Result<Manifest, ToolError> {
        let manifest: Manifest = serde_json::from_str(text)
            .map_err(|e| ToolError::new(BAD_MANIFEST, format!("this is not a usable manifest: {}", e))
                .hint("a manifest is one json object with schema, name, version, summary, access and commands"))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// What a call to this tool is given, whatever the manifest asked for. One place, so the answer cannot differ
    /// between the session and the command line.
    pub fn call_timeout_ms(&self) -> u64 {
        match self.timeout_ms {
            None => DEFAULT_TIMEOUT_MS,
            Some(asked) => asked.clamp(1, MAX_TIMEOUT_MS),
        }
    }

    pub fn validate(&self) -> Result<(), ToolError> {
        if self.schema != MANIFEST_SCHEMA {
            return Err(ToolError::new(
                BAD_MANIFEST,
                format!("this manifest is version {}, and this app reads version {}", self.schema, MANIFEST_SCHEMA),
            )
            .hint("the tool needs to be rebuilt against this version of proxtrace"));
        }
        check_name("name", &self.name)?;
        if self.version.trim().is_empty() {
            return Err(bad("version", "the version is empty"));
        }
        check_summary("summary", &self.summary)?;
        if self.timeout_ms == Some(0) {
            return Err(bad("timeout_ms", "a call cannot be given no time at all. leave it out for the default"));
        }
        if self.commands.is_empty() {
            return Err(bad("commands", "a tool with no commands can do nothing"));
        }
        let mut seen: Vec<&str> = Vec::new();
        for command in &self.commands {
            check_name("commands.name", &command.name)?;
            check_summary(&format!("commands.{}.summary", command.name), &command.summary)?;
            if seen.contains(&command.name.as_str()) {
                return Err(bad(
                    &format!("commands.{}", command.name),
                    "two commands share this name, so a call could mean either",
                ));
            }
            seen.push(&command.name);

            let mut args: Vec<&str> = Vec::new();
            for arg in &command.args {
                check_name(&format!("commands.{}.args.name", command.name), &arg.name)?;
                check_summary(&format!("commands.{}.args.{}.summary", command.name, arg.name), &arg.summary)?;
                if args.contains(&arg.name.as_str()) {
                    return Err(bad(&format!("commands.{}.args.{}", command.name, arg.name), "this argument is listed twice"));
                }
                args.push(&arg.name);
                if arg.required && arg.default.is_some() {
                    return Err(bad(
                        &format!("commands.{}.args.{}", command.name, arg.name),
                        "this argument is both required and defaulted, which cannot both be true",
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn command(&self, name: &str) -> Option<&Command> {
        self.commands.iter().find(|c| c.name == name)
    }

    /// `find grep TEXT [PATH]`, which is what an agent is shown when it gets an argument wrong.
    pub fn usage(&self, command: &Command) -> String {
        let mut out = format!("{} {}", self.name, command.name);
        for arg in &command.args {
            if arg.required {
                out.push_str(&format!(" {}", arg.name.to_uppercase()));
            } else {
                out.push_str(&format!(" [{}]", arg.name.to_uppercase()));
            }
        }
        out
    }

    /// The arguments checked without running anything. Unknown, missing and wrongly typed arguments are all
    /// refused here, which is what makes a refused call cost nothing.
    pub fn check_args(&self, command: &Command, args: &Map<String, Value>) -> Result<(), ToolError> {
        let usage = self.usage(command);
        for key in args.keys() {
            if !command.args.iter().any(|a| &a.name == key) {
                let nearest = command
                    .args
                    .iter()
                    .map(|a| a.name.as_str())
                    .min_by_key(|name| distance(name, key));
                return Err(ToolError::new(UNKNOWN_ARG, format!("{}: no option called '{}'", self.name, key))
                    .hint(match nearest {
                        Some(name) => format!("did you mean '{}'?", name),
                        None => "this command takes no options".to_string(),
                    })
                    .usage(usage));
            }
        }
        for arg in &command.args {
            match args.get(&arg.name) {
                None => {
                    if arg.required {
                        return Err(ToolError::new(MISSING_ARG, format!("{}: '{}' is required", self.name, arg.name))
                            .hint(format!("{}", arg.summary))
                            .usage(usage));
                    }
                }
                Some(value) => {
                    let fits = match arg.kind {
                        ArgKind::Text | ArgKind::Path => value.is_string(),
                        ArgKind::Number => value.is_number(),
                        ArgKind::Flag => value.is_boolean(),
                    };
                    if !fits {
                        let wanted = match arg.kind {
                            ArgKind::Text | ArgKind::Path => "text",
                            ArgKind::Number => "a number",
                            ArgKind::Flag => "true or false",
                        };
                        return Err(ToolError::new(BAD_ARG, format!("{}: '{}' should be {}", self.name, arg.name, wanted))
                            .hint(arg.summary.clone())
                            .usage(usage));
                    }
                }
            }
        }
        Ok(())
    }

    /// Every path argument, resolved against the workspace root by the caller, so the folder line can decide
    /// before a process starts.
    pub fn path_args<'a>(&self, command: &'a Command, args: &'a Map<String, Value>) -> Vec<(&'a str, &'a str)> {
        command
            .args
            .iter()
            .filter(|arg| arg.kind == ArgKind::Path)
            .filter_map(|arg| args.get(&arg.name).and_then(|v| v.as_str()).map(|v| (arg.name.as_str(), v)))
            .collect()
    }
}

fn bad(field: &str, why: &str) -> ToolError {
    ToolError::new(BAD_MANIFEST, format!("{}: {}", field, why))
}

fn check_name(field: &str, value: &str) -> Result<(), ToolError> {
    if value.is_empty() {
        return Err(bad(field, "this is empty"));
    }
    if value.len() > 40 {
        return Err(bad(field, "this is longer than forty characters"));
    }
    let ok = value
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !value.starts_with('-')
        && !value.ends_with('-');
    if !ok {
        return Err(bad(field, "use lower case letters, digits and dashes, and do not start or end with a dash"));
    }
    Ok(())
}

fn check_summary(field: &str, value: &str) -> Result<(), ToolError> {
    if value.trim().is_empty() {
        return Err(bad(field, "a summary is required, because a person has to read it"));
    }
    if value.len() > 200 {
        return Err(bad(field, "this is longer than two hundred characters"));
    }
    Ok(())
}

/// Deliberately small: enough to suggest a name, not enough to be a spell checker.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut current = vec![i];
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            current.push((prev[j] + 1).min(current[j - 1] + 1).min(prev[j - 1] + cost));
        }
        prev = current;
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn good() -> String {
        json!({
            "schema": 1,
            "name": "find",
            "version": "0.1.0",
            "summary": "Search a folder for text",
            "access": "read",
            "commands": [
                {
                    "name": "grep",
                    "summary": "Find lines containing text",
                    "args": [
                        { "name": "text", "kind": "text", "summary": "what to look for", "required": true },
                        { "name": "path", "kind": "path", "summary": "where to look", "default": "." },
                        { "name": "limit", "kind": "number", "summary": "how many matches" }
                    ]
                }
            ]
        })
        .to_string()
    }

    #[test]
    fn a_manifest_a_person_would_write_parses() {
        let manifest = Manifest::parse(&good()).unwrap();
        assert_eq!(manifest.name, "find");
        assert_eq!(manifest.access, Access::Read);
        assert_eq!(manifest.commands[0].args.len(), 3);
    }

    #[test]
    fn an_unknown_key_rejects_the_whole_manifest() {
        // A key nobody reads looks exactly like a restriction nobody applies.
        let text = good().replace("\"access\":\"read\"", "\"access\":\"read\",\"sandbox\":\"strict\"");
        let error = Manifest::parse(&text).unwrap_err();
        assert_eq!(error.code, BAD_MANIFEST);
        assert!(error.message.contains("sandbox"), "{}", error.message);
    }

    #[test]
    fn a_manifest_from_a_future_version_is_refused() {
        let text = good().replace("\"schema\":1", "\"schema\":9");
        let error = Manifest::parse(&text).unwrap_err();
        assert!(error.message.contains("version 9"), "{}", error.message);
    }

    #[test]
    fn a_tool_with_no_commands_is_refused() {
        let mut manifest = Manifest::parse(&good()).unwrap();
        manifest.commands.clear();
        assert!(manifest.validate().unwrap_err().message.contains("no commands"));
    }

    #[test]
    fn a_name_that_is_not_a_name_is_refused() {
        for bad_name in ["Find!", "find me", "-find", "", "FIND"] {
            let text = good().replace("\"name\":\"find\"", &format!("\"name\":\"{}\"", bad_name));
            assert!(Manifest::parse(&text).is_err(), "{} was accepted", bad_name);
        }
    }

    #[test]
    fn two_commands_with_one_name_are_refused() {
        let text = good().replace(
            "\"commands\":[",
            "\"commands\":[{\"name\":\"grep\",\"summary\":\"Again\",\"args\":[]},",
        );
        assert!(Manifest::parse(&text).unwrap_err().message.contains("share this name"));
    }

    #[test]
    fn an_argument_that_is_both_required_and_defaulted_is_refused() {
        let text = good().replace(
            "\"default\":\".\"",
            "\"required\":true,\"default\":\".\"",
        );
        assert!(Manifest::parse(&text).unwrap_err().message.contains("both"));
    }

    fn command() -> Command {
        Manifest::parse(&good()).unwrap().commands.remove(0)
    }

    #[test]
    fn arguments_that_fit_are_accepted() {
        let manifest = Manifest::parse(&good()).unwrap();
        let mut args = Map::new();
        args.insert("text".to_string(), json!("hello"));
        args.insert("path".to_string(), json!("notes"));
        args.insert("limit".to_string(), json!(10));
        assert!(manifest.check_args(&command(), &args).is_ok());
    }

    #[test]
    fn a_missing_required_argument_is_refused_with_its_summary() {
        let manifest = Manifest::parse(&good()).unwrap();
        let error = manifest.check_args(&command(), &Map::new()).unwrap_err();
        assert_eq!(error.code, MISSING_ARG);
        assert!(error.hint.unwrap().contains("what to look for"));
    }

    #[test]
    fn an_unknown_argument_is_refused_with_a_correction() {
        let manifest = Manifest::parse(&good()).unwrap();
        let mut args = Map::new();
        args.insert("txt".to_string(), json!("hello"));
        let error = manifest.check_args(&command(), &args).unwrap_err();
        assert_eq!(error.code, UNKNOWN_ARG);
        assert!(error.hint.unwrap().contains("text"), "no suggestion was offered");
        assert_eq!(error.usage.as_deref(), Some("find grep TEXT [PATH] [LIMIT]"));
    }

    #[test]
    fn a_wrongly_typed_argument_is_refused_before_anything_runs() {
        let manifest = Manifest::parse(&good()).unwrap();
        let mut args = Map::new();
        args.insert("text".to_string(), json!(5));
        assert_eq!(manifest.check_args(&command(), &args).unwrap_err().code, BAD_ARG);

        let mut args = Map::new();
        args.insert("text".to_string(), json!("hello"));
        args.insert("limit".to_string(), json!("many"));
        assert_eq!(manifest.check_args(&command(), &args).unwrap_err().code, BAD_ARG);
    }

    #[test]
    fn path_arguments_are_the_ones_that_get_checked_again() {
        let manifest = Manifest::parse(&good()).unwrap();
        let mut args = Map::new();
        args.insert("text".to_string(), json!("hello"));
        args.insert("path".to_string(), json!("notes"));
        args.insert("limit".to_string(), json!(3));
        let command = command();
        let paths = manifest.path_args(&command, &args);
        assert_eq!(paths, vec![("path", "notes")]);
    }
    #[test]
    fn a_call_gets_ten_seconds_unless_the_manifest_asks_for_more() {
        let manifest = Manifest::parse(&good()).unwrap();
        assert_eq!(manifest.timeout_ms, None);
        assert_eq!(manifest.call_timeout_ms(), DEFAULT_TIMEOUT_MS);
        assert_eq!(manifest.call_timeout_ms(), 10_000);
    }

    #[test]
    fn a_manifest_may_ask_for_longer_and_is_believed_up_to_the_ceiling() {
        let mut value: serde_json::Value = serde_json::from_str(&good()).unwrap();
        value["timeout_ms"] = json!(25_000);
        let manifest = Manifest::parse(&value.to_string()).unwrap();
        assert_eq!(manifest.call_timeout_ms(), 25_000);

        // Past the ceiling it is brought down rather than refused: the tool still works, it just does not hold the
        // session open for an hour.
        value["timeout_ms"] = json!(3_600_000);
        let manifest = Manifest::parse(&value.to_string()).unwrap();
        assert_eq!(manifest.call_timeout_ms(), MAX_TIMEOUT_MS);
        // 2.1.0 moved the ceiling from a minute to five because `run test` is a call that takes minutes. The number is
        // written here as well as in the constant, so moving it again is a decision somebody makes in two places.
        assert_eq!(manifest.call_timeout_ms(), 300_000);
    }

    #[test]
    fn a_call_that_is_given_no_time_at_all_is_refused() {
        let mut value: serde_json::Value = serde_json::from_str(&good()).unwrap();
        value["timeout_ms"] = json!(0);
        let refused = Manifest::parse(&value.to_string()).expect_err("a zero deadline was accepted");
        assert!(refused.message.contains("timeout_ms"), "{}", refused.message);
    }

}
