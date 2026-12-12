//! Asking Windows for a path, instead of asking a person to type one.
//!
//! A policy is a list of paths, and typing a path is the worst way to make one: a typo makes a grant that covers
//! nothing, an escape sequence is invisible, and the person has to remember where the folder is. The rest of this
//! program already refuses to guess at paths, so the window it puts in front of somebody should be the one the
//! operating system already has.
//!
//! The dialog is Windows' own, run from PowerShell rather than from hand-written COM. That is a deliberate trade:
//! the alternative is a few hundred lines of `unsafe` vtable plumbing that cannot be tested anywhere except on
//! Windows, and this project has no Windows test machine. It runs hidden, says nothing when it succeeds, and returns
//! one line. If anything at all goes wrong — no PowerShell, a policy that forbids it, an old machine — the caller gets
//! `None` and falls back to the keyboard, which still works and is still the only way on any other platform.
//!
//! What it will not do: pick a path outside the workspace for a *grant*. That refusal is not here; it is in the caller,
//! because this module's job is to ask, not to decide.

use std::path::PathBuf;
use std::process::{Command, Stdio};

/// What to ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A folder. The common case: a grant covers everything inside it.
    Folder,
    /// A file. Used when the thing being granted is one file and the person knows which one.
    File,
}

/// Is a dialog available at all? False everywhere except Windows with PowerShell present, and the window asks because
/// a key that opens nothing is worse than a key that says to type the path instead.
pub fn available() -> bool {
    if !cfg!(windows) {
        return false;
    }
    Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", "exit 0"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Ask the operating system for a path, and give back what the person chose.
///
/// `None` covers every way this can come to nothing, and they are all the same thing to the caller: nobody picked a
/// path. Cancelling, a missing PowerShell, a machine where dialogs are not allowed — one answer, and the keyboard is
/// still there.
pub fn pick(ask: Ask) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let script = match ask {
        Ask::Folder => {
            // Both shells are tried in one script: `System.Windows.Forms` is the one that exists on every Windows this
            // program runs on, and the Vista-era COM dialog is not worth a fallback chain.
            "$f = New-Object System.Windows.Forms.FolderBrowserDialog; \
             $f.Description = 'Choose a folder to give the agent rules for'; \
             $f.ShowNewFolderButton = $true; \
             if ($f.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::Out.WriteLine($f.SelectedPath) }"
        }
        Ask::File => {
            "$f = New-Object System.Windows.Forms.OpenFileDialog; \
             $f.CheckFileExists = $true; \
             if ($f.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::Out.WriteLine($f.FileName) }"
        }
    };
    let output = Command::new("powershell")
        .args(["-NoProfile", "-STA", "-Command"])
        .arg(format!("Add-Type -AssemblyName System.Windows.Forms | Out-Null; {}", script))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let chosen = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let path = PathBuf::from(chosen);
    if path.as_os_str().is_empty() {
        return None;
    }
    Some(path)
}

/// The same path as the workspace sees it, or `None` when it is not inside the workspace.
///
/// This is the only judgement this module makes, and it makes it because it is the one that knows what a Windows path
/// looks like: everything after the comparison is the caller's, done on a relative path with forward slashes.
pub fn relative_to(chosen: &std::path::Path, workspace: &std::path::Path) -> Option<String> {
    let chosen = chosen.canonicalize().ok()?;
    let workspace = workspace.canonicalize().ok()?;
    let inside = chosen.strip_prefix(&workspace).ok()?;
    let mut out = String::new();
    for part in inside.components() {
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(&part.as_os_str().to_string_lossy());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_inside_the_workspace_comes_back_with_forward_slashes() {
        let base = std::env::temp_dir().join("proxtrace-picker-test");
        std::fs::create_dir_all(base.join("ws").join("docs")).unwrap();
        let workspace = base.join("ws");
        let chosen = workspace.join("docs");
        assert_eq!(relative_to(&chosen, &workspace).as_deref(), Some("docs"));
        // The workspace itself is the empty relative path, which a grant reads as "the whole folder".
        assert_eq!(relative_to(&workspace, &workspace).as_deref(), Some(""));
    }

    #[test]
    fn a_path_outside_the_workspace_is_not_a_grant() {
        let base = std::env::temp_dir().join("proxtrace-picker-outside");
        std::fs::create_dir_all(base.join("ws")).unwrap();
        std::fs::create_dir_all(base.join("elsewhere")).unwrap();
        assert_eq!(relative_to(&base.join("elsewhere"), &base.join("ws")), None);
        // A path that climbs out with `..` is resolved before it is compared, so it cannot pretend to be inside.
        assert_eq!(relative_to(&base.join("ws").join("..").join("elsewhere"), &base.join("ws")), None);
    }

    #[test]
    fn a_path_that_is_not_there_is_not_a_grant_either() {
        let base = std::env::temp_dir().join("proxtrace-picker-missing");
        std::fs::create_dir_all(base.join("ws")).unwrap();
        assert_eq!(relative_to(&base.join("ws").join("gone"), &base.join("ws")), None);
    }

    #[test]
    fn asking_for_a_dialog_on_a_machine_that_has_none_returns_nothing_rather_than_panicking() {
        // This is the path every non-Windows build takes, and the path a Windows machine without PowerShell takes.
        let _ = available();
        if !cfg!(windows) {
            assert_eq!(pick(Ask::Folder), None);
            assert_eq!(pick(Ask::File), None);
        }
    }
}
