//! Finding PowerShell on this machine, which two tools need to agree about.
//!
//! Kept in one place because `shot` uses PowerShell to capture the screen on Windows and `pwsh` runs it, and a second
//! copy of "where is it" is a second answer to the same question.

use std::path::{Path, PathBuf};

/// `pwsh` first, because it is PowerShell 7 and the one people install; `powershell.exe` second, because it is on every
/// Windows machine ever shipped.
pub fn find_powershell() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["pwsh.exe", "powershell.exe"]
    } else {
        &["pwsh", "powershell"]
    };
    for name in names {
        if let Some(found) = on_path(name) {
            return Some(found);
        }
    }
    if cfg!(windows) {
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let candidate = Path::new(&system).join("System32/WindowsPowerShell/v1.0/powershell.exe");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

/// The first of these names that is on `PATH`, for the tools whose program is whichever one this machine happens to
/// have installed. The list is ours in every case: nothing here comes from a call.
pub fn find_on_path(names: &[&str]) -> Option<PathBuf> {
    for name in names {
        if let Some(found) = on_path(name) {
            return Some(found);
        }
    }
    None
}

fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{}.exe", name));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    // Every test in here runs a real program, so they are unix only; on windows the module is empty and the import
    // would be an unused one, which this workspace treats as an error.
    #[cfg(unix)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_program_that_is_on_the_path_is_found_and_one_that_is_not_is_not() {
        // `sh` is on every unix; a name invented here is on none of them.
        assert!(find_on_path(&["proxtrace-nothing-called-this"]).is_none());
        assert!(find_on_path(&["sh"]).is_some());
    }
}
