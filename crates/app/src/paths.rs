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
