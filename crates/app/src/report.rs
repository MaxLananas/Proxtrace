//! A problem report you have to send yourself.
//!
//! There is no telemetry in this program and there is not going to be any, so "report a problem" cannot mean "the app
//! quietly tells somebody". It means the app writes down what a maintainer would need, leaves out everything that
//! could identify you, and tells you where to send it. Nothing leaves the machine unless you send it.
//!
//! What is left out is decided here rather than by a rule somebody has to remember:
//!
//! - no user name, no machine name, no folder names, no file names, no file contents
//! - no keys, no pairing codes, no session identifiers
//! - no command lines, because a command line is a path more often than not
//!
//! What is kept is the shape of the thing: the version, the platform, which settings are on, whether a helper and
//! which tools exist, how many records the log holds and what kinds they are. That is what makes a report useful, and
//! none of it says who you are.

use std::path::Path;

/// The place a report goes. One URL, written down once.
pub const ISSUES: &str = "https://github.com/goldggs/Proxtrace/issues/new";

/// The sentence that has to be true of every report this function returns, and is tested rather than asserted.
pub const PROMISE: &str =
    "this report holds no user name, machine name, folder name, file name, file contents, key, pairing code or session id.";

pub fn build(app_dir: &Path, note: &str) -> String {
    let mut out = String::new();
    out.push_str("proxtrace report\n");
    out.push_str("================\n\n");
    out.push_str(PROMISE);
    out.push_str("\n\n");

    out.push_str("[this program]\n");
    out.push_str(&format!("version: {}\n", env!("CARGO_PKG_VERSION")));
    out.push_str(&format!("build: {}\n", if crate::trust::is_development() { "development" } else { "release" }));
    out.push_str(&format!("os: {}\n", std::env::consts::OS));
    out.push_str(&format!("arch: {}\n", std::env::consts::ARCH));
    out.push_str(&format!(
        "key for downloads: {}\n",
        if crate::trust::release_key().is_some() { "carried" } else { "none, so installs and updates are not signed" }
    ));
    out.push('\n');

    out.push_str("[settings]\n");
    match crate::settings::load_settings(app_dir) {
        Ok(settings) => {
            out.push_str(&format!("privacy: {}\n", settings.privacy.as_str()));
            out.push_str(&format!("motion: {}\n", settings.motion));
            out.push_str(&format!("port: {}\n", if settings.port == 0 { "chosen by the system".to_string() } else { settings.port.to_string() }));
            // The path itself is not written down: whether one is set is the fact that matters.
            out.push_str(&format!("helper path saved: {}\n", settings.helper.is_some()));
        }
        // The message a failed read produces names the file, and the file is in a folder with a name in it.
        Err(_) => out.push_str("settings: could not be read\n"),
    }
    out.push('\n');

    out.push_str("[helper]\n");
    let installed = crate::install::dest(app_dir);
    match crate::install::read_record(app_dir) {
        Some(record) => {
            out.push_str(&format!("installed: {}\n", record.version));
            out.push_str(&format!("size: {} bytes\n", record.bytes));
        }
        None if installed.exists() => out.push_str("installed: a file is there with no record beside it\n"),
        None => out.push_str("installed: none\n"),
    }
    out.push('\n');

    out.push_str("[tools]\n");
    match crate::approval::load(app_dir) {
        Ok(list) if list.is_empty() => out.push_str("approved: none\n"),
        Ok(list) => {
            let names: Vec<String> = list.iter().map(|entry| entry.name.clone()).collect();
            out.push_str(&format!("approved: {}\n", names.join(", ")));
        }
        Err(_) => out.push_str("approved: the approval list could not be read\n"),
    }
    out.push('\n');

    out.push_str("[record]\n");
    // One record per folder, so the count is of all of them. The report does not say which folder is which: that is
    // the user's business, and a report is a thing people paste.
    let sessions: Vec<std::path::PathBuf> =
        crate::paths::session_dirs(app_dir).iter().map(|dir| dir.join("session.jsonl")).collect();
    let total: usize = sessions.iter().map(|path| count_lines(path)).sum();
    out.push_str(&format!("session records: {}\n", total));
    out.push_str(&format!("install records: {}\n", count_lines(&app_dir.join("audit").join("installs.jsonl"))));
    // Kinds and nothing else. A detail holds a path or the text of an operation, and both are the user's.
    let mut kinds: Vec<String> = Vec::new();
    for line in sessions.iter().flat_map(|path| read_lines(path)).rev().take(20) {
        if let Ok(record) = serde_json::from_str::<proxtrace_core::audit::Record>(&line) {
            if kinds.len() < 6 {
                kinds.push(record.kind);
            }
        }
    }
    if !kinds.is_empty() {
        out.push_str(&format!("recent kinds: {}\n", kinds.join(", ")));
    }
    out.push('\n');

    if !note.trim().is_empty() {
        out.push_str("[what went wrong]\n");
        out.push_str(note.trim());
        out.push_str("\n\n");
    }

    out.push_str("[where to send this]\n");
    out.push_str(ISSUES);
    out.push_str("\n");
    out
}

fn read_lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .map(|text| text.lines().map(|line| line.to_string()).collect())
        .unwrap_or_default()
}

fn count_lines(path: &Path) -> usize {
    read_lines(path).len()
}

/// The name a report gets by default: the version and a stamp, in the folder the person is standing in. Not the
/// Desktop, not a temporary folder, and nothing is ever overwritten.
pub fn default_path(dir: &Path, at_ms: u64) -> std::path::PathBuf {
    dir.join(format!("proxtrace-report-{}.txt", at_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_dir(name: &str) -> std::path::PathBuf {
        let base = std::env::temp_dir().join(format!("proxtrace-report-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("audit")).unwrap();
        base
    }

    #[test]
    fn a_report_says_what_it_does_not_contain() {
        let dir = a_dir("promise");
        let text = build(&dir, "");
        assert!(text.contains(PROMISE), "{}", text);
        assert!(text.contains(env!("CARGO_PKG_VERSION")), "{}", text);
    }

    #[test]
    fn paths_and_secrets_in_the_record_do_not_reach_the_report() {
        let dir = a_dir("quiet");
        // A record of the sort a real session writes: the kind is useful, the detail is the user's business.
        let hidden = r#"{"seq":0,"at_ms":1,"kind":"fs.write","detail":"C:\\Users\\someone\\secret-project\\main.rs 4021 bytes token=abc123456789012345678901234","prev":"","rec":"x"}"#;
        let session = dir.join("audit").join("0000000000000000");
        std::fs::create_dir_all(&session).unwrap();
        std::fs::write(session.join("session.jsonl"), format!("{}\n", hidden)).unwrap();
        let text = build(&dir, "");
        assert!(text.contains("fs.write"), "the kind should survive:\n{}", text);
        for secret in ["someone", "secret-project", "main.rs", "abc123456789"] {
            assert!(!text.contains(secret), "{} reached the report:\n{}", secret, text);
        }
    }

    #[test]
    fn the_users_own_words_are_kept_because_they_typed_them() {
        let dir = a_dir("note");
        let text = build(&dir, "the window came up garbled after the tunnel started");
        assert!(text.contains("the window came up garbled after the tunnel started"), "{}", text);
    }

    #[test]
    fn a_report_never_names_this_machine_or_this_account() {
        let dir = a_dir("identity");
        let text = build(&dir, "");
        // Length is the filter, not convenience: a user name of "user" or a host of "box" is a word in the report's own
        // prose, and a test that cannot tell those apart fails for a reason that has nothing to do with the report.
        // Every identifying fact long enough to be distinctive is checked.
        for fact in ["USERNAME", "USER", "COMPUTERNAME", "HOSTNAME", "LOGNAME"] {
            let Ok(value) = std::env::var(fact) else { continue };
            if value.len() >= 6 && value.chars().any(|c| c.is_ascii_alphanumeric()) {
                assert!(!text.to_lowercase().contains(&value.to_lowercase()), "{} from {} reached the report:\n{}", value, fact, text);
            }
        }
    }

    #[test]
    fn a_report_carries_no_path_when_the_person_typed_none() {
        let dir = a_dir("paths");
        // A real setting and a real record are put there first, so the report has something it could have leaked.
        std::fs::write(dir.join("settings.json"), br#"{"helper":"/home/someone/bin/cloudflared"}"#).unwrap();
        std::fs::create_dir_all(dir.join("helper")).unwrap();
        std::fs::write(dir.join("helper/cloudflared"), b"x").unwrap();
        let text = build(&dir, "");
        for line in text.lines() {
            // The one address in a report is the place it goes, and it is a fixed constant.
            if line.trim() == ISSUES {
                continue;
            }
            assert!(!line.contains('/') && !line.contains('\\'), "a path reached the report: {}", line);
        }
    }
}
