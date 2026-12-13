//! Bring a file out of the workspace, in one piece or in pieces.
//!
//! The direction is the part that is easy to get wrong. `pull` reads from the **machine's workspace** and hands the
//! bytes back to the agent: the agent calls it, the content comes back in the answer, and the agent writes it into
//! whatever folder it keeps its own work in. Nothing on this machine is changed by a pull.
//!
//! Which is why it is a read: a tool that only reads should be in a session that can only read, and a pull that shared
//! a binary with `push` would have had to declare `write` and take a write session with it.
//!
//! Two sizes matter. A text file comes back as text so an agent can read it; anything else comes back as base64, and the
//! answer says which. And a file too big for one answer is paged: `offset` and `max-bytes` walk it, and `next_offset`
//! says where to carry on, so a 40 MB log is a few calls rather than a hung one.
//!
//! ```text
//! px-pull /path/to/folder
//! {"id":"1","command":"file","args":{"path":"notes/today.md"}}
//! {"id":"2","command":"file","args":{"path":"big.log","offset":65536,"max_bytes":65536}}
//! ```

use proxtrace_core::errors::ToolError;
use proxtrace_core::tool::Manifest;
use proxtrace_tools::place::{number, optional_text, text, Place};
use proxtrace_tools::protocol::{serve, Tool};
use serde_json::{json, Map, Value};
use std::io::BufReader;

const MANIFEST: &str = r#"{
  "schema": 1,
  "name": "pull",
  "version": "0.1.0",
  "summary": "Read a file out of the workspace and hand its bytes back, so they can be kept somewhere else",
  "access": "read",
  "timeout_ms": 30000,
  "commands": [
    {
      "name": "file",
      "summary": "Read a file, as text when it is text and as base64 when it is not",
      "args": [
        { "name": "path", "kind": "path", "summary": "the file to bring out", "required": true },
        { "name": "encoding", "kind": "text", "summary": "text, base64, or auto to decide by looking" },
        { "name": "offset", "kind": "number", "summary": "byte to start at, for a file too big for one answer", "default": 0 },
        { "name": "max-bytes", "kind": "number", "summary": "how much to bring back at most", "default": 65536 }
      ]
    },
    {
      "name": "list",
      "summary": "Say how big a file is and what it would come back as, without bringing it",
      "args": [{ "name": "path", "kind": "path", "summary": "the file to look at", "required": true }]
    }
  ]
}"#;

/// The most one answer may carry. Larger than the default page and far below what a line protocol can be asked to
/// swallow: an agent that wants more asks again with `offset`, which is the point.
pub const MAX_PAGE: u64 = 4 * 1024 * 1024;

struct Pull {
    place: Place,
}

impl Pull {
    fn read(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let path = self.place.existing(&text(args, "path")?)?;
        if path.is_dir() {
            return Err(ToolError::new("px1.pull.not_a_file", "pull: that is a folder".to_string())
                .hint("list it and pull the files, or use the file listing on the app's own route"));
        }
        let bytes = std::fs::read(&path)
            .map_err(|e| ToolError::new("px1.pull.read_failed", format!("pull: {}: {}", path.display(), e)))?;
        let total = bytes.len() as u64;
        let offset = number(args, "offset").unwrap_or(0).min(total);
        let want = number(args, "max-bytes").unwrap_or(65536).clamp(1, MAX_PAGE);
        let end = (offset + want).min(total);
        let page = &bytes[offset as usize..end as usize];
        let from = offset as usize;
        let to = end as usize;

        // `auto` means the page, not the file: a page cut out of the middle of a utf-8 file is often still text, and a
        // page cut through a multi-byte character is not. `from_utf8` decides, so a cut page comes back as base64
        // rather than as a question mark that the agent would faithfully write back into a file.
        let asked = optional_text(args, "encoding").unwrap_or_else(|| "auto".to_string());
        let as_text = match asked.to_ascii_lowercase().as_str() {
            "text" => true,
            "base64" | "b64" => false,
            _ => std::str::from_utf8(page).is_ok(),
        };
        let content = if as_text {
            String::from_utf8_lossy(page).to_string()
        } else {
            proxtrace_core::auth::b64_encode(page)
        };
        Ok(json!({
            "path": path.to_string_lossy(),
            "total_bytes": total,
            "offset": from,
            "bytes": page.len(),
            "blake3": proxtrace_tools::place::proxtrace_tunnel_hash(&bytes[from..to]),
            "blake3_whole": proxtrace_tools::place::proxtrace_tunnel_hash(&bytes),
            "encoding": if as_text { "text" } else { "base64" },
            "content": content,
            "next_offset": if to < bytes.len() { Value::from(to) } else { Value::Null },
        }))
    }

    fn list(&self, args: &Map<String, Value>) -> Result<Value, ToolError> {
        let path = self.place.existing(&text(args, "path")?)?;
        if path.is_dir() {
            return Err(ToolError::new("px1.pull.not_a_file", "pull: that is a folder".to_string()));
        }
        let bytes = std::fs::read(&path)
            .map_err(|e| ToolError::new("px1.pull.read_failed", format!("pull: {}: {}", path.display(), e)))?;
        Ok(json!({
            "path": path.to_string_lossy(),
            "total_bytes": bytes.len(),
            "looks_like": if std::str::from_utf8(&bytes).is_ok() { "text" } else { "binary" },
            "blake3": proxtrace_tools::place::proxtrace_tunnel_hash(&bytes),
            "pages": (bytes.len() as u64 + 65535) / 65536,
        }))
    }
}

impl Tool for Pull {
    fn manifest(&self) -> Manifest {
        Manifest::parse(MANIFEST).expect("the built in manifest is valid")
    }

    fn call(&mut self, command: &str, args: &Map<String, Value>) -> Result<Value, ToolError> {
        match command {
            "file" => self.read(args),
            "list" => self.list(args),
            other => Err(ToolError::new("px1.tool.unknown_command", format!("pull has no command called {}", other))),
        }
    }
}

fn main() {
    let root = match std::env::args().nth(1) {
        Some(root) => root,
        None => {
            eprintln!("usage: px-pull WORKSPACE");
            std::process::exit(2);
        }
    };
    let place = match Place::new("pull", &root) {
        Ok(place) => place,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(2);
        }
    };
    let mut pull = Pull { place };
    let _ = pull.manifest();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    if let Err(e) = serve(&mut pull, BufReader::new(stdin.lock()), &mut stdout) {
        eprintln!("px-pull: {}", e);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxtrace_core::tool::Access;

    fn workspace(tag: &str) -> (Pull, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("proxtrace-pull-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        (Pull { place: Place::new("pull", &base.to_string_lossy()).unwrap() }, base)
    }

    fn args(pairs: &[(&str, Value)]) -> Map<String, Value> {
        let mut map = Map::new();
        for (key, value) in pairs {
            map.insert(key.to_string(), value.clone());
        }
        map
    }

    #[test]
    fn it_is_a_read_tool_because_pulling_changes_nothing_on_this_machine() {
        let (pull, _dir) = workspace("manifest");
        let manifest = pull.manifest();
        assert_eq!(manifest.name, "pull");
        assert_eq!(manifest.access, Access::Read);
        assert_eq!(manifest.commands.len(), 2);
    }

    #[test]
    fn a_text_file_comes_back_as_text_with_its_hashes() {
        let (mut pull, dir) = workspace("text");
        std::fs::write(dir.join("notes.md"), "# today\n").unwrap();
        let said = pull.call("file", &args(&[("path", json!("notes.md"))])).unwrap();
        assert_eq!(said["content"], "# today\n");
        assert_eq!(said["encoding"], "text");
        assert_eq!(said["total_bytes"], 8);
        assert!(said["next_offset"].is_null());
        assert_eq!(said["blake3"], said["blake3_whole"]);
    }

    /// A file that is not text comes back as base64 rather than as a lossy decode, because the agent is going to write
    /// these bytes somewhere and a question mark is not a byte.
    #[test]
    fn a_binary_file_comes_back_as_base64_and_round_trips() {
        let (mut pull, dir) = workspace("binary");
        let bytes: Vec<u8> = vec![0x00, 0xff, 0x10, 0x80, b'h', b'i'];
        std::fs::write(dir.join("blob.bin"), &bytes).unwrap();
        let said = pull.call("file", &args(&[("path", json!("blob.bin"))])).unwrap();
        assert_eq!(said["encoding"], "base64");
        let decoded = proxtrace_core::auth::b64_decode(said["content"].as_str().unwrap()).unwrap();
        assert_eq!(decoded, bytes);
    }

    /// A file bigger than one answer is walked with `offset` and `next_offset`, and the pieces hash to the whole.
    #[test]
    fn a_file_too_big_for_one_answer_is_paged_and_says_where_to_carry_on() {
        let (mut pull, dir) = workspace("paged");
        let all: String = (0..1000).map(|n| format!("line {}\n", n)).collect();
        std::fs::write(dir.join("big.log"), &all).unwrap();
        let first = pull
            .call("file", &args(&[("path", json!("big.log")), ("max-bytes", json!(256))]))
            .unwrap();
        assert_eq!(first["bytes"], 256);
        let next = first["next_offset"].as_u64().expect("a page that is not the last one says where to carry on");
        assert_eq!(next, 256);
        let mut put_back = String::new();
        put_back.push_str(first["content"].as_str().unwrap());
        let mut offset = next;
        loop {
            let page = pull
                .call("file", &args(&[("path", json!("big.log")), ("max-bytes", json!(256)), ("offset", json!(offset))]))
                .unwrap();
            put_back.push_str(page["content"].as_str().unwrap());
            match page["next_offset"].as_u64() {
                Some(more) => offset = more,
                None => break,
            }
        }
        assert_eq!(put_back, all, "the pages did not add up to the file");
    }

    #[test]
    fn asking_for_text_from_a_page_that_is_not_text_is_refused_by_the_reader_not_the_writer() {
        let (mut pull, dir) = workspace("lied");
        std::fs::write(dir.join("blob.bin"), [0xff, 0xfe, 0x00]).unwrap();
        let said = pull.call("file", &args(&[("path", json!("blob.bin")), ("encoding", json!("auto"))])).unwrap();
        assert_eq!(said["encoding"], "base64");
    }

    #[test]
    fn a_folder_a_missing_file_and_a_path_that_leaves_are_all_refused() {
        let (mut pull, dir) = workspace("refusals");
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        assert_eq!(pull.call("file", &args(&[("path", json!("folder"))])).unwrap_err().code, "px1.pull.not_a_file");
        assert_eq!(pull.call("file", &args(&[("path", json!("nope"))])).unwrap_err().code, "px1.jail.unknown_path");
        assert!(pull.call("file", &args(&[("path", json!("../etc"))])).unwrap_err().code.starts_with("px1.jail."));
    }

    #[test]
    fn list_says_the_size_and_the_hash_without_bringing_the_file() {
        let (mut pull, dir) = workspace("list");
        std::fs::write(dir.join("a.txt"), b"hello").unwrap();
        let said = pull.call("list", &args(&[("path", json!("a.txt"))])).unwrap();
        assert_eq!(said["total_bytes"], 5);
        assert_eq!(said["looks_like"], "text");
        assert_eq!(said["pages"], 1);
        assert!(said["content"].is_null());
    }
}
