//! Putting the program on the list Windows uninstalls from, and taking everything back off again.
//!
//! Two commands, both of which say exactly what they touched.
//!
//! `register` adds one entry under the current user's `Uninstall` key, which is what puts "Proxtrace" in Settings →
//! Apps → Installed apps with a version, an icon and an uninstall button. It is not done on first run. A program that
//! writes itself into the system the first time it starts is the thing this project says it is not, and an entry
//! nobody asked for is not a feature.
//!
//! `uninstall` deletes the app's own folder — settings, the record, the helper, the approval list — and
//! then removes this program. The folders that were opened to agents are not touched, because they were never this
//! program's to delete: they are the user's folders, and the app only ever held a path to them.
//!
//! `reg.exe` rather than the registry API through FFI. It is a Windows system program, it is on every machine, and one
//! command with a described argument list can be read and tested; a hundred lines of unsafe cannot be tested here at
//! all.

use std::path::{Path, PathBuf};

/// Where the entry lives. The current user, because the program was never installed for anybody else.
#[cfg_attr(not(windows), allow(dead_code))]
pub const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Proxtrace";

/// The commands that put the entry there, each one an argument list.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn register_commands(exe: &Path, version: &str) -> Vec<Vec<String>> {
    let exe_text = exe.to_string_lossy().to_string();
    let folder = exe.parent().map(|parent| parent.to_string_lossy().to_string()).unwrap_or_default();
    let values: Vec<(&str, String)> = vec![
        ("DisplayName", "Proxtrace".to_string()),
        ("DisplayVersion", version.to_string()),
        ("Publisher", "Proxtrace".to_string()),
        ("InstallLocation", folder),
        ("DisplayIcon", exe_text.clone()),
        ("UninstallString", format!("\"{}\" uninstall", exe_text)),
        ("QuietUninstallString", format!("\"{}\" uninstall --yes", exe_text)),
        ("NoModify", "1".to_string()),
        ("NoRepair", "1".to_string()),
    ];
    values
        .into_iter()
        .map(|(name, value)| {
            vec![
                "add".to_string(),
                KEY.to_string(),
                "/v".to_string(),
                name.to_string(),
                "/t".to_string(),
                "REG_SZ".to_string(),
                "/d".to_string(),
                value,
                "/f".to_string(),
            ]
        })
        .collect()
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn unregister_commands() -> Vec<Vec<String>> {
    vec![vec!["delete".to_string(), KEY.to_string(), "/f".to_string()]]
}

/// Run one `reg` argument list. On anything that is not Windows there is nothing to register with, and saying so
/// plainly is better than a command that appears to succeed.
pub fn register(exe: &Path, version: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        for args in register_commands(exe, version) {
            let output = std::process::Command::new("reg")
                .args(&args)
                .output()
                .map_err(|e| format!("reg could not be run: {}", e))?;
            if !output.status.success() {
                let said = String::from_utf8_lossy(&output.stderr);
                return Err(format!("the entry could not be written: {}", said.trim()));
            }
        }
        println!("registered: Proxtrace appears in settings, apps, installed apps");
        println!("uninstalling from there runs this program's uninstall, which asks before it deletes anything.");
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (exe, version);
        Err("installed apps is a windows list. on this platform the program is a file, and uninstalling it means deleting it.".to_string())
    }
}

/// The version windows has written down for this program, if it has one.
///
/// The point is not to know the version; it is to know whether the entry points at the program that is running now. A
/// program that has been upgraded or moved leaves an entry with an uninstall string that leads nowhere, which is worse
/// than no entry at all: the list says "uninstall this" and then nothing happens.
pub fn registered_version() -> Option<String> {
    #[cfg(windows)]
    {
        let output = std::process::Command::new("reg")
            .args(["query", KEY, "/v", "DisplayVersion"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        // `reg query` prints a table: name, type, value, separated by runs of spaces.
        let line = text.lines().find(|line| line.contains("DisplayVersion"))?;
        let value = line.split("REG_SZ").nth(1)?.trim().to_string();
        Some(value)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Write the installed-apps entry if it is missing or describes an older program. Returns the line worth saying, or
/// nothing when there was nothing to do.
///
/// This is not the "register" command with a different name. That one is a person asking; this one is the program
/// making sure the answer to "how do I get rid of this" exists before anybody needs it. It writes one per-user key
/// with no elevation, and its only purpose is the uninstall that removes the program and this key with it.
pub fn ensure_registered(exe: &Path, version: &str) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    if registered_version().as_deref() == Some(version) {
        return None;
    }
    match register(exe, version) {
        Ok(()) => Some("it is in installed apps, so windows can uninstall it".to_string()),
        Err(reason) => Some(format!("the installed apps entry could not be written: {}", reason)),
    }
}

/// Take the entry back off, if it is there. A failure here is not fatal: the entry may never have been made.
pub fn unregister() -> bool {
    #[cfg(windows)]
    {
        for args in unregister_commands() {
            let done = std::process::Command::new("reg").args(&args).output();
            if !matches!(done, Ok(output) if output.status.success()) {
                return false;
            }
        }
        true
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Everything this program keeps, described for the question it asks before deleting. Returned rather than printed so a
/// test can read it.
pub fn will_delete(app_dir: &Path, exe: &Path) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    // Every configuration name this build and its predecessor used, including the json a migration kept: the question
    // asks what will go, so a file that is really there may not be left out of the list.
    for name in [
        "settings.yaml",
        "settings.json",
        "settings.json.migrated",
        "opened.yaml",
        "opened.json",
        "opened.json.migrated",
        "tools.json",
        "keys.json",
    ] {
        let path = app_dir.join(name);
        if let Ok(meta) = std::fs::metadata(&path) {
            out.push((name.to_string(), meta.len()));
        }
    }
    for (folder, label) in [
        ("audit", "the record of what happened"),
        ("helper", "the tunnel helper this app installed"),
        ("pins", "the pins it was told about"),
        ("workspaces", "the policy for each folder it opened"),
    ] {
        let path = app_dir.join(folder);
        if path.exists() {
            out.push((format!("{} ({})", folder, label), size_of(&path)));
        }
    }
    if exe.exists() {
        out.push((exe.display().to_string(), std::fs::metadata(exe).map(|m| m.len()).unwrap_or(0)));
    }
    out
}

fn size_of(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else { return 0 };
    let mut total = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        match std::fs::metadata(&path) {
            Ok(meta) if meta.is_dir() => total += size_of(&path),
            Ok(meta) => total += meta.len(),
            Err(_) => {}
        }
    }
    total
}

/// Delete the app's folder and then this program, in that order, so a failure deletes the least important thing last.
///
/// The program cannot delete itself while it is running on Windows, and pretending otherwise would leave a file the
/// person believes is gone. So it is renamed out of the way, and a detached shell removes it a moment later — the same
/// trick the updater uses for the previous version, for the same reason.
pub fn remove(app_dir: &Path, exe: &Path) -> Result<PathBuf, String> {
    // A program can live inside its own folder — that is what a zip unpacked into one place looks like — and then
    // deleting the folder deletes the program, which is the job done rather than a step missing.
    let inside = exe.starts_with(app_dir);

    #[cfg(unix)]
    {
        let _ = inside;
        if app_dir.exists() {
            std::fs::remove_dir_all(app_dir)
                .map_err(|e| format!("{} could not be deleted: {}", app_dir.display(), e))?;
        }
        if exe.exists() {
            std::fs::remove_file(exe).map_err(|e| format!("{} could not be deleted: {}", exe.display(), e))?;
        }
        Ok(exe.to_path_buf())
    }

    #[cfg(windows)]
    {
        // A running program cannot delete its own file, and a folder holding a locked file cannot be deleted either,
        // so the program is moved out of the way first: out of the folder entirely if it lives there.
        let aside = if inside {
            std::env::temp_dir().join(format!("proxtrace-gone-{}.exe", std::process::id()))
        } else {
            exe.with_extension("exe.gone")
        };
        std::fs::rename(exe, &aside)
            .map_err(|e| format!("{} could not be moved out of the way: {}", exe.display(), e))?;
        if app_dir.exists() {
            std::fs::remove_dir_all(app_dir)
                .map_err(|e| format!("{} could not be deleted: {}", app_dir.display(), e))?;
        }
        // Detached, because this program is about to exit and a child it waited for could not delete the file it was
        // running from.
        let _ = std::process::Command::new("cmd")
            .args(["/C", "timeout", "/t", "2", ">nul", "&", "del", "/f", "/q"])
            .arg(&aside)
            .spawn();
        Ok(aside)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uninstall_entry_points_at_this_program_and_says_which_version() {
        let exe = PathBuf::from(r"C:\Users\someone\bin\proxtrace.exe");
        let commands = register_commands(&exe, "1.1.0");
        let flat: Vec<String> = commands.iter().map(|args| args.join(" ")).collect();
        let all = flat.join("\n");
        assert!(all.contains(KEY), "{}", all);
        assert!(all.contains("DisplayVersion "), "{}", all);
        assert!(all.contains("1.1.0"), "{}", all);
        // The button in installed apps has to run something that knows how to undo the install.
        assert!(all.contains(r#""C:\Users\someone\bin\proxtrace.exe" uninstall"#), "{}", all);
        // And the quiet one, for anything that removes programs without a person watching.
        assert!(all.contains("uninstall --yes"), "{}", all);
        // Every command is a complete argument list, and none of them is a shell string.
        assert!(commands.iter().all(|args| args.iter().all(|arg| !arg.contains("&&"))));
    }

    #[test]
    fn what_uninstall_would_delete_is_listed_before_it_is_deleted() {
        let dir = std::env::temp_dir().join(format!("proxtrace-removal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("audit")).unwrap();
        std::fs::create_dir_all(dir.join("workspaces")).unwrap();
        std::fs::write(dir.join("settings.json"), b"{}").unwrap();
        std::fs::write(dir.join("audit/session.jsonl"), b"one\ntwo\n").unwrap();
        let exe = dir.join("proxtrace.exe");
        std::fs::write(&exe, b"pretend").unwrap();

        let listed = will_delete(&dir, &exe);
        let names: Vec<&str> = listed.iter().map(|(name, _)| name.as_str()).collect();
        assert!(names.contains(&"settings.json"), "{:?}", names);
        assert!(names.iter().any(|n| n.starts_with("audit")), "{:?}", names);
        assert!(names.iter().any(|n| n.starts_with("workspaces")), "{:?}", names);
        // The size is measured rather than guessed, so the number in the question is true.
        let audit = listed.iter().find(|(name, _)| name.starts_with("audit")).map(|(_, size)| *size).unwrap();
        assert_eq!(audit, 8);
    }
}
