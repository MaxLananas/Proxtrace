//! Put a file the agent has been holding into the workspace, and never over a file the agent has not read.
//!
//! The other half of `pull`, and the direction is the whole of it: the content comes **from the agent** — a file it
//! built in its own folder, a patch it wrote, a report it composed — and lands in the machine's workspace at a path the
//! app admits. Nothing on the agent's side is read by this process; it only ever writes here.
//!
//! Which is why it is a write, and why it is a separate program from `pull`: a tool declares one level of access, and a
//! `push` that shared a manifest with a `pull` would have had to declare `write` for both. Two programs, two hashes to
//! approve, two permission rows — and a read-only session that can still bring files out.
//!
//! The rule that makes it safe to use is the one `edit` has: a file that already exists needs its blake3 (`expect`) or a
//! person's `overwrite`. An agent that pushes over a file it never read is an agent that has just deleted somebody's
//! work while saying it updated it.

use proxtrace_core::errors::ToolError;
use proxtrace_core::tool::Manifest;
use proxtrace_tools::place::{flag, hash_of, optional_text, text, Place};
use proxtrace_tools::protocol::{serve, Tool};
use serde_json::{json, Map, Value};
use std::io::BufReader;

const MANIFEST: &str = r#"{
  "schema": 1,
  "name": "push",
  "version": "0.1.0",
  "summary": "Write a file you are holding into the workspace, once, without replacing one you have not read",
  "access": "write",
  "timeout_ms": 60000,
  "commands": [
    {
      "name": "file",
      "summary": "Write text or base64 into a file in the workspace",
      "args": [
        { "name": "path", "kind": "path", "summary": "where the file goes", "required": true },
        { "name": "content", "kind": "text", "summary": "the bytes, as text or as base64", "required": true },
        { "name": "encoding", "kind": "text", "summary": "text or base64" },
        { "name": "expect", "kind": "text", "summary": "the blake3 the file had when you read it" },
        { "name": "overwrite", "kind": "flag", "summary": "replace a file that exists without naming its hash", "default": false }
      ]
    }
  ]
}"#;

pub const EXISTS: &str = "px1.push.exists";
pub const STALE: &str = "px1.push.stale";
pub const BAD_BASE64: &str = "px1.push.bad_base64";

struct Push {
    place: Place,
}

impl Push {
    fn write(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let path = self.place.creatable(&text(args, "path")?)?;
        let content = text(args, "content")?;
        let encoding = optional_text(args, "encoding").unwrap_or_else(|| "text".to_string());
        let bytes = match encoding.to_ascii_lowercase().as_str() {
            "base64" | "b64" => proxtrace_core::auth::b64_decode(content.trim()).ok_or_else(|| {
                ToolError::new(BAD_BASE64, "push: the content is not base64".to_string())
                    .hint("pull returns base64 for a file that is not text; pass that string back unchanged")
            })?,
            other if other == "text" => content.clone().into_bytes(),
            other => {
                return Err(ToolError::new(
                    "px1.tool.bad_arg",
                    format!("push: {} is not an encoding this understands", other),
                )
                .hint("text or base64"))
            }
        };
        let existed = path.exists();
        let expect = optional_text(args, "expect");
        if existed {
            if let Some(expected) = &expect {
                let actual = hash_of(&path).unwrap_or_default();
                if !actual.eq_ignore_ascii_case(expected.trim()) {
                    return Err(ToolError::new(
                        STALE,
                        format!("push: {}: this file has changed since it was read", path.display()),
                    )
                    .hint("pull it again and push against what is there now"));
                }
            } else if !flag(args, "overwrite") {
                return Err(ToolError::new(EXISTS, format!("push: {}: this file already exists", path.display()))
                    .hint("pull it and pass its blake3 as expect, or pass overwrite: true if you mean to replace it"));
            }
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ToolError::new("px1.push.write_failed", format!("push: {}: {}", parent.display(), e)))?;
        }
        // Beside the file and renamed over it, so a reader never sees half of it.
        let temp = path.with_file_name(format!(
            ".{}.px1-new",
            path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".to_string())
        ));
        std::fs::write(&temp, &bytes)
            .map_err(|e| ToolError::new("px1.push.write_failed", format!("push: {}: {}", temp.display(), e)))?;
        std::fs::rename(&temp, &path).map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            ToolError::new("px1.push.write_failed", format!("push: {}: {}", path.display(), e))
        })?;
        Ok(json!({
            "path": path.to_string_lossy(),
            "bytes": bytes.len(),
            "blake3": proxtrace_tools::place::proxtrace_tunnel_hash(&bytes),
            "created": !existed,
            "encoding": if encoding.eq_ignore_ascii_case("base64") { "base64" } else { "text" },
        }))
    }
}

impl Tool for Push {
    fn manifest(&self) -> Manifest {
        Manifest::parse(MANIFEST).expect("the built in manifest is valid")
    }

    fn call(&mut self, command: &str, args: &Map<String, Value>) -> Result<Value, ToolError> {
        match command {
            "file" => self.write(args),
            other => Err(ToolError::new("px1.tool.unknown_command", format!("push has no command called {}", other))),
        }
    }
}

fn main() {
    let root = match std::env::args().nth(1) {
        Some(root) => root,
        None => {
            eprintln!("usage: px-push WORKSPACE");
            std::process::exit(2);
        }
    };
    let place = match Place::new("push", &root) {
        Ok(place) => place,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(2);
        }
    };
    let mut push = Push { place };
    let _ = push.manifest();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    if let Err(e) = serve(&mut push, BufReader::new(stdin.lock()), &mut stdout) {
        eprintln!("px-push: {}", e);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxtrace_core::tool::Access;

    fn workspace(tag: &str) -> (Push, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("proxtrace-push-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        (Push { place: Place::new("push", &base.to_string_lossy()).unwrap() }, base)
    }

    fn args(pairs: &[(&str, Value)]) -> Map<String, Value> {
        let mut map = Map::new();
        for (key, value) in pairs {
            map.insert(key.to_string(), value.clone());
        }
        map
    }

    #[test]
    fn it_is_a_write_tool_and_says_so() {
        let (push, _dir) = workspace("manifest");
        let manifest = push.manifest();
        assert_eq!(manifest.name, "push");
        assert_eq!(manifest.access, Access::Write);
    }

    #[test]
    fn text_and_base64_both_land_as_the_bytes_that_were_meant() {
        let (mut push, dir) = workspace("bytes");
        let said = push.call("file", &args(&[("path", json!("a/note.md")), ("content", json!("# hi\n"))])).unwrap();
        assert_eq!(said["created"], true);
        assert_eq!(std::fs::read(dir.join("a/note.md")).unwrap(), b"# hi\n");

        let binary: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x00, 0xff];
        let encoded = proxtrace_core::auth::b64_encode(&binary);
        push.call("file", &args(&[
            ("path", json!("a/blob.bin")),
            ("content", json!(encoded)),
            ("encoding", json!("base64")),
        ]))
        .unwrap();
        assert_eq!(std::fs::read(dir.join("a/blob.bin")).unwrap(), binary);
    }

    /// The rule that makes a push safe: over an existing file, the hash you read it at or a person's word.
    #[test]
    fn a_push_over_a_file_nobody_read_is_refused_and_the_file_is_left_alone() {
        let (mut push, dir) = workspace("exists");
        std::fs::write(dir.join("there.md"), b"somebody's work").unwrap();
        let error = push.call("file", &args(&[("path", json!("there.md")), ("content", json!("mine now"))])).unwrap_err();
        assert_eq!(error.code, EXISTS);
        assert_eq!(std::fs::read(dir.join("there.md")).unwrap(), b"somebody's work");

        // With the hash it read, it goes through, and the answer names the new state.
        let hash = hash_of(&dir.join("there.md")).unwrap();
        let said = push
            .call("file", &args(&[("path", json!("there.md")), ("content", json!("updated")), ("expect", json!(hash))]))
            .unwrap();
        assert_eq!(said["created"], false);
        assert_eq!(std::fs::read(dir.join("there.md")).unwrap(), b"updated");

        // And against the old hash, which is now stale, it is refused.
        let error = push
            .call("file", &args(&[("path", json!("there.md")), ("content", json!("again")), ("expect", json!(hash))]))
            .unwrap_err();
        assert_eq!(error.code, STALE);
    }

    #[test]
    fn overwrite_is_a_flag_a_person_can_see_in_the_question() {
        let (mut push, dir) = workspace("overwrite");
        std::fs::write(dir.join("x.md"), b"old").unwrap();
        push.call("file", &args(&[("path", json!("x.md")), ("content", json!("new")), ("overwrite", json!(true))]))
            .unwrap();
        assert_eq!(std::fs::read(dir.join("x.md")).unwrap(), b"new");
    }

    #[test]
    fn base64_that_is_not_base64_is_refused_rather_than_written_as_text() {
        let (mut push, dir) = workspace("bad64");
        let error = push
            .call("file", &args(&[("path", json!("b.bin")), ("content", json!("not base64!!")), ("encoding", json!("base64"))]))
            .unwrap_err();
        assert_eq!(error.code, BAD_BASE64);
        assert!(!dir.join("b.bin").exists());
    }

    #[test]
    fn a_push_outside_the_workspace_is_refused() {
        let (mut push, _dir) = workspace("escape");
        let error = push.call("file", &args(&[("path", json!("../out.md")), ("content", json!("x"))])).unwrap_err();
        assert!(error.code.starts_with("px1.jail."), "{}", error.code);
    }
}
