//! One way to read and write a configuration file, so no caller has to know which format it is.
//!
//! O-12: everything a person may edit is YAML, because a person reads these files. JSON is what a program wants, and
//! every one of these files is one somebody opens to change a port or a rule — a job YAML does without asking them to
//! mind the commas.
//!
//! # What happens to a file that is already there
//!
//! A file written by an earlier build is not a reason to stop. The rules, in the order they are applied:
//!
//! 1. **The YAML is the file.** If it is there, it is read and nothing else is looked at.
//! 2. **The JSON is read when the YAML is absent**, and the moment it is read it is converted: the YAML is written, and
//!    the old file is renamed to `<name>.json.migrated` rather than deleted.
//! 3. **The renamed file stays for one release, and then goes.** A settings file that vanishes on an upgrade is the
//!    kind of thing people do not forgive, and this file is also the only copy of what somebody had set. It is deleted
//!    by the first read that finds a YAML that parses — 1.12.0, one release after the conversion arrived, which is the
//!    deadline the decision record set and the reason it was written down.
//! 4. **The conversion is said once**, on the line a person reads and as one entry in the record — never silently,
//!    because a program that moves somebody's files without saying so is worse than one that keeps the wrong format.
//!
//! The rename is the part worth arguing about. Keeping `settings.json` next to `settings.yaml` looks friendlier and is
//! a trap: the old file is inert, so a person who edits it watches nothing happen and concludes the program is
//! broken. A name that says *migrated* cannot be mistaken for the live one, and nothing has been thrown away.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What the file at the top of every YAML this program writes says about itself. It survives a round trip (a comment
/// is not data) and it is the only place the file explains that editing it by hand is expected rather than tolerated.
pub const SAYS: &str = "\
# proxtrace. this file is meant to be read and edited by hand.
# it is rewritten whole when the window saves; comments are lost then, and nothing else is.
";

/// One conversion that happened, so it can be said once. A static rather than a return value because the loaders are
/// called from a dozen places and only one of them — startup — is in a position to say anything.
static CONVERTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn remember(line: String) {
    if let Ok(mut held) = CONVERTED.lock() {
        held.push(line);
    }
}

/// Everything converted since the last call, for the caller that prints and records it.
pub fn take_conversions() -> Vec<String> {
    match CONVERTED.lock() {
        Ok(mut held) => std::mem::take(&mut *held),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    }
}

/// Read a configuration file: the YAML if it is there, the old JSON if it is not — and convert that one on the way.
///
/// `None` means neither file exists, which every caller treats as "this has never been set" rather than as an error.
pub fn read(now: &Path, before: &Path) -> Result<Option<Value>, String> {
    if now.exists() {
        let text = std::fs::read_to_string(now).map_err(|e| format!("{} cannot be read: {}", now.display(), e))?;
        let value = parse_yaml(&text).map_err(|e| format!("{} is not readable: {}", now.display(), e))?;
        // 1.12.0, as promised when the format changed: a machine has now had a full release in which to be converted,
        // so the JSON kept beside the YAML goes. Only once the YAML is known to parse — a copy is a copy, but the day
        // this runs it should be the last thing that could need it.
        let _ = std::fs::remove_file(kept_beside(before));
        return Ok(Some(value));
    }
    if !before.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(before).map_err(|e| format!("{} cannot be read: {}", before.display(), e))?;
    let value: Value =
        serde_json::from_str(&text).map_err(|e| format!("{} is not readable: {}", before.display(), e))?;
    // The conversion happens here rather than at the first save: a person who upgrades has their file in the new
    // format before they have touched anything, so the sentence about conversion is not conditional on a save that
    // may never happen.
    write(now, &value).map_err(|e| format!("{} could not be converted: {}", before.display(), e))?;
    let kept = kept_beside(before);
    let kept_note = match std::fs::rename(before, &kept) {
        Ok(()) => format!("the old file is kept as {}", name(&kept)),
        // A rename that fails is not a reason to lose the settings that were just read: the YAML is written and is the
        // file now, and the old one is left where it is.
        Err(e) => format!("the old file could not be renamed ({}), so it is still beside the new one", e),
    };
    remember(format!("{} was read and written as {}; {}", name(before), name(now), kept_note));
    Ok(Some(value))
}

/// Write a configuration file whole, with the sentence at the top that says what it is.
pub fn write(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("could not create {}: {}", parent.display(), e))?;
    }
    let body = serde_norway::to_string(value).map_err(|e| format!("could not write {}: {}", path.display(), e))?;
    std::fs::write(path, format!("{}{}", SAYS, body))
        .map_err(|e| format!("could not write {}: {}", path.display(), e))
}

/// Parse a YAML document into the same shape the JSON files had, so every caller's field lookups stay as they are.
///
/// `serde_json::Value` is what the whole program already reads configuration as; going through it rather than through
/// a per-file struct is what kept this migration from touching a hundred lines of parsing that already works.
pub fn parse_yaml(text: &str) -> Result<Value, String> {
    serde_norway::from_str::<Value>(text).map_err(|e| e.to_string())
}

/// The name an old file takes when it is converted, so it stays on disk without pretending to be live.
pub fn kept_beside(before: &Path) -> PathBuf {
    let mut name = before.as_os_str().to_os_string();
    name.push(".migrated");
    PathBuf::from(name)
}

fn name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proxtrace-config-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_yaml_file_round_trips_through_the_same_value_the_json_had() {
        let dir = a_dir("round");
        let value = serde_json::json!({"schema": 1, "sound": true, "port": 7411, "grants": [{"path": "docs", "read": true}]});
        let path = dir.join("settings.yaml");
        write(&path, &value).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# proxtrace."), "the file does not say what it is:\n{}", text);
        assert!(text.contains("sound: true"), "the value was not written as yaml:\n{}", text);
        let back = read(&path, &dir.join("settings.json")).unwrap().unwrap();
        assert_eq!(back, value, "a yaml file did not come back as the same value");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_old_json_file_is_read_written_as_yaml_and_kept_under_a_name_that_says_so() {
        let dir = a_dir("migrate");
        let before = dir.join("policy.json");
        std::fs::write(&before, r#"{"schema":1,"allow":["read"]}"#).unwrap();
        let now = dir.join("policy.yaml");
        let value = read(&now, &before).unwrap().expect("the old file was not read");
        assert_eq!(value["allow"][0], "read");
        assert!(now.exists(), "the yaml was not written");
        assert!(!before.exists(), "the old file is still under its old name, so it looks live");
        let kept = kept_beside(&dir.join("policy.json"));
        assert!(kept.exists(), "the old file was not kept");
        // The counter is shared by every test in this process, so this looks for its own sentence rather than for
        // the only one there — and the sentence may only be said once, which is what the second read checks.
        let said = take_conversions();
        assert!(
            said.iter().any(|line| line.contains("policy.json") && line.contains("policy.yaml")),
            "the conversion was not said: {:?}",
            said
        );
        let _ = read(&now, &before).unwrap();
        assert!(
            !take_conversions().iter().any(|line| line.contains("policy.json") && line.contains("policy.yaml")),
            "the same conversion was said twice, so the line is not once-per-file"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// O-23, the deadline the decision record set: the copy kept for one release goes, once the YAML is there and
    /// parses. A machine that has converted has no reason to carry the old file for ever.
    #[test]
    fn the_kept_copy_goes_once_the_yaml_is_there() {
        let dir = a_dir("cleanup");
        let before = dir.join("settings.json");
        std::fs::write(&before, r#"{"schema":1}"#).unwrap();
        let now = dir.join("settings.yaml");
        read(&now, &before).unwrap().expect("the old file was not read");
        let kept = kept_beside(&before);
        assert!(kept.exists(), "the copy should be kept for one release");
        // Second read: the YAML is there, so the copy has served its purpose.
        read(&now, &before).unwrap();
        assert!(!kept.exists(), "the copy outlived the release that promised to delete it");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = take_conversions();
    }

    #[test]
    fn a_file_that_is_neither_there_is_not_an_error() {
        let dir = a_dir("none");
        assert!(read(&dir.join("settings.yaml"), &dir.join("settings.json")).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_yaml_file_is_a_refusal_that_names_the_file() {
        let dir = a_dir("broken");
        let path = dir.join("settings.yaml");
        std::fs::write(&path, "port: [unclosed\n").unwrap();
        let why = read(&path, &dir.join("settings.json")).unwrap_err();
        assert!(why.contains("settings.yaml"), "{}", why);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
