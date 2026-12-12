//! Saying yes to a tool, once, for one file.
//!
//! A tool is a program that runs with your rights: it can read the folder it was given and everything else you can
//! read. Naming it on a command line is not the same as approving it, because a command line is copied from
//! somewhere, and a folder of programs is a thing people paste. So the app keeps its own list of the programs it
//! has been told about, with the hash of the file at the time, and it starts only what is on that list with that
//! exact hash.
//!
//! The list is a record rather than a security measure in itself. What makes it worth writing down is what happens
//! without it. A tool that no person has approved does not start, is not offered to an agent, and cannot be called:
//! the agent sees a session with no tools and is told so, which is the truth.

use std::path::{Path, PathBuf};

pub const SCHEMA: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approved {
    /// The name the tool calls itself. Two programs with the same name are the same entry, so approving a new one
    /// replaces what was said about the old one rather than sitting beside it.
    pub name: String,
    pub path: String,
    pub blake3: String,
    pub at_ms: u64,
}

pub fn path(app_dir: &Path) -> PathBuf {
    app_dir.join("tools.json")
}

pub fn load(app_dir: &Path) -> Result<Vec<Approved>, String> {
    let path = path(app_dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{} cannot be read: {}", path.display(), e)),
    };
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{} is not readable: {}", path.display(), e))?;
    if value.get("schema").and_then(|v| v.as_u64()).unwrap_or(0) != SCHEMA as u64 {
        return Err(format!(
            "{} was written by a version of this app that this build does not know. it is left alone rather than guessed at.",
            path.display()
        ));
    }
    let mut out = Vec::new();
    for entry in value.get("approved").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
        let Some(name) = entry.get("name").and_then(|v| v.as_str()) else { continue };
        let Some(file) = entry.get("path").and_then(|v| v.as_str()) else { continue };
        let Some(hash) = entry.get("blake3").and_then(|v| v.as_str()) else { continue };
        out.push(Approved {
            name: name.to_string(),
            path: file.to_string(),
            blake3: hash.to_string(),
            at_ms: entry.get("at_ms").and_then(|v| v.as_u64()).unwrap_or(0),
        });
    }
    Ok(out)
}

/// Record one approval. The file is written whole, through a temporary beside it, so a crash in the middle leaves the
/// list that was there rather than half of a new one.
pub fn save(app_dir: &Path, approved: &[Approved]) -> Result<(), String> {
    let path = path(app_dir);
    let entries: Vec<serde_json::Value> = approved
        .iter()
        .map(|entry| {
            serde_json::json!({
                "name": entry.name,
                "path": entry.path,
                "blake3": entry.blake3,
                "at_ms": entry.at_ms,
            })
        })
        .collect();
    let document = serde_json::json!({ "schema": SCHEMA, "approved": entries });
    let text = serde_json::to_string_pretty(&document).map_err(|e| format!("{}", e))?;
    let temporary = path.with_extension("json.part");
    std::fs::write(&temporary, text).map_err(|e| format!("{} cannot be written: {}", temporary.display(), e))?;
    std::fs::rename(&temporary, &path).map_err(|e| format!("{} cannot be replaced: {}", path.display(), e))?;
    Ok(())
}

/// Add one approval, replacing anything said about a tool with the same name.
pub fn approve(app_dir: &Path, entry: Approved) -> Result<(), String> {
    let mut list = load(app_dir)?;
    list.retain(|held| held.name != entry.name);
    list.push(entry);
    save(app_dir, &list)
}

/// Whether this exact file has been approved under this name. A tool that was rebuilt, edited or swapped for another
/// program is a different file, so the answer is no until a person says yes again. That is the whole point of
/// keeping the hash rather than the path.
pub fn is_approved(list: &[Approved], name: Option<&str>, path: &str, blake3: &str) -> bool {
    list.iter().any(|held| {
        held.blake3 == blake3 && held.path == path && name.map(|n| n == held.name).unwrap_or(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_dir(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("proxtrace-tools-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    #[test]
    fn an_empty_list_is_no_tools_and_no_complaint() {
        let dir = a_dir("empty");
        assert_eq!(load(&dir).unwrap(), Vec::new());
    }

    #[test]
    fn an_approval_survives_a_restart_and_is_matched_by_hash_rather_than_by_path() {
        let dir = a_dir("approve");
        approve(
            &dir,
            Approved {
                name: "px-find".to_string(),
                path: "/opt/px-find".to_string(),
                blake3: "aaa".to_string(),
                at_ms: 1,
            },
        )
        .unwrap();
        let list = load(&dir).unwrap();
        assert_eq!(list.len(), 1);
        assert!(is_approved(&list, Some("px-find"), "/opt/px-find", "aaa"));
        // The same path with different bytes is a different program, and nobody has approved it.
        assert!(!is_approved(&list, Some("px-find"), "/opt/px-find", "bbb"));
        // And so is the same bytes at a path that was never approved.
        assert!(!is_approved(&list, Some("px-find"), "/tmp/px-find", "aaa"));
    }

    #[test]
    fn approving_a_name_again_replaces_what_was_said_before() {
        let dir = a_dir("replace");
        for hash in ["one", "two"] {
            approve(
                &dir,
                Approved {
                    name: "px-find".to_string(),
                    path: "/opt/px-find".to_string(),
                    blake3: hash.to_string(),
                    at_ms: 1,
                },
            )
            .unwrap();
        }
        let list = load(&dir).unwrap();
        assert_eq!(list.len(), 1, "two approvals of one name should be one entry");
        assert_eq!(list[0].blake3, "two");
    }

    #[test]
    fn a_list_from_a_version_that_does_not_exist_is_refused_rather_than_half_read() {
        let dir = a_dir("schema");
        std::fs::write(path(&dir), r#"{"schema": 9, "approved": []}"#).unwrap();
        let reason = load(&dir).unwrap_err();
        assert!(reason.contains("tools.json"), "{}", reason);
        assert!(reason.contains("left alone"), "{}", reason);
    }
}
