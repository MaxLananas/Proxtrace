//! Change a file in the folder, on purpose, and refuse when the file is not the one that was read.
//!
//! The app can already write a file. What it could not do is change one safely, so an agent that wanted to fix a line
//! had two choices: write the whole file back from memory, or ask a person. The first is how a file gets quietly
//! emptied; the second is how an agent stops being useful at the third edit.
//!
//! So every writing command here takes an optional `expect`: the blake3 the file had when the agent read it. If the
//! file has changed since, the call is refused rather than applied, because the change somebody else made is not the
//! agent's to overwrite. Every call returns the blake3 afterwards, so the next call has something to say `expect` with
//! and a chain of edits can prove it saw each state.
//!
//! Everything else is deliberate: `replace` refuses when the text it was given appears more than once (that is how
//! `}` replaces the wrong brace), `move` refuses to overwrite, and `remove` refuses a folder with anything in it —
//! deleting a tree is a decision for the app, not for a tool with one argument.
//!
//! ```text
//! px-edit /path/to/folder
//! {"id":"1","command":"replace","args":{"path":"src/main.rs","find":"old","with":"new","expect":"<blake3>"}}
//! ```

use proxtrace_core::errors::ToolError;
use proxtrace_core::tool::Manifest;
use proxtrace_tools::place::{flag, hash_of, number, optional_text, text, Place};
use proxtrace_tools::protocol::{serve, Tool};
use serde_json::{json, Map, Value};
use std::io::BufReader;
use std::path::Path;

const MANIFEST: &str = r#"{
  "schema": 1,
  "name": "edit",
  "version": "0.1.0",
  "summary": "Change a file in the workspace without replacing what somebody else changed",
  "access": "write",
  "timeout_ms": 20000,
  "commands": [
    {
      "name": "replace",
      "summary": "Replace one piece of text with another",
      "args": [
        { "name": "path", "kind": "path", "summary": "the file to change", "required": true },
        { "name": "find", "kind": "text", "summary": "the exact text to replace", "required": true },
        { "name": "with", "kind": "text", "summary": "what to put in its place", "required": true },
        { "name": "all", "kind": "flag", "summary": "replace every occurrence rather than refusing when there is more than one", "default": false },
        { "name": "expect", "kind": "text", "summary": "the blake3 the file had when you read it" }
      ]
    },
    {
      "name": "write",
      "summary": "Write a whole file, for one that does not exist yet or one you have just read",
      "args": [
        { "name": "path", "kind": "path", "summary": "the file to write", "required": true },
        { "name": "text", "kind": "text", "summary": "the whole contents", "required": true },
        { "name": "expect", "kind": "text", "summary": "the blake3 the file had when you read it" },
        { "name": "overwrite", "kind": "flag", "summary": "replace a file that exists without naming its hash", "default": false }
      ]
    },
    {
      "name": "insert",
      "summary": "Put text at a line number without touching the rest of the file",
      "args": [
        { "name": "path", "kind": "path", "summary": "the file to change", "required": true },
        { "name": "at", "kind": "number", "summary": "the line to insert before, counting from 1", "required": true },
        { "name": "text", "kind": "text", "summary": "the line or lines to insert", "required": true },
        { "name": "expect", "kind": "text", "summary": "the blake3 the file had when you read it" }
      ]
    },
    {
      "name": "mkdir",
      "summary": "Make a folder, and any folders above it that are missing",
      "args": [{ "name": "path", "kind": "path", "summary": "the folder to make", "required": true }]
    },
    {
      "name": "move",
      "summary": "Move or rename a file or folder",
      "args": [
        { "name": "from", "kind": "path", "summary": "what to move", "required": true },
        { "name": "to", "kind": "path", "summary": "where it should end up", "required": true }
      ]
    },
    {
      "name": "copy",
      "summary": "Copy a file",
      "args": [
        { "name": "from", "kind": "path", "summary": "the file to copy", "required": true },
        { "name": "to", "kind": "path", "summary": "where the copy goes", "required": true }
      ]
    },
    {
      "name": "remove",
      "summary": "Remove a file, or a folder that is already empty",
      "args": [{ "name": "path", "kind": "path", "summary": "what to remove", "required": true }]
    }
  ]
}"#;

pub const STALE: &str = "px1.edit.stale";
pub const NO_MATCH: &str = "px1.edit.no_match";
pub const AMBIGUOUS: &str = "px1.edit.ambiguous";
pub const NOT_TEXT: &str = "px1.edit.not_text";
pub const EXISTS: &str = "px1.edit.exists";
pub const NOT_EMPTY: &str = "px1.edit.not_empty";

struct Edit {
    place: Place,
}

impl Edit {
    /// Read a file as text. A file that is not text is refused by name rather than mangled through a lossy decode:
    /// writing back what a lossy decode produced is how an image becomes a text file with questions marks in it.
    fn read_text(&self, path: &Path) -> Result<String, ToolError> {
        let bytes = std::fs::read(path)
            .map_err(|e| ToolError::new(NOT_TEXT, format!("edit: {}: {}", path.display(), e)))?;
        String::from_utf8(bytes).map_err(|_| {
            ToolError::new(NOT_TEXT, format!("edit: {}: this file is not text", path.display()))
                .hint("use read with an encoding, or leave it alone")
        })
    }

    /// The check that makes every other command safe: the file on disk must still be the file that was read.
    fn same_as_read(&self, path: &Path, expect: Option<&str>) -> Result<(), ToolError> {
        let Some(expected) = expect else { return Ok(()) };
        let actual = hash_of(path).unwrap_or_default();
        if !actual.eq_ignore_ascii_case(expected.trim()) {
            return Err(ToolError::new(
                STALE,
                format!("edit: {}: this file has changed since you read it", path.display()),
            )
            .hint("read it again and make the change against what is there now"));
        }
        Ok(())
    }

    /// Write beside the file and rename over it, so a reader never sees half a file and a failed write leaves the old
    /// one where it was.
    fn put(&self, path: &Path, bytes: &[u8]) -> Result<String, ToolError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                ToolError::new("px1.edit.write_failed", format!("edit: {}: {}", parent.display(), e))
            })?;
        }
        let temp = path.with_file_name(format!(
            ".{}.px1-new",
            path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".to_string())
        ));
        std::fs::write(&temp, bytes)
            .map_err(|e| ToolError::new("px1.edit.write_failed", format!("edit: {}: {}", temp.display(), e)))?;
        std::fs::rename(&temp, path).map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            ToolError::new("px1.edit.write_failed", format!("edit: {}: {}", path.display(), e))
        })?;
        Ok(proxtrace_tools::place::proxtrace_tunnel_hash(bytes))
    }

    fn replace(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let path = self.place.existing(&text(args, "path")?)?;
        let find = text(args, "find")?;
        let with = text(args, "with")?;
        if find.is_empty() {
            return Err(ToolError::new("px1.tool.bad_arg", "edit: the text to replace is empty")
                .hint("an empty search matches everywhere, which is never what anybody meant"));
        }
        self.same_as_read(&path, optional_text(args, "expect").as_deref())?;
        let before = self.read_text(&path)?;
        let found = before.matches(&find).count();
        if found == 0 {
            return Err(ToolError::new(NO_MATCH, format!("edit: {}: that text is not in this file", path.display()))
                .hint("read the file again: it may have changed, or the whitespace may differ"));
        }
        if found > 1 && !flag(args, "all") {
            return Err(ToolError::new(
                AMBIGUOUS,
                format!("edit: {}: that text appears {} times", path.display(), found),
            )
            .hint("give a longer piece of text so it can only mean one place, or pass all: true"));
        }
        let after = if flag(args, "all") { before.replace(&find, &with) } else { before.replacen(&find, &with, 1) };
        let hash = self.put(&path, after.as_bytes())?;
        Ok(json!({
            "path": path.to_string_lossy(),
            "replaced": found,
            "bytes": after.len(),
            "blake3": hash,
        }))
    }

    fn write(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let path = self.place.creatable(&text(args, "path")?)?;
        let content = text(args, "text")?;
        let existed = path.exists();
        let expect = optional_text(args, "expect");
        if existed && expect.is_none() && !flag(args, "overwrite") {
            return Err(ToolError::new(
                EXISTS,
                format!("edit: {}: this file already exists", path.display()),
            )
            .hint("read it and pass its blake3 as expect, or pass overwrite: true if you mean to replace it"));
        }
        self.same_as_read(&path, expect.as_deref())?;
        let hash = self.put(&path, content.as_bytes())?;
        Ok(json!({
            "path": path.to_string_lossy(),
            "bytes": content.len(),
            "blake3": hash,
            "created": !existed,
        }))
    }

    fn insert(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let path = self.place.existing(&text(args, "path")?)?;
        let at = number(args, "at").unwrap_or(0) as usize;
        if at == 0 {
            return Err(ToolError::new("px1.tool.bad_arg", "edit: at is counted from 1")
                .hint("to put text at the very top, use at: 1"));
        }
        self.same_as_read(&path, optional_text(args, "expect").as_deref())?;
        let before = self.read_text(&path)?;
        let mut lines: Vec<&str> = before.split_inclusive('\n').collect();
        let position = at - 1;
        if position > lines.len() {
            return Err(ToolError::new(
                "px1.tool.bad_arg",
                format!("edit: {}: this file has {} lines, so there is no line {}", path.display(), lines.len(), at),
            )
            .hint("count the lines again, or append by writing the whole file"));
        }
        let mut added = text(args, "text")?;
        if !added.ends_with('\n') {
            added.push('\n');
        }
        lines.insert(position, Box::leak(added.into_boxed_str()));
        let after = lines.concat();
        let hash = self.put(&path, after.as_bytes())?;
        Ok(json!({ "path": path.to_string_lossy(), "at": at, "bytes": after.len(), "blake3": hash }))
    }

    fn mkdir(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let path = self.place.creatable(&text(args, "path")?)?;
        let existed = path.exists();
        if existed && !path.is_dir() {
            return Err(ToolError::new(EXISTS, format!("edit: {}: that is a file, not a folder", path.display())));
        }
        std::fs::create_dir_all(&path)
            .map_err(|e| ToolError::new("px1.edit.write_failed", format!("edit: {}: {}", path.display(), e)))?;
        Ok(json!({ "path": path.to_string_lossy(), "created": !existed }))
    }

    fn move_to(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let from = self.place.existing(&text(args, "from")?)?;
        let to = self.place.creatable(&text(args, "to")?)?;
        if to.exists() {
            return Err(ToolError::new(EXISTS, format!("edit: {}: something is already there", to.display()))
                .hint("move it out of the way first, or choose another name"));
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                ToolError::new("px1.edit.write_failed", format!("edit: {}: {}", parent.display(), e))
            })?;
        }
        std::fs::rename(&from, &to)
            .map_err(|e| ToolError::new("px1.edit.write_failed", format!("edit: {}: {}", from.display(), e)))?;
        Ok(json!({ "from": from.to_string_lossy(), "to": to.to_string_lossy() }))
    }

    fn copy_to(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let from = self.place.existing(&text(args, "from")?)?;
        if from.is_dir() {
            return Err(ToolError::new("px1.edit.not_a_file", "edit: copying a folder is not something this does")
                .hint("copy the files one at a time, or move the folder"));
        }
        let to = self.place.creatable(&text(args, "to")?)?;
        if to.exists() {
            return Err(ToolError::new(EXISTS, format!("edit: {}: something is already there", to.display())));
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                ToolError::new("px1.edit.write_failed", format!("edit: {}: {}", parent.display(), e))
            })?;
        }
        let bytes = std::fs::read(&from)
            .map_err(|e| ToolError::new("px1.edit.write_failed", format!("edit: {}: {}", from.display(), e)))?;
        let hash = self.put(&to, &bytes)?;
        Ok(json!({ "from": from.to_string_lossy(), "to": to.to_string_lossy(), "bytes": bytes.len(), "blake3": hash }))
    }

    fn remove(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let path = self.place.existing(&text(args, "path")?)?;
        if path == self.place.root() {
            return Err(ToolError::new("px1.jail.rooted", "edit: the workspace itself is not something this removes"));
        }
        if path.is_dir() {
            let mut entries = std::fs::read_dir(&path)
                .map_err(|e| ToolError::new("px1.edit.write_failed", format!("edit: {}: {}", path.display(), e)))?;
            if entries.next().is_some() {
                return Err(ToolError::new(
                    NOT_EMPTY,
                    format!("edit: {}: this folder has things in it", path.display()),
                )
                .hint("removing a folder and everything in it is a decision for the person at the window"));
            }
            std::fs::remove_dir(&path)
                .map_err(|e| ToolError::new("px1.edit.write_failed", format!("edit: {}: {}", path.display(), e)))?;
            return Ok(json!({ "path": path.to_string_lossy(), "removed": "empty folder" }));
        }
        let hash = hash_of(&path).unwrap_or_default();
        std::fs::remove_file(&path)
            .map_err(|e| ToolError::new("px1.edit.write_failed", format!("edit: {}: {}", path.display(), e)))?;
        Ok(json!({ "path": path.to_string_lossy(), "removed": "file", "blake3": hash }))
    }
}

impl Tool for Edit {
    fn manifest(&self) -> Manifest {
        Manifest::parse(MANIFEST).expect("the built in manifest is valid")
    }

    fn call(&mut self, command: &str, args: &Map<String, Value>) -> Result<Value, ToolError> {
        match command {
            "replace" => self.replace(args),
            "write" => self.write(args),
            "insert" => self.insert(args),
            "mkdir" => self.mkdir(args),
            "move" => self.move_to(args),
            "copy" => self.copy_to(args),
            "remove" => self.remove(args),
            other => Err(ToolError::new("px1.tool.unknown_command", format!("edit has no command called {}", other))),
        }
    }
}

fn main() {
    let root = match std::env::args().nth(1) {
        Some(root) => root,
        None => {
            eprintln!("usage: px-edit WORKSPACE");
            std::process::exit(2);
        }
    };
    let place = match Place::new("edit", &root) {
        Ok(place) => place,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(2);
        }
    };
    let mut edit = Edit { place };
    let _ = edit.manifest();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    if let Err(e) = serve(&mut edit, BufReader::new(stdin.lock()), &mut stdout) {
        eprintln!("px-edit: {}", e);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxtrace_core::tool::Access;

    fn workspace(tag: &str) -> (Edit, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("proxtrace-edit-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::write(base.join("src/main.rs"), "fn main() {\n    old();\n}\n").unwrap();
        let place = Place::new("edit", &base.to_string_lossy()).unwrap();
        (Edit { place }, base)
    }

    fn args(pairs: &[(&str, Value)]) -> Map<String, Value> {
        let mut map = Map::new();
        for (key, value) in pairs {
            map.insert(key.to_string(), value.clone());
        }
        map
    }

    #[test]
    fn the_manifest_matches_the_commands_that_exist() {
        let (mut edit, _dir) = workspace("manifest");
        let manifest = edit.manifest();
        assert_eq!(manifest.name, "edit");
        assert_eq!(manifest.access, Access::Write);
        assert_eq!(manifest.commands.len(), 7);
        // Every name in the manifest is answered rather than refused as unknown. `remove` is the one that can succeed
        // on a call this thin, which is why the assertion is on the code rather than on the shape.
        for command in ["replace", "write", "insert", "mkdir", "move", "copy", "remove"] {
            match edit.call(command, &args(&[("path", json!("src/main.rs"))])) {
                Ok(_) => assert_eq!(command, "remove", "{} succeeded on nothing", command),
                Err(error) => assert_ne!(error.code, "px1.tool.unknown_command", "{} is not implemented", command),
            }
        }
    }

    #[test]
    fn a_replace_changes_one_place_and_returns_the_hash_of_the_result() {
        let (mut edit, dir) = workspace("replace");
        let result = edit
            .call("replace", &args(&[("path", json!("src/main.rs")), ("find", json!("old()")), ("with", json!("new()"))]))
            .unwrap();
        assert_eq!(result["replaced"], 1);
        let now = std::fs::read_to_string(dir.join("src/main.rs")).unwrap();
        assert!(now.contains("new()"), "{}", now);
        assert_eq!(result["blake3"], json!(hash_of(&dir.join("src/main.rs")).unwrap()));
    }

    /// The reason `expect` exists. A file that changed after it was read is refused, and the refusal says to read it
    /// again rather than "conflict", which is a word an agent cannot do anything with.
    #[test]
    fn an_edit_against_a_file_that_changed_is_refused() {
        let (mut edit, dir) = workspace("stale");
        let stale = hash_of(&dir.join("src/main.rs")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        let error = edit
            .call(
                "replace",
                &args(&[
                    ("path", json!("src/main.rs")),
                    ("find", json!("old()")),
                    ("with", json!("new()")),
                    ("expect", json!(stale)),
                ]),
            )
            .unwrap_err();
        assert_eq!(error.code, STALE);
        assert!(error.to_json().to_string().contains("changed since you read it"), "{}", error.to_json());
    }

    #[test]
    fn text_that_is_not_there_or_is_there_twice_is_refused_rather_than_guessed_at() {
        let (mut edit, dir) = workspace("ambiguous");
        std::fs::write(dir.join("src/main.rs"), "x = 1;\nx = 1;\n").unwrap();
        let missing = edit
            .call("replace", &args(&[("path", json!("src/main.rs")), ("find", json!("nowhere")), ("with", json!("y"))]))
            .unwrap_err();
        assert_eq!(missing.code, NO_MATCH);
        let twice = edit
            .call("replace", &args(&[("path", json!("src/main.rs")), ("find", json!("x = 1;")), ("with", json!("z"))]))
            .unwrap_err();
        assert_eq!(twice.code, AMBIGUOUS);
        // And with `all` it does exactly what it says.
        let result = edit
            .call(
                "replace",
                &args(&[("path", json!("src/main.rs")), ("find", json!("x = 1;")), ("with", json!("z")), ("all", json!(true))]),
            )
            .unwrap();
        assert_eq!(result["replaced"], 2);
        assert_eq!(std::fs::read_to_string(dir.join("src/main.rs")).unwrap(), "z\nz\n");
    }

    #[test]
    fn writing_over_a_file_needs_its_hash_or_a_person_saying_so() {
        let (mut edit, dir) = workspace("exists");
        let error = edit
            .call("write", &args(&[("path", json!("src/main.rs")), ("text", json!("gone"))]))
            .unwrap_err();
        assert_eq!(error.code, EXISTS);
        let hash = hash_of(&dir.join("src/main.rs")).unwrap();
        let result = edit
            .call("write", &args(&[("path", json!("src/main.rs")), ("text", json!("gone")), ("expect", json!(hash))]))
            .unwrap();
        assert_eq!(result["created"], false);
        assert_eq!(std::fs::read_to_string(dir.join("src/main.rs")).unwrap(), "gone");
    }

    #[test]
    fn writing_a_new_file_makes_the_folders_it_needs() {
        let (mut edit, dir) = workspace("newfile");
        let result = edit
            .call("write", &args(&[("path", json!("docs/notes/today.md")), ("text", json!("# today\n"))]))
            .unwrap();
        assert_eq!(result["created"], true);
        assert!(dir.join("docs/notes/today.md").exists());
    }

    #[test]
    fn insert_puts_text_before_a_line_and_refuses_a_line_that_is_not_there() {
        let (mut edit, dir) = workspace("insert");
        edit.call("insert", &args(&[("path", json!("src/main.rs")), ("at", json!(2)), ("text", json!("    new();"))]))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("src/main.rs")).unwrap(),
            "fn main() {\n    new();\n    old();\n}\n"
        );
        let error = edit
            .call("insert", &args(&[("path", json!("src/main.rs")), ("at", json!(99)), ("text", json!("x"))]))
            .unwrap_err();
        assert_eq!(error.code, "px1.tool.bad_arg");
    }

    #[test]
    fn move_copy_mkdir_and_remove_do_the_small_things_a_folder_needs() {
        let (mut edit, dir) = workspace("small");
        edit.call("mkdir", &args(&[("path", json!("a/b"))])).unwrap();
        assert!(dir.join("a/b").is_dir());
        edit.call("copy", &args(&[("from", json!("src/main.rs")), ("to", json!("a/b/copy.rs"))])).unwrap();
        assert!(dir.join("a/b/copy.rs").exists());
        edit.call("move", &args(&[("from", json!("a/b/copy.rs")), ("to", json!("a/moved.rs"))])).unwrap();
        assert!(dir.join("a/moved.rs").exists() && !dir.join("a/b/copy.rs").exists());
        // Moving onto something that is already there is refused rather than overwriting it.
        let error = edit
            .call("move", &args(&[("from", json!("a/moved.rs")), ("to", json!("src/main.rs"))]))
            .unwrap_err();
        assert_eq!(error.code, EXISTS);
        edit.call("remove", &args(&[("path", json!("a/moved.rs"))])).unwrap();
        assert!(!dir.join("a/moved.rs").exists());
    }

    /// A folder is only removed when it is empty. Deleting a tree is the app's decision, with its own question.
    #[test]
    fn a_folder_with_anything_in_it_is_not_removed() {
        let (mut edit, dir) = workspace("notempty");
        let error = edit.call("remove", &args(&[("path", json!("src"))])).unwrap_err();
        assert_eq!(error.code, NOT_EMPTY);
        assert!(dir.join("src/main.rs").exists());
    }

    #[test]
    fn a_path_that_leaves_the_workspace_is_refused_by_every_command() {
        let (mut edit, _dir) = workspace("escape");
        for (command, extra) in [
            ("write", vec![("text", json!("x"))]),
            ("replace", vec![("find", json!("a")), ("with", json!("b"))]),
            ("remove", vec![]),
        ] {
            let mut pairs = vec![("path", json!("../outside.txt"))];
            pairs.extend(extra);
            let error = edit.call(command, &args(&pairs)).unwrap_err();
            assert!(error.code.starts_with("px1.jail."), "{} let a path out: {}", command, error.code);
        }
    }
}
