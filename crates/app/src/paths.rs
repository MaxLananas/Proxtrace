//! Where the app keeps its own things, and nowhere else.
//!
//! The app writes nothing inside a workspace: no cache, no lock file, no logs. Everything it owns lives in one
//! folder of its own, which is why a workspace can be deleted without losing anything the app needs, and why an
//! agent that has been handed a folder can never read the record of what it did with it.

use std::path::{Path, PathBuf};

/// The override exists so a test, or a second install, can point the app somewhere harmless.
pub const APP_DIR_ENV: &str = "PROXTRACE_APP_DIR";

pub fn app_dir() -> Result<PathBuf, String> {
    if let Some(explicit) = std::env::var_os(APP_DIR_ENV) {
        return Ok(PathBuf::from(explicit));
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return Ok(PathBuf::from(appdata).join("proxtrace"));
        }
        Err("APPDATA is not set, so there is nowhere to keep the app's own files".to_string())
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return Ok(PathBuf::from(home).join(".proxtrace"));
        }
        Err("HOME is not set, so there is nowhere to keep the app's own files".to_string())
    }
}

pub fn ensure(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {}", dir.display(), e))
}

pub fn audit_dir(dir: &Path) -> PathBuf {
    dir.join("audit")
}

/// The folder that holds everything this machine remembers about one workspace.
///
/// The name is a hash of the folder's own path, exactly as the policy is named, so two folders never share a record
/// and a record never has to name the folder it belongs to. Before this existed, the pairing and the session audit
/// were one file each for the whole machine, which meant a second folder inherited the first folder's admitted
/// agent — the one promise this program makes about who gets in, broken by a shared file name.
pub fn workspace_dir(app_dir: &Path, workspace: &str) -> PathBuf {
    app_dir.join("workspaces").join(workspace_key(workspace))
}

/// The first sixteen characters of the hash, because a folder name that long is already unique and stays readable.
pub fn workspace_key(workspace: &str) -> String {
    let name = proxtrace_tunnel::verify::hash(workspace.as_bytes());
    name[..16].to_string()
}

/// Where one workspace's session record is kept: its own folder under `audit`, so two folders never interleave two
/// chains into one file that then fails to verify.
pub fn session_dir(app_dir: &Path, workspace: &str) -> PathBuf {
    audit_dir(app_dir).join(workspace_key(workspace))
}

/// Every session record this machine holds, one per workspace, for the report and for `forget`.
pub fn session_dirs(app_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(audit_dir(app_dir)) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// Where an earlier build kept what it read back as an admission: a name and a public key, per folder.
///
/// Read in 2.2.0 for one reason only — so somebody who upgrades keeps the "you were here before" note once — and
/// deleted the first time this build writes down who was here. See `last_agent_path`.
pub fn paired_path(app_dir: &Path, workspace: &str) -> PathBuf {
    workspace_dir(app_dir, workspace).join("paired.yaml")
}

/// Who was admitted the last time this folder had a session.
///
/// **This is not an admission.** Every run starts unpaired, on purpose, and this file is only the name — kept so the
/// note handed to the next agent can say "you have been here before, the session id has changed", which is the one
/// sentence that helps somebody whose last signature has just stopped verifying. Nothing reads this file to decide
/// whether anybody is in: the room is built empty in `main.rs` and the file is not consulted.
pub fn last_agent_path(app_dir: &Path, workspace: &str) -> PathBuf {
    workspace_dir(app_dir, workspace).join("last-agent.yaml")
}

/// The name from the last session in this folder, if there was one and this build wrote it down.
///
/// Before 2.2.0 the same information lived in `paired.yaml` alongside the public key, and a person who upgraded should
/// not lose the "you were here before" note once. So the old file is read as a fallback and then replaced: after the
/// first run that pairs, no file shaped like an admission is left on disk.
pub fn load_last_agent(app_dir: &Path, workspace: &str) -> Option<String> {
    let value = crate::config::read(&last_agent_path(app_dir, workspace), &paired_path(app_dir, workspace)).ok()??;
    let name = value.get("name")?.as_str()?.trim().to_string();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Remember the name, and take away every file an earlier build could have read as "this agent is in".
pub fn save_last_agent(app_dir: &Path, workspace: &str, name: &str) -> Result<(), String> {
    let path = last_agent_path(app_dir, workspace);
    if let Some(parent) = path.parent() {
        ensure(parent)?;
    }
    // Written first: the name is the part worth keeping, and the removals below are the part that must not be skipped
    // silently if a file is locked.
    let value = serde_json::json!({ "name": name });
    crate::config::write(&path, &value).map_err(|e| format!("could not write down who was here: {}", e))?;
    // The key that used to live here was never an admission in 2.2.0 either, but a file that looks like one is a file
    // somebody will eventually wire back into the decision. So it goes — the three old names, and not the one just
    // written, which is why this is not `forget_paired`.
    for old in ["paired.yaml", "paired.json", "paired.json.migrated"] {
        let _ = std::fs::remove_file(workspace_dir(app_dir, workspace).join(old));
    }
    Ok(())
}

/// Forget one workspace's admitted agent, or every workspace's when no folder is named.
pub fn forget_paired(app_dir: &Path, workspace: Option<&str>) -> Result<usize, String> {
    // Every name a pairing could be under: the YAML, the JSON an earlier build wrote, and the JSON a migration kept.
    let names = |dir: &Path| -> Vec<PathBuf> {
        let mut found = Vec::new();
        for name in ["paired.yaml", "paired.json", "paired.json.migrated", "last-agent.yaml"] {
            let path = dir.join(name);
            if path.exists() {
                found.push(path);
            }
        }
        found
    };
    let paths: Vec<PathBuf> = match workspace {
        Some(workspace) => names(&workspace_dir(app_dir, workspace)),
        None => {
            let mut found = Vec::new();
            if let Ok(entries) = std::fs::read_dir(app_dir.join("workspaces")) {
                for entry in entries.flatten() {
                    found.extend(names(&entry.path()));
                }
            }
            found
        }
    };
    let mut forgotten = 0;
    for path in paths {
        match std::fs::remove_file(&path) {
            Ok(()) => forgotten += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("could not forget the pairing: {}", e)),
        }
    }
    Ok(forgotten)
}

/// A path as a person reads it.
///
/// `std::fs::canonicalize` on Windows answers with the verbatim form, `\\?\C:\Users\owner\work`, because that is how
/// the system says "no, really, this exact name, do not interpret it". It is correct and it is unreadable: the prefix
/// makes every path on the screen start with four punctuation marks and wrap awkwardly at anything narrow. The
/// platform crate already has the function that removes it for comparisons; this is the same function used at the
/// display boundary, in the places where a path becomes text.
///
/// Only for display. The path the policy is keyed by, and the path the jail is built from, stay exactly as
/// `canonicalize` answered, because changing those would silently orphan every policy saved by an earlier version.
pub fn shown(path: &Path) -> String {
    proxtrace_platform::strip_verbatim(&path.to_string_lossy())
}

/// The same, for a path that is already text: the workspace string the session keeps, which is what the policy is
/// keyed by and what the header shows.
pub fn shown_text(path: &str) -> String {
    proxtrace_platform::strip_verbatim(path)
}

#[cfg(test)]
mod tests {
    use super::{load_last_agent, save_last_agent, shown, workspace_dir};
    use std::path::Path;

    #[test]
    fn the_verbatim_prefix_is_taken_off_paths_that_are_shown() {
        // What `canonicalize` answers on Windows, which is the form every screenshot had.
        assert_eq!(shown(Path::new(r"\\?\C:\Users\owner\work")), r"C:\Users\owner\work");
        // A network path keeps its two leading slashes and loses the rest of the prefix.
        assert_eq!(shown(Path::new(r"\\?\UNC\server\share")), r"\\server\share");
        // A path that never had the prefix is left alone, on both platforms.
        assert_eq!(shown(Path::new("/home/owner/work")), "/home/owner/work");
    }

    /// 2.2.0. The name of the last agent in a folder is kept; the file an earlier build read as an admission is not.
    #[test]
    fn the_remembered_name_is_a_name_and_the_admission_shaped_file_is_gone() {
        let base = std::env::temp_dir().join(format!("proxtrace-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let folder = workspace_dir(&base, "/home/owner/work");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("paired.yaml"), r#"{"name": "yesterday", "public": "AAAA"}"#).unwrap();

        // Before this build has paired in the folder, the old file is read for the name only.
        assert_eq!(load_last_agent(&base, "/home/owner/work").as_deref(), Some("yesterday"));
        // Writing the name down removes it, so nothing shaped like an admission is left behind.
        save_last_agent(&base, "/home/owner/work", "today").unwrap();
        assert!(!folder.join("paired.yaml").exists(), "the old admission file survived");
        assert!(folder.join("last-agent.yaml").exists(), "the name was not written down");
        assert_eq!(load_last_agent(&base, "/home/owner/work").as_deref(), Some("today"));
        std::fs::remove_dir_all(&base).ok();
    }
}
