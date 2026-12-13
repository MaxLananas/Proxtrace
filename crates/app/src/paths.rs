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

/// The one record that survives a restart. It holds a name and a public key, never a secret, so it is safe to read
/// and boring to steal. It is kept per workspace, because being admitted to one folder says nothing about another.
pub fn paired_path(app_dir: &Path, workspace: &str) -> PathBuf {
    workspace_dir(app_dir, workspace).join("paired.yaml")
}

/// The JSON an earlier build wrote for the same folder. Read when the YAML is absent, then converted in place (O-12).
pub fn paired_path_before(app_dir: &Path, workspace: &str) -> PathBuf {
    workspace_dir(app_dir, workspace).join("paired.json")
}

pub fn load_paired(app_dir: &Path, workspace: &str) -> Option<(String, [u8; 32])> {
    let value = crate::config::read(&paired_path(app_dir, workspace), &paired_path_before(app_dir, workspace)).ok()??;
    let name = value.get("name")?.as_str()?.to_string();
    let bytes = proxtrace_core::auth::b64_decode(value.get("public")?.as_str()?)?;
    if bytes.len() != 32 {
        return None;
    }
    let mut public = [0u8; 32];
    public.copy_from_slice(&bytes);
    Some((name, public))
}

pub fn save_paired(app_dir: &Path, workspace: &str, name: &str, public: &[u8; 32]) -> Result<(), String> {
    let path = paired_path(app_dir, workspace);
    if let Some(parent) = path.parent() {
        ensure(parent)?;
    }
    let value = serde_json::json!({ "name": name, "public": proxtrace_core::auth::b64_encode(public) });
    crate::config::write(&path, &value).map_err(|e| format!("could not remember the pairing: {}", e))
}

/// Forget one workspace's admitted agent, or every workspace's when no folder is named.
pub fn forget_paired(app_dir: &Path, workspace: Option<&str>) -> Result<usize, String> {
    // Every name a pairing could be under: the YAML, the JSON an earlier build wrote, and the JSON a migration kept.
    let names = |dir: &Path| -> Vec<PathBuf> {
        let mut found = Vec::new();
        for name in ["paired.yaml", "paired.json", "paired.json.migrated"] {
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
    use super::shown;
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
}
