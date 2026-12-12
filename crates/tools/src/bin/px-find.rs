//! Search a folder for text.
//!
//! The first real tool, and deliberately the least powerful one worth having: it reads, it never writes, and it
//! stops at a limit. Everything it can do is visible in its manifest, and everything it touches is a path the app
//! admitted before this process was asked anything.
//!
//! Run it by hand to see the contract:
//!
//! ```text
//! px-find /path/to/folder
//! {"id":"1","command":"describe"}
//! {"id":"2","command":"grep","args":{"text":"TODO"}}
//! ```

use proxtrace_core::errors::ToolError;
use proxtrace_core::tool::Manifest;
use proxtrace_tools::protocol::{serve, Tool};
use serde_json::{json, Map, Value};
use std::io::BufReader;
use std::path::{Path, PathBuf};

/// Above this a file is skipped rather than slurped, because a tool that stalls on a database file is a tool that
/// looks broken.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const DEFAULT_LIMIT: usize = 50;

/// Folders that are nobody's source code. Searching them is slow and answers a question nobody asked.
const NOISE: [&str; 3] = ["node_modules", "target", ".git"];

const MANIFEST: &str = r#"{
  "schema": 1,
  "name": "find",
  "version": "0.1.0",
  "summary": "Search a folder for text without changing anything",
  "access": "read",
  "commands": [
    {
      "name": "grep",
      "summary": "Find lines containing text",
      "args": [
        { "name": "text", "kind": "text", "summary": "the text to look for", "required": true },
        { "name": "path", "kind": "path", "summary": "the folder to search, relative to the workspace", "default": "." },
        { "name": "limit", "kind": "number", "summary": "how many matches to return", "default": 50 },
        { "name": "ignore-case", "kind": "flag", "summary": "ignore upper and lower case", "default": false }
      ]
    },
    {
      "name": "files",
      "summary": "List the files in a folder",
      "args": [
        { "name": "path", "kind": "path", "summary": "the folder to list", "default": "." }
      ]
    }
  ]
}"#;

struct Find {
    root: PathBuf,
}

impl Find {
    /// A path from the app, resolved inside the root. Refused if it leaves, even though the app already checked:
    /// a second check costs nothing and survives somebody later calling the tool directly.
    fn resolve(&self, asked: &str) -> Result<PathBuf, ToolError> {
        let candidate = if Path::new(asked).is_absolute() {
            return Err(ToolError::new("px1.jail.rooted", format!("find: {}: absolute paths are not accepted here", asked))
                .hint("give a path relative to the workspace"));
        } else {
            self.root.join(asked)
        };
        let resolved = candidate
            .canonicalize()
            .map_err(|_| ToolError::unknown_path("find", asked, None))?;
        if !resolved.starts_with(&self.root) {
            return Err(ToolError::new("px1.jail.parent_escape", format!("find: {}: that path leaves the workspace", asked))
                .hint("paths are relative to the workspace you were given"));
        }
        Ok(resolved)
    }

    fn grep(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let needle = args.get("text").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        if needle.is_empty() {
            return Err(ToolError::new("px1.tool.bad_arg", "find: the text to look for is empty")
                .hint("an empty search matches every line, which is never what anybody wanted"));
        }
        let ignore_case = args.get("ignore-case").and_then(|v| v.as_bool()).unwrap_or(false);
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(DEFAULT_LIMIT)
            .clamp(1, 1_000);
        let from = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        let start = self.resolve(from)?;

        let mut matches = Vec::new();
        let mut scanned = 0usize;
        let mut truncated = false;
        let mut stack = vec![start];
        while let Some(next) = stack.pop() {
            let entries = match std::fs::read_dir(&next) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                // Hidden things are other people's business: a tool that walks .git or node_modules is slow and
                // answers a question nobody asked.
                if name.starts_with('.') || NOISE.contains(&name.as_str()) {
                    continue;
                }
                let path = entry.path();
                let metadata = match entry.metadata() {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                if metadata.is_dir() {
                    stack.push(path);
                    continue;
                }
                if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&path) else { continue };
                if bytes.contains(&0) {
                    continue;
                }
                scanned += 1;
                let text = String::from_utf8_lossy(&bytes);
                for (number, line) in text.lines().enumerate() {
                    let hit = if ignore_case {
                        line.to_lowercase().contains(&needle.to_lowercase())
                    } else {
                        line.contains(&needle)
                    };
                    if !hit {
                        continue;
                    }
                    if matches.len() >= limit {
                        truncated = true;
                        break;
                    }
                    let shown = line.trim();
                    matches.push(json!({
                        "file": path.strip_prefix(&self.root).unwrap_or(&path).to_string_lossy(),
                        "line": number + 1,
                        "text": if shown.chars().count() > 200 {
                            format!("{}...", shown.chars().take(200).collect::<String>())
                        } else {
                            shown.to_string()
                        },
                    }));
                }
                if truncated {
                    break;
                }
            }
            if truncated {
                break;
            }
        }

        Ok(json!({
            "matches": matches,
            "truncated": truncated,
            "files_scanned": scanned,
        }))
    }

    fn files(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let from = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        let start = self.resolve(from)?;
        let mut names = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&start) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') || NOISE.contains(&name.as_str()) {
                    continue;
                }
                let kind = match entry.metadata() {
                    Ok(m) if m.is_dir() => "folder",
                    Ok(_) => "file",
                    Err(_) => continue,
                };
                names.push(json!({ "name": name, "kind": kind }));
            }
        }
        names.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(json!({ "path": from, "entries": names }))
    }
}

impl Tool for Find {
    fn manifest(&self) -> Manifest {
        Manifest::parse(MANIFEST).expect("the built in manifest is checked by a test")
    }

    fn call(&mut self, command: &str, args: &Map<String, Value>) -> Result<Value, ToolError> {
        match command {
            "grep" => self.grep(args),
            "files" => self.files(args),
            other => Err(ToolError::new("px1.tool.unknown_command", format!("find has no command called '{}'", other))),
        }
    }
}

fn main() {
    let root = match std::env::args().nth(1) {
        Some(root) => root,
        None => {
            eprintln!("usage: px-find WORKSPACE");
            std::process::exit(2);
        }
    };
    let root = match std::fs::canonicalize(&root) {
        Ok(root) => root,
        Err(e) => {
            eprintln!("px-find: {}: {}", root, e);
            std::process::exit(2);
        }
    };

    let mut find = Find { root };
    // The manifest is compiled in, so this is a programming error rather than a configuration problem and the test
    // below is what keeps it from shipping.
    let _ = find.manifest();

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    if let Err(e) = serve(&mut find, BufReader::new(stdin.lock()), &mut stdout) {
        eprintln!("px-find: {}", e);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxtrace_core::tool::{Access, Arg, ArgKind, Command};

    fn tree(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("px-find-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::create_dir_all(base.join("node_modules")).unwrap();
        std::fs::write(base.join("src/one.rs"), "fn main() {}\n// TODO: write this\n").unwrap();
        std::fs::write(base.join("src/two.rs"), "// todo: lower case\n").unwrap();
        std::fs::write(base.join("node_modules/junk.js"), "// TODO in a place we do not look\n").unwrap();
        std::fs::canonicalize(&base).unwrap()
    }

    fn find(tag: &str) -> Find {
        Find { root: tree(tag) }
    }

    fn args(pairs: &[(&str, Value)]) -> Map<String, Value> {
        let mut map = Map::new();
        for (key, value) in pairs {
            map.insert(key.to_string(), value.clone());
        }
        map
    }

    #[test]
    fn the_built_in_manifest_is_valid() {
        let manifest = find("manifest").manifest();
        assert_eq!(manifest.name, "find");
        assert_eq!(manifest.access, Access::Read);
        assert_eq!(manifest.commands.len(), 2);
        // The unused imports below are the shape of the manifest, listed here so a change to it is a change here.
        let _: fn(String, ArgKind, String, bool, Option<Value>) -> Arg =
            |name, kind, summary, required, default| Arg { name, kind, summary, required, default };
        let _ = Command { name: String::new(), summary: String::new(), args: Vec::new() };
    }

    #[test]
    fn grep_finds_lines_and_skips_what_it_should() {
        let mut tool = find("grep");
        let result = tool.call("grep", &args(&[("text", json!("TODO"))])).unwrap();
        let matches = result["matches"].as_array().unwrap();
        assert_eq!(matches.len(), 1, "{:?}", matches);
        assert_eq!(matches[0]["file"], "src/one.rs");
        assert_eq!(matches[0]["line"], 2);
    }

    #[test]
    fn ignore_case_finds_both_spellings() {
        let mut tool = find("case");
        let result = tool
            .call("grep", &args(&[("text", json!("todo")), ("ignore-case", json!(true))]))
            .unwrap();
        assert_eq!(result["matches"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn the_limit_stops_the_search_and_says_so() {
        let mut tool = find("limit");
        let result = tool
            .call("grep", &args(&[("text", json!("todo")), ("ignore-case", json!(true)), ("limit", json!(1))]))
            .unwrap();
        assert_eq!(result["matches"].as_array().unwrap().len(), 1);
        assert_eq!(result["truncated"], true);
    }

    #[test]
    fn an_empty_search_is_refused_rather_than_matching_everything() {
        let mut tool = find("empty");
        let error = tool.call("grep", &args(&[("text", json!(""))])).unwrap_err();
        assert_eq!(error.code, "px1.tool.bad_arg");
    }

    #[test]
    fn a_path_outside_the_root_is_refused_even_though_the_app_checked() {
        let mut tool = find("escape");
        let error = tool.call("grep", &args(&[("text", json!("x")), ("path", json!(".."))])).unwrap_err();
        assert!(error.code.starts_with("px1.jail."), "{}", error.code);
    }

    #[test]
    fn an_absolute_path_is_refused() {
        let mut tool = find("absolute");
        let elsewhere = std::env::temp_dir().to_string_lossy().to_string();
        let error = tool.call("grep", &args(&[("text", json!("x")), ("path", json!(elsewhere))])).unwrap_err();
        assert_eq!(error.code, "px1.jail.rooted");
    }

    #[test]
    fn listing_a_folder_gives_names_and_kinds() {
        let mut tool = find("files");
        let result = tool.call("files", &args(&[])).unwrap();
        let entries = result["entries"].as_array().unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["src"], "hidden and noise folders should not appear: {:?}", names);
        assert_eq!(entries[0]["kind"], "folder");
    }
}
