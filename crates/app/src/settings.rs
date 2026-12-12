//! Two files: what this machine is set to, and what one folder is allowed.
//!
//! They are separate because they belong to different things. Settings belong to the machine: a port, a helper, a
//! privacy level, whether text moves. A workspace policy belongs to a folder, and follows it around: which
//! capabilities are allowed, which paths are kept out, which folders are lent to the agent. Deleting a workspace
//! does not change the settings, and changing the settings does not widen what a workspace allows.
//!
//! Both can be exported, and one file can carry both, because moving a working setup to another machine is how
//! anybody will actually use this. The import rules are the interesting part and they are all in [`import`]:
//!
//! - An unknown key rejects the whole file. A dropped restriction looks exactly like a kept one, so half a policy
//!   is not a policy.
//! - Machine bound values default to the value this machine already has: the port, the helper path, and every lent
//!   folder. A policy that silently borrowed somebody else's port is a bad afternoon.
//! - Everything that becomes less safe is listed separately from everything that merely changes, because the two
//!   deserve different amounts of attention and a single list is read as one kind of news.
//!
//! There are no secrets in either file, so an export is safe to share. That is a property worth having, and it is
//! kept by never putting a key anywhere near these types.

use std::path::{Path, PathBuf};

pub const SCHEMA: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Privacy {
    /// The log records what happened, in full.
    Full,
    /// Values that look like secrets are replaced before the line is written.
    Redacted,
}

impl Privacy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Privacy::Full => "full",
            Privacy::Redacted => "redacted",
        }
    }

    pub fn parse(text: &str) -> Result<Privacy, String> {
        match text.trim().to_lowercase().as_str() {
            "full" => Ok(Privacy::Full),
            "redacted" | "redact" => Ok(Privacy::Redacted),
            other => Err(format!("{} is not a privacy level. it takes full or redacted", other)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub port: u16,
    pub helper: Option<String>,
    pub privacy: Privacy,
    /// Whether text is allowed to move. Off is a choice a person is allowed to make once.
    pub motion: bool,
    pub tools: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { port: 0, helper: None, privacy: Privacy::Redacted, motion: true, tools: Vec::new() }
    }
}

/// What one folder is allowed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspacePolicy {
    /// Capability names this folder allows. Anything absent is denied, so an empty list is a read-only folder with
    /// nothing allowed at all.
    pub allow: Vec<String>,
    /// Patterns kept out of reach, relative to the folder unless written with a separator.
    pub ignore: Vec<String>,
    /// Folders outside the workspace lent to the agent for this session. Absolute paths, confirmed by a human.
    pub lend: Vec<String>,
}

impl WorkspacePolicy {
    /// The first session: read, and write, because an agent that cannot write cannot be tested by the person who
    /// opened the folder. Nothing else is on.
    pub fn first_session() -> Self {
        WorkspacePolicy { allow: vec!["read".to_string(), "write".to_string()], ignore: Vec::new(), lend: Vec::new() }
    }

    pub fn allows(&self, capability: &str) -> bool {
        self.allow.iter().any(|held| held == capability)
    }

    /// Turn one capability on or off, keeping the list in a stable order so two exports of the same policy match.
    pub fn set(&mut self, capability: &str, on: bool) {
        let capability = capability.trim().to_lowercase();
        self.allow.retain(|held| held != &capability);
        if on {
            self.allow.push(capability);
            self.allow.sort();
        }
    }

    /// The policy the kernel runs on. Only the capabilities this build actually enforces are mapped, and anything
    /// the app does not enforce is not offered, because a policy entry that does nothing is a promise with nothing
    /// behind it.
    pub fn to_kernel(&self) -> proxtrace_core::policy::Policy {
        let mut policy = proxtrace_core::policy::Policy::deny_all();
        for (name, cap) in ENFORCED {
            if self.allows(name) {
                policy = policy.allowing(cap);
            }
        }
        policy
    }
}

/// The capabilities this build can actually refuse or allow. A person editing a policy sees exactly these.
pub const ENFORCED: [(&str, proxtrace_core::policy::Cap); 5] = [
    ("read", proxtrace_core::policy::Cap::Read),
    ("write", proxtrace_core::policy::Cap::Write),
    ("delete", proxtrace_core::policy::Cap::Delete),
    // `lend` was enforced by the kernel from the moment lending existed, and this list did not carry it, so the row on
    // the Policy tab was saved to the file and then dropped on the way to the kernel: a lent folder stayed unreadable
    // however many times a person turned it on. Found while building the next row, and the test below is the reason it
    // cannot happen again.
    ("lend", proxtrace_core::policy::Cap::Lend),
    ("env", proxtrace_core::policy::Cap::Env),
];

/// Whether this machine has been set up before. Used for one thing: the first run says what the app is.
pub fn exists(app_dir: &Path) -> bool {
    settings_path(app_dir).exists()
}

pub fn settings_path(app_dir: &Path) -> PathBuf {
    app_dir.join("settings.json")
}

/// Where one folder's policy lives. The name is derived from the folder's own path, so two folders never share a
/// policy and a policy never has to name the folder it belongs to.
pub fn policy_path(app_dir: &Path, workspace: &str) -> PathBuf {
    let name = proxtrace_tunnel::verify::hash(workspace.as_bytes());
    app_dir.join("workspaces").join(&name[..16]).join("policy.json")
}

pub fn load_settings(app_dir: &Path) -> Result<Settings, String> {
    let path = settings_path(app_dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(e) => return Err(format!("{} cannot be read: {}", path.display(), e)),
    };
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{} is not readable: {}", path.display(), e))?;
    check_keys(&value, &["schema", "port", "helper", "privacy", "motion", "tools"], "settings")?;
    if value.get("schema").and_then(|v| v.as_u64()).unwrap_or(0) != SCHEMA as u64 {
        return Err(format!("{} is a version this build does not read", path.display()));
    }
    let mut settings = Settings::default();
    if let Some(port) = value.get("port").and_then(|v| v.as_u64()) {
        settings.port = port as u16;
    }
    settings.helper = value.get("helper").and_then(|v| v.as_str()).map(|v| v.to_string());
    if let Some(privacy) = value.get("privacy").and_then(|v| v.as_str()) {
        settings.privacy = Privacy::parse(privacy)?;
    }
    if let Some(motion) = value.get("motion").and_then(|v| v.as_bool()) {
        settings.motion = motion;
    }
    if let Some(tools) = value.get("tools").and_then(|v| v.as_array()) {
        settings.tools = tools.iter().filter_map(|t| t.as_str()).map(|t| t.to_string()).collect();
    }
    Ok(settings)
}

pub fn save_settings(app_dir: &Path, settings: &Settings) -> Result<(), String> {
    let value = serde_json::json!({
        "schema": SCHEMA,
        "port": settings.port,
        "helper": settings.helper,
        "privacy": settings.privacy.as_str(),
        "motion": settings.motion,
        "tools": settings.tools,
    });
    write_json(&settings_path(app_dir), &value)
}

pub fn load_policy(app_dir: &Path, workspace: &str) -> Result<Option<WorkspacePolicy>, String> {
    let path = policy_path(app_dir, workspace);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{} cannot be read: {}", path.display(), e)),
    };
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{} is not readable: {}", path.display(), e))?;
    check_keys(&value, &["schema", "workspace", "allow", "ignore", "lend"], "policy")?;
    if value.get("schema").and_then(|v| v.as_u64()).unwrap_or(0) != SCHEMA as u64 {
        return Err(format!("{} is a version this build does not read", path.display()));
    }
    Ok(Some(policy_from_value(&value)?))
}

pub fn save_policy(app_dir: &Path, workspace: &str, policy: &WorkspacePolicy) -> Result<(), String> {
    let value = serde_json::json!({
        "schema": SCHEMA,
        "workspace": workspace,
        "allow": policy.allow,
        "ignore": policy.ignore,
        "lend": policy.lend,
    });
    write_json(&policy_path(app_dir, workspace), &value)
}

fn policy_from_value(value: &serde_json::Value) -> Result<WorkspacePolicy, String> {
    let list = |name: &str| -> Result<Vec<String>, String> {
        match value.get(name) {
            None => Ok(Vec::new()),
            Some(serde_json::Value::Array(items)) => Ok(items
                .iter()
                .filter_map(|item| item.as_str())
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
                .collect()),
            Some(_) => Err(format!("{} should be a list of names", name)),
        }
    };
    Ok(WorkspacePolicy { allow: list("allow")?, ignore: list("ignore")?, lend: list("lend")? })
}

fn write_json(path: &Path, value: &serde_json::Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("could not create {}: {}", parent.display(), e))?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| format!("could not write {}: {}", path.display(), e))?;
    std::fs::write(path, text).map_err(|e| format!("could not write {}: {}", path.display(), e))
}

/// An unknown key is a refusal, not a shrug. The file was written by something that knows more than this build, and
/// guessing which half to keep is how a restriction disappears.
fn check_keys(value: &serde_json::Value, known: &[&str], what: &str) -> Result<(), String> {
    let object = value.as_object().ok_or_else(|| format!("this {} file is not an object", what))?;
    for key in object.keys() {
        if !known.contains(&key.as_str()) {
            return Err(format!("{} is not a key this build knows, so none of the file was applied", key));
        }
    }
    Ok(())
}

/// One document, either scope or both.
pub fn export(settings: &Settings, policy: Option<&WorkspacePolicy>) -> String {
    let mut value = serde_json::json!({
        "schema": SCHEMA,
        "scope": if policy.is_some() { "both" } else { "settings" },
        "settings": {
            "port": settings.port,
            "helper": settings.helper,
            "privacy": settings.privacy.as_str(),
            "motion": settings.motion,
            "tools": settings.tools,
        },
    });
    if let Some(policy) = policy {
        value["policy"] = serde_json::json!({
            "allow": policy.allow,
            "ignore": policy.ignore,
            "lend": policy.lend,
        });
    }
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub settings: Option<Settings>,
    /// The policy, with machine bound values replaced by the ones this machine has.
    pub policy: Option<WorkspacePolicy>,
    /// Values that were in the file and were not taken, with the reason.
    pub kept_mine: Vec<String>,
    /// Changes that make the session less safe. Listed apart, because these are the ones worth reading twice.
    pub less_safe: Vec<String>,
}

/// Apply a document, without writing anything. The caller decides whether the report is acceptable.
pub fn import(
    text: &str,
    current: &Settings,
    current_policy: Option<&WorkspacePolicy>,
) -> Result<Imported, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("this file is not readable: {}", e))?;
    check_keys(&value, &["schema", "scope", "app_version", "settings", "policy"], "import")?;
    if value.get("schema").and_then(|v| v.as_u64()).unwrap_or(0) != SCHEMA as u64 {
        return Err(format!(
            "this file is version {}, and this build reads version {}. a newer file is refused rather than half read.",
            value.get("schema").and_then(|v| v.as_u64()).unwrap_or(0),
            SCHEMA
        ));
    }

    let mut report = Imported::default();

    if let Some(settings) = value.get("settings") {
        check_keys(settings, &["port", "helper", "privacy", "motion", "tools"], "settings")?;
        let mut applied = Settings::default();
        applied.port = current.port;
        applied.helper = current.helper.clone();
        if settings.get("port").and_then(|v| v.as_u64()).map(|p| p as u16) != Some(current.port) {
            report.kept_mine.push("port: this machine listens on its own port".to_string());
        }
        if settings.get("helper").and_then(|v| v.as_str()).map(|h| h.to_string()) != current.helper {
            report.kept_mine.push("helper: this machine runs its own helper, or none".to_string());
        }
        if let Some(privacy) = settings.get("privacy").and_then(|v| v.as_str()) {
            applied.privacy = Privacy::parse(privacy)?;
            if applied.privacy == Privacy::Full && current.privacy == Privacy::Redacted {
                report.less_safe.push("privacy: the log would record values that look like secrets in full".to_string());
            }
        }
        if let Some(motion) = settings.get("motion").and_then(|v| v.as_bool()) {
            applied.motion = motion;
        }
        if let Some(tools) = settings.get("tools").and_then(|v| v.as_array()) {
            applied.tools = tools.iter().filter_map(|t| t.as_str()).map(|t| t.to_string()).collect();
        }
        report.settings = Some(applied);
    }

    if let Some(policy) = value.get("policy") {
        check_keys(policy, &["allow", "ignore", "lend"], "policy")?;
        let imported = policy_from_value(policy)?;
        let before = current_policy.cloned().unwrap_or_default();

        for capability in &imported.allow {
            if !before.allows(capability) {
                report.less_safe.push(format!("policy: {} would be allowed where it was not", capability));
            }
        }
        for pattern in &before.ignore {
            if !imported.ignore.contains(pattern) {
                report.less_safe.push(format!("policy: {} would no longer be kept out", pattern));
            }
        }
        if !imported.lend.is_empty() {
            report.kept_mine.push(format!(
                "lend: {} folder(s) were in the file and are not lent until you name them here",
                imported.lend.len()
            ));
        }
        report.policy = Some(WorkspacePolicy {
            allow: imported.allow,
            ignore: imported.ignore,
            // Lent folders are paths on a machine. A path from another machine is not a folder on this one.
            lend: before.lend,
        });
    }

    if report.settings.is_none() && report.policy.is_none() {
        return Err("this file has neither settings nor a policy in it".to_string());
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proxtrace-settings-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn every_row_the_window_shows_that_this_build_enforces_reaches_the_kernel() {
        // The bug this exists for: `lend` was on the Policy tab, was saved to the file, and was dropped by `to_kernel`,
        // so the row could be switched on all day and the kernel never heard about it.
        for (name, cap) in ENFORCED {
            let mut policy = WorkspacePolicy::first_session();
            policy.set(name, true);
            let kernel = policy.to_kernel();
            assert_eq!(
                kernel.decide(cap),
                proxtrace_core::policy::Decision::Allow,
                "{} is enforced by the kernel but never reaches it",
                name
            );
            // And turning it off again really turns it off, rather than leaving the last value behind.
            policy.set(name, false);
            assert!(!policy.to_kernel().decide(cap).is_allow(), "{} could not be turned off", name);
        }
        // Every enforced name is also a capability the window lists, so a row cannot exist in only one of the two.
        for (name, cap) in ENFORCED {
            assert!(proxtrace_core::policy::Cap::all().contains(&cap), "{} is not a row on the Policy tab", name);
            assert_eq!(name, cap.as_str());
        }
    }

    #[test]
    fn defaults_are_safe_and_say_so() {
        let settings = Settings::default();
        assert_eq!(settings.privacy, Privacy::Redacted);
        assert_eq!(settings.port, 0);
        assert!(settings.motion);
    }

    #[test]
    fn settings_round_trip_through_a_file() {
        let dir = scratch("settings");
        let settings = Settings {
            port: 4321,
            helper: Some("C:\\tools\\cloudflared.exe".to_string()),
            privacy: Privacy::Full,
            motion: false,
            tools: vec!["px-find".to_string()],
        };
        save_settings(&dir, &settings).unwrap();
        assert_eq!(load_settings(&dir).unwrap(), settings);
    }

    #[test]
    fn a_missing_file_is_the_defaults_rather_than_an_error() {
        let dir = scratch("missing");
        assert_eq!(load_settings(&dir).unwrap(), Settings::default());
        assert_eq!(load_policy(&dir, "/some/workspace").unwrap(), None);
    }

    #[test]
    fn an_unknown_key_in_a_settings_file_is_refused_rather_than_ignored() {
        let dir = scratch("unknown");
        std::fs::write(settings_path(&dir), r#"{"schema":1,"port":1,"allow_everything":true}"#).unwrap();
        let error = load_settings(&dir).unwrap_err();
        assert!(error.contains("allow_everything"), "{}", error);
    }

    #[test]
    fn two_folders_do_not_share_a_policy() {
        let dir = scratch("paths");
        assert_ne!(policy_path(&dir, "/one"), policy_path(&dir, "/two"));
        assert_eq!(policy_path(&dir, "/one"), policy_path(&dir, "/one"));
    }

    #[test]
    fn a_policy_round_trips_and_maps_only_what_is_enforced() {
        let dir = scratch("policy");
        let mut policy = WorkspacePolicy::first_session();
        policy.ignore = vec![".git".to_string()];
        policy.set("delete", true);
        save_policy(&dir, "/ws", &policy).unwrap();
        let loaded = load_policy(&dir, "/ws").unwrap().unwrap();
        assert_eq!(loaded, policy);

        let kernel = loaded.to_kernel();
        use proxtrace_core::policy::Cap;
        assert!(kernel.decide(Cap::Read).is_allow());
        assert!(kernel.decide(Cap::Write).is_allow());
        assert!(kernel.decide(Cap::Delete).is_allow());
        // A capability this build does not enforce is never granted by a policy file.
        assert!(!kernel.decide(Cap::Exec).is_allow());
        assert!(!kernel.decide(Cap::Spawn).is_allow());
    }

    #[test]
    fn turning_a_capability_off_and_on_again_leaves_a_stable_list() {
        let mut policy = WorkspacePolicy::first_session();
        policy.set("read", false);
        assert!(!policy.allows("read"));
        policy.set("read", true);
        assert_eq!(policy.allow, vec!["read".to_string(), "write".to_string()]);
    }

    #[test]
    fn export_then_import_then_export_is_identical() {
        let settings = Settings { port: 0, helper: None, privacy: Privacy::Redacted, motion: true, tools: vec![] };
        let policy = WorkspacePolicy::first_session();
        let first = export(&settings, Some(&policy));
        let report = import(&first, &settings, Some(&policy)).unwrap();
        let second = export(&report.settings.unwrap(), report.policy.as_ref());
        assert_eq!(first, second, "a round trip lost something");
    }

    #[test]
    fn importing_somebody_elses_port_and_helper_keeps_yours_and_says_so() {
        let mine = Settings { port: 1111, helper: Some("C:\\mine\\cloudflared.exe".to_string()), ..Settings::default() };
        let theirs = Settings { port: 2222, helper: Some("C:\\theirs\\cloudflared.exe".to_string()), ..Settings::default() };
        let text = export(&theirs, None);
        let report = import(&text, &mine, None).unwrap();
        assert_eq!(report.settings.unwrap().port, 1111);
        assert!(report.kept_mine.iter().any(|line| line.starts_with("port")), "{:?}", report.kept_mine);
    }

    #[test]
    fn importing_a_wider_policy_is_reported_as_less_safe_not_merely_changed() {
        let mine = WorkspacePolicy::first_session();
        let mut theirs = WorkspacePolicy::first_session();
        theirs.set("delete", true);
        theirs.ignore = vec!["secrets".to_string()];
        let text = export(&Settings::default(), Some(&theirs));
        let report = import(&text, &Settings::default(), Some(&mine)).unwrap();
        assert!(report.less_safe.iter().any(|line| line.contains("delete")), "{:?}", report.less_safe);
    }

    #[test]
    fn dropping_an_ignore_pattern_is_reported_as_less_safe() {
        let mut mine = WorkspacePolicy::first_session();
        mine.ignore = vec!["secrets".to_string()];
        let theirs = WorkspacePolicy::first_session();
        let text = export(&Settings::default(), Some(&theirs));
        let report = import(&text, &Settings::default(), Some(&mine)).unwrap();
        assert!(report.less_safe.iter().any(|line| line.contains("secrets")), "{:?}", report.less_safe);
    }

    #[test]
    fn a_lent_folder_from_another_machine_is_not_lent_here() {
        let mut mine = WorkspacePolicy::first_session();
        mine.lend = vec!["C:\\mine\\shared".to_string()];
        let mut theirs = WorkspacePolicy::first_session();
        theirs.lend = vec!["D:\\their\\shared".to_string(), "E:\\elsewhere".to_string()];
        let text = export(&Settings::default(), Some(&theirs));
        let report = import(&text, &Settings::default(), Some(&mine)).unwrap();
        assert_eq!(report.policy.unwrap().lend, vec!["C:\\mine\\shared".to_string()]);
        assert!(report.kept_mine.iter().any(|line| line.starts_with("lend")), "{:?}", report.kept_mine);
    }

    #[test]
    fn an_unknown_key_anywhere_in_the_file_stops_the_whole_file() {
        let text = r#"{"schema":1,"scope":"both","settings":{"privacy":"full"},"policy":{"allow":["read"],"surprise":true}}"#;
        let error = import(text, &Settings::default(), None).unwrap_err();
        assert!(error.contains("surprise"), "{}", error);
    }

    #[test]
    fn a_newer_file_is_refused_rather_than_half_read() {
        let text = r#"{"schema":9,"scope":"settings","settings":{"privacy":"full"}}"#;
        let error = import(text, &Settings::default(), None).unwrap_err();
        assert!(error.contains("refused"), "{}", error);
    }

    #[test]
    fn a_privacy_level_this_build_does_not_know_is_refused() {
        assert!(Privacy::parse("paranoid").is_err());
        assert_eq!(Privacy::parse("Full").unwrap(), Privacy::Full);
    }
}
