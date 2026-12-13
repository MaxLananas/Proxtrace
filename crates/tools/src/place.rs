//! Where a tool is allowed to touch, and the arithmetic every tool needs to do it.
//!
//! The app admits a call before a tool sees it: a `path` argument travels through the folder line first. This is the
//! second check, and it exists because a tool is a program somebody can run by hand. `px-find` had its own copy of it;
//! six tools with six copies is six chances for one of them to be a little more permissive than the others, so it is
//! one file now.
//!
//! Three rules, and they are deliberately dull:
//!
//! * a path is relative, and an absolute one is refused rather than trimmed — `C:\Windows` and `/etc` both look like
//!   typos to a tool that was told it lives in one folder;
//! * `..` is refused by canonicalising and comparing, not by counting dots, because a symlink does not contain any;
//! * a path that is about to be created has its **parent** canonicalised instead, since the thing itself is not there
//!   yet and a tool that cannot make a file it was asked to make is a tool that gets used by hand.

use proxtrace_core::errors::ToolError;
use std::path::{Path, PathBuf};

pub const ROOTED: &str = "px1.jail.rooted";
pub const ESCAPE: &str = "px1.jail.parent_escape";
pub const UNKNOWN: &str = "px1.jail.unknown_path";

/// The folder a tool was given, and the one place it may write.
#[derive(Clone, Debug)]
pub struct Place {
    root: PathBuf,
    /// The name the tool calls itself, so a refusal reads as coming from the tool and not from a library.
    name: String,
}

impl Place {
    /// Take the root the app passed as the first argument. A root that cannot be canonicalised is a mistake by whoever
    /// started the process, not something to work around.
    pub fn new(name: &str, root: &str) -> Result<Place, String> {
        let root = std::fs::canonicalize(root).map_err(|e| format!("{}: {}: {}", name, root, e))?;
        Ok(Place { root, name: name.to_string() })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// A path that must already exist.
    pub fn existing(&self, asked: &str) -> Result<PathBuf, ToolError> {
        let path = self.inside(asked)?;
        if !path.exists() {
            return Err(ToolError::new(UNKNOWN, format!("{}: {}: there is no such file or folder", self.name, asked))
                .hint("list the folder first, or check the name"));
        }
        Ok(path)
    }

    /// A path that may or may not exist: the parent has to be real, the last part does not.
    ///
    /// This is what makes `mkdir`, `write` and `push` possible without turning "does not exist" into a way past the
    /// folder line: a path whose parent is outside the root is refused here, whether or not its last part exists.
    pub fn creatable(&self, asked: &str) -> Result<PathBuf, ToolError> {
        let path = self.inside(asked)?;
        if path.exists() {
            return Ok(path);
        }
        let parent = path.parent().ok_or_else(|| self.refuse(asked, "it has no folder to be made in"))?;
        // Walk up to the nearest folder that exists, then canonicalise that. A folder that has to be made is fine; a
        // folder that is a symlink out of the root is not.
        let mut anchor = parent;
        while !anchor.exists() {
            anchor = anchor.parent().ok_or_else(|| self.refuse(asked, "it has no folder to be made in"))?;
        }
        let real = std::fs::canonicalize(anchor).map_err(|_| self.refuse(asked, "its folder cannotbe resolved"))?;
        if !real.starts_with(&self.root) {
            return Err(self.refuse(asked, "its folder is outside the workspace"));
        }
        Ok(path)
    }

    /// The shared part: relative, no parent steps, and inside the root once resolved.
    fn inside(&self, asked: &str) -> Result<PathBuf, ToolError> {
        let asked = asked.trim();
        if asked.is_empty() {
            return Err(self.refuse(asked, "it is empty"));
        }
        if asked.contains('\0') {
            return Err(self.refuse(asked, "it has a control character in it"));
        }
        if Path::new(asked).is_absolute() || asked.starts_with('/') || asked.starts_with('\\') {
            return Err(
                ToolError::new(ROOTED, format!("{}: {}: absolute paths are not accepted here", self.name, asked))
                    .hint("give a path relative to the workspace"),
            );
        }
        // A drive letter on windows, spelled either way.
        let bytes = asked.as_bytes();
        if bytes.len() > 1 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            return Err(ToolError::new(ROOTED, format!("{}: {}: absolute paths are not accepted here", self.name, asked))
                .hint("give a path relative to the workspace"));
        }
        let joined = self.root.join(asked);
        // `..` is caught by resolving, not by looking for the two dots: a symlink named `docs` is the same escape and
        // has none. A path that does not exist yet resolves through its closest existing ancestor.
        let mut probe = joined.clone();
        let mut rest = Vec::new();
        while !probe.exists() {
            match (probe.file_name(), probe.parent()) {
                (Some(name), Some(parent)) => {
                    rest.push(name.to_os_string());
                    probe = parent.to_path_buf();
                }
                _ => return Err(self.refuse(asked, "it does not resolve")),
            }
        }
        let resolved = std::fs::canonicalize(&probe).map_err(|_| self.refuse(asked, "it does not resolve"))?;
        let mut full = resolved;
        for part in rest.iter().rev() {
            full.push(part);
        }
        if !full.starts_with(&self.root) {
            return Err(ToolError::new(ESCAPE, format!("{}: {}: that path leaves the workspace", self.name, asked))
                .hint("paths are relative to the workspace you were given"));
        }
        Ok(full)
    }

    fn refuse(&self, asked: &str, why: &str) -> ToolError {
        ToolError::new(UNKNOWN, format!("{}: {}: {}", self.name, asked, why)).hint("give a path inside the workspace")
    }
}

/// A text argument, or a refusal that names it.
pub fn text(args: &serde_json::Map<String, serde_json::Value>, name: &str) -> Result<String, ToolError> {
    match args.get(name) {
        Some(serde_json::Value::String(value)) => Ok(value.clone()),
        Some(_) => Err(ToolError::new(proxtrace_core::tool::BAD_ARG, format!("{} has to be text", name))),
        None => Err(ToolError::new(proxtrace_core::tool::MISSING_ARG, format!("{} is required", name))
            .hint(format!("pass {{\"{}\": \"...\"}}", name))),
    }
}

pub fn optional_text(args: &serde_json::Map<String, serde_json::Value>, name: &str) -> Option<String> {
    args.get(name).and_then(|value| value.as_str()).map(|value| value.to_string())
}

pub fn flag(args: &serde_json::Map<String, serde_json::Value>, name: &str) -> bool {
    args.get(name).and_then(|value| value.as_bool()).unwrap_or(false)
}

pub fn number(args: &serde_json::Map<String, serde_json::Value>, name: &str) -> Option<u64> {
    args.get(name).and_then(|value| value.as_u64())
}

/// The blake3 of a file, or `None` when it is not there. Used for the two arguments that make a write safe:
/// `expect`, which refuses a file somebody else has changed, and the hash returned by every write.
pub fn hash_of(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(proxtrace_tunnel_hash(&bytes))
}

/// blake3 over bytes, named once so every tool agrees with every other about what a hash of a file is.
pub fn proxtrace_tunnel_hash(bytes: &[u8]) -> String {
    // The tunnel crate owns the one hash implementation in this workspace, and a second one would eventually disagree.
    proxtrace_tunnel_verify_hash(bytes)
}

fn proxtrace_tunnel_verify_hash(bytes: &[u8]) -> String {
    proxtrace_tunnel::verify::hash(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(tag: &str) -> Place {
        let base = std::env::temp_dir().join(format!("proxtrace-place-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("inside")).unwrap();
        std::fs::create_dir_all(base.join("inside/deeper")).unwrap();
        std::fs::write(base.join("inside/file.txt"), b"hello").unwrap();
        Place::new("test", &base.join("inside").to_string_lossy()).unwrap()
    }

    #[test]
    fn a_plain_relative_path_is_inside() {
        let place = place("plain");
        assert!(place.existing("file.txt").is_ok());
        assert!(place.existing("deeper").is_ok());
    }

    #[test]
    fn a_path_that_leaves_is_refused_and_the_code_says_which_kind() {
        let place = place("escape");
        let error = place.existing("../file.txt").unwrap_err();
        assert!(error.code.starts_with("px1.jail."), "{}", error.code);
        assert_eq!(place.existing("/etc/passwd").unwrap_err().code, ROOTED);
        assert_eq!(place.existing("C:\\Windows").unwrap_err().code, ROOTED);
    }

    #[test]
    fn a_file_that_is_about_to_be_made_is_allowed_and_one_in_a_folder_that_leaves_is_not() {
        let place = place("creatable");
        assert!(place.creatable("new.txt").is_ok());
        assert!(place.creatable("a/b/c.txt").is_ok());
        assert!(place.creatable("../outside.txt").is_err());
    }

    #[test]
    fn a_file_that_is_not_there_is_a_refusal_that_says_so() {
        let place = place("missing");
        let error = place.existing("nope.txt").unwrap_err();
        assert_eq!(error.code, UNKNOWN);
        assert!(error.to_json().to_string().contains("no such file"), "{}", error.to_json());
    }

    #[test]
    fn the_hash_is_the_one_the_rest_of_the_program_uses() {
        assert_eq!(hash_of(&place("hash").existing("file.txt").unwrap()).unwrap().len(), 64);
    }
}
