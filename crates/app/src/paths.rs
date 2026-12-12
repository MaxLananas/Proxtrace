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

/// Where the previous contents of everything written are kept. Outside the workspace, so the agent cannot reach it.
pub fn journal_dir(dir: &Path) -> PathBuf {
    dir.join("journal")
}

/// The one record that survives a restart. It holds a name and a public key, never a secret, so it is safe to read
/// and boring to steal.
pub fn paired_path(dir: &Path) -> PathBuf {
    dir.join("paired.json")
}

pub fn load_paired(dir: &Path) -> Option<(String, [u8; 32])> {
    let text = std::fs::read_to_string(paired_path(dir)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let name = value.get("name")?.as_str()?.to_string();
    let bytes = proxtrace_core::auth::b64_decode(value.get("public")?.as_str()?)?;
    if bytes.len() != 32 {
        return None;
    }
    let mut public = [0u8; 32];
    public.copy_from_slice(&bytes);
    Some((name, public))
}

pub fn save_paired(dir: &Path, name: &str, public: &[u8; 32]) -> Result<(), String> {
    let value = serde_json::json!({ "name": name, "public": proxtrace_core::auth::b64_encode(public) });
    std::fs::write(paired_path(dir), value.to_string())
        .map_err(|e| format!("could not remember the pairing: {}", e))
}

pub fn forget_paired(dir: &Path) -> Result<(), String> {
    match std::fs::remove_file(paired_path(dir)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("could not forget the pairing: {}", e)),
    }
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
