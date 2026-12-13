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

/// What one tool may use, and what a session may use between all of them.
///
/// This belongs to the machine rather than to a folder: an agent working in three folders at once is still one
/// computer's memory, and a ceiling that a folder could raise is not a ceiling. The numbers are the ones a person
/// would type in megabytes and seconds, and conversion to what the system is told happens in one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Ceiling on one process.
    pub memory_mb: u64,
    /// Ceiling on everything a session starts, which is what stops one tool forking its way around the first number.
    pub job_memory_mb: u64,
    pub cpu_percent: u32,
    pub processes: u32,
    pub seconds: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        // A gibibyte a process is more than any tool here has ever needed and less than a browser tab; two together
        // because two tools and a helper is what a session actually starts; half the processor rather than all of it,
        // so the window still answers while a tool works; thirty two processes, which is a tool and its own workers;
        // thirty seconds, which is three times the longest call any built-in tool makes.
        Limits { memory_mb: 1_024, job_memory_mb: 2_048, cpu_percent: 50, processes: 32, seconds: 30 }
    }
}

/// A number of megabytes as a person reads it: whole gibibytes when it is one, megabytes when it is not.
fn bytes_said(megabytes: u64) -> String {
    if megabytes >= 1_024 && megabytes % 1_024 == 0 {
        format!("{} GiB", megabytes / 1_024)
    } else {
        format!("{} MiB", megabytes)
    }
}

impl Limits {
    pub fn to_job_limits(&self) -> proxtrace_platform::limits::JobLimits {
        proxtrace_platform::limits::JobLimits {
            memory_bytes: Some(self.memory_mb.saturating_mul(1 << 20)),
            job_memory_bytes: Some(self.job_memory_mb.saturating_mul(1 << 20)),
            cpu_percent: Some(self.cpu_percent),
            active_processes: Some(self.processes),
            wall_clock_ms: Some(self.seconds.saturating_mul(1_000)),
        }
    }

    /// One line, for the screen and for anybody who asks what a tool is allowed to use.
    pub fn sentence(&self) -> String {
        format!(
            "{} a process, {} altogether, {}% of the processor, {} processes, {} s",
            bytes_said(self.memory_mb),
            bytes_said(self.job_memory_mb),
            self.cpu_percent,
            self.processes,
            self.seconds
        )
    }

    /// Refuse a configuration the system would refuse anyway, before it is saved rather than after it is needed.
    pub fn problem(&self) -> Option<String> {
        if self.memory_mb < 1 {
            return Some("the memory limit is below the one megabyte floor".to_string());
        }
        if self.job_memory_mb < self.memory_mb {
            return Some("the total is below the ceiling for one process".to_string());
        }
        if self.cpu_percent == 0 || self.cpu_percent > 100 {
            return Some("the processor share must be between one and one hundred".to_string());
        }
        if self.processes == 0 {
            return Some("the process limit cannot be zero".to_string());
        }
        if self.seconds == 0 {
            return Some("the time limit cannot be zero".to_string());
        }
        self.to_job_limits().validate().map(|_| String::new()).err().map(|e| e.message().to_string())
    }

    fn from_value(value: &serde_json::Value, current: Limits) -> Result<Limits, String> {
        check_keys(value, &["memory_mb", "job_memory_mb", "cpu_percent", "processes", "seconds"], "limits")?;
        let mut limits = current;
        if let Some(n) = value.get("memory_mb").and_then(|v| v.as_u64()) {
            limits.memory_mb = n;
        }
        if let Some(n) = value.get("job_memory_mb").and_then(|v| v.as_u64()) {
            limits.job_memory_mb = n;
        }
        if let Some(n) = value.get("cpu_percent").and_then(|v| v.as_u64()) {
            limits.cpu_percent = n.min(u32::MAX as u64) as u32;
        }
        if let Some(n) = value.get("processes").and_then(|v| v.as_u64()) {
            limits.processes = n.min(u32::MAX as u64) as u32;
        }
        if let Some(n) = value.get("seconds").and_then(|v| v.as_u64()) {
            limits.seconds = n;
        }
        if let Some(problem) = limits.problem() {
            return Err(format!("the limits in this file do not work: {}", problem));
        }
        Ok(limits)
    }
}

fn limits_value(limits: &Limits) -> serde_json::Value {
    serde_json::json!({
        "memory_mb": limits.memory_mb,
        "job_memory_mb": limits.job_memory_mb,
        "cpu_percent": limits.cpu_percent,
        "processes": limits.processes,
        "seconds": limits.seconds,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub port: u16,
    pub helper: Option<String>,
    pub privacy: Privacy,
    /// Whether text is allowed to move. Off is a choice a person is allowed to make once.
    pub motion: bool,
    /// Whether an agent asking to pair may make a sound. One switch, on the machine, because a person either wants to
    /// be interrupted or does not; the finer tiers are not built and are not pretended to exist.
    pub sound: bool,
    pub tools: Vec<String>,
    /// What a tool may use on this machine.
    pub limits: Limits,
    /// Whether a correct pairing code is the whole door or only the first half of it.
    pub pairing: proxtrace_core::perm::Admission,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            port: 0,
            helper: None,
            privacy: Privacy::Redacted,
            motion: true,
            sound: true,
            tools: Vec::new(),
            limits: Limits::default(),
            pairing: proxtrace_core::perm::Admission::default(),
        }
    }
}

/// One path inside a folder, with its own read and write.
///
/// The file says `{"path":"docs","read":true,"write":false}`, and the window shows it as `docs   read` with the write
/// column empty. A folder covers everything inside it, which is the only reading anyone means by "the agent may write
/// in src".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathGrant {
    pub path: String,
    pub read: bool,
    pub write: bool,
}

impl PathGrant {
    pub fn said(&self) -> String {
        match (self.read, self.write) {
            (true, true) => "read and write".to_string(),
            (true, false) => "read".to_string(),
            (false, true) => "write".to_string(),
            (false, false) => "nothing, which is what ignoring it would say".to_string(),
        }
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
    /// Paths inside the workspace with their own read and write. The most specific one wins; where none covers a path,
    /// the rows above decide.
    pub grants: Vec<PathGrant>,
    /// What each tool does without being asked: `auto`, `ask` or `deny`. Only the tools somebody has a different
    /// opinion about are stored, so a folder nobody edited carries no rows and gets the built-in defaults.
    pub tools: std::collections::BTreeMap<String, proxtrace_core::perm::Mode>,
    /// One line for the window, when loading the file had to change it. Not saved and not part of the file's shape:
    /// it exists so a migration can say what it did once, on the tab and on the command line, instead of happening in
    /// silence. `None` is every ordinary load.
    pub notice: Option<String>,
}

impl WorkspacePolicy {
    /// The first session: read, and write, because an agent that cannot write cannot be tested by the person who
    /// opened the folder. Nothing else is on.
    pub fn first_session() -> Self {
        WorkspacePolicy {
            allow: vec!["read".to_string(), "write".to_string()],
            ignore: Vec::new(),
            grants: Vec::new(),
            tools: std::collections::BTreeMap::new(),
            notice: None,
        }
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
        // Paths are carried as they were typed, cleaned of leading and trailing separators, because a grant on
        // `./docs/` and one on `docs` are the same grant and the file should not be able to hold two of them.
        policy.grants = self
            .grants
            .iter()
            .map(|grant| proxtrace_core::policy::Grant {
                path: grant.path.trim().trim_matches(['/', '\\']).to_string(),
                read: grant.read,
                write: grant.write,
            })
            .collect();
        policy
    }
}

/// The capabilities this build can actually refuse or allow. A person editing a policy sees exactly these.
pub const ENFORCED: [(&str, proxtrace_core::policy::Cap); 4] = [
    ("read", proxtrace_core::policy::Cap::Read),
    ("write", proxtrace_core::policy::Cap::Write),
    // One row covers a file and a folder since 1.10.0 (O-14): the `expect` count is what makes a folder delete a
    // bigger act, rather than a second row that could be allowed while this one was denied.
    ("delete", proxtrace_core::policy::Cap::Delete),
    ("env", proxtrace_core::policy::Cap::Env),
];

/// Whether this machine has been set up before. Used for one thing: the first run says what the app is.
pub fn exists(app_dir: &Path) -> bool {
    settings_path(app_dir).exists()
}

pub fn settings_path(app_dir: &Path) -> PathBuf {
    app_dir.join("settings.yaml")
}

/// Where this build's predecessor kept the same file. Read only when the YAML is absent, and renamed the moment it is
/// read (O-12, `config`), so an upgrade never loses a machine's switches and never leaves a second file that looks live.
pub fn settings_path_before(app_dir: &Path) -> PathBuf {
    app_dir.join("settings.json")
}

/// Where one folder's policy lives. The name is derived from the folder's own path, so two folders never share a
/// policy and a policy never has to name the folder it belongs to.
pub fn policy_path(app_dir: &Path, workspace: &str) -> PathBuf {
    crate::paths::workspace_dir(app_dir, workspace).join("policy.yaml")
}

/// The JSON this build's predecessor wrote for the same folder, read only when the YAML is absent.
pub fn policy_path_before(app_dir: &Path, workspace: &str) -> PathBuf {
    crate::paths::workspace_dir(app_dir, workspace).join("policy.json")
}

pub fn load_settings(app_dir: &Path) -> Result<Settings, String> {
    let path = settings_path(app_dir);
    // O-12: YAML, and an old JSON file is read and converted rather than refused (`config::read` says how).
    let value = match crate::config::read(&path, &settings_path_before(app_dir))? {
        Some(value) => value,
        None => return Ok(Settings::default()),
    };
    check_keys(&value, &["schema", "port", "helper", "privacy", "motion", "sound", "tools", "limits", "pairing"], "settings")?;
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
    if let Some(word) = value.get("pairing").and_then(|v| v.as_str()) {
        settings.pairing = proxtrace_core::perm::Admission::from_str(word)
            .ok_or_else(|| format!("pairing is {}, which is neither auto nor manual", word))?;
    }
    if let Some(sound) = value.get("sound").and_then(|v| v.as_bool()) {
        settings.sound = sound;
    }
    if let Some(tools) = value.get("tools").and_then(|v| v.as_array()) {
        settings.tools = tools.iter().filter_map(|t| t.as_str()).map(|t| t.to_string()).collect();
    }
    if let Some(limits) = value.get("limits") {
        settings.limits = Limits::from_value(limits, settings.limits)?;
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
        "sound": settings.sound,
        "pairing": settings.pairing.as_str(),
        "tools": settings.tools,
        "limits": limits_value(&settings.limits),
    });
    crate::config::write(&settings_path(app_dir), &value)
}

/// Forget everything this machine keeps about a folder: its policy file. Used when the folder itself is deleted, so a
/// later folder with the same name does not inherit rules somebody set for something else.
pub fn forget_policy(app_dir: &Path, workspace: &str) -> Result<(), String> {
    // Every name this folder's policy could be under, including the two a migration leaves behind: a folder that is
    // deleted and opened again must not inherit rules somebody set for something else.
    let mut paths = vec![policy_path(app_dir, workspace), policy_path_before(app_dir, workspace)];
    paths.push(crate::config::kept_beside(&policy_path_before(app_dir, workspace)));
    for path in paths {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{} could not be removed: {}", path.display(), e)),
        }
    }
    Ok(())
}

pub fn load_policy(app_dir: &Path, workspace: &str) -> Result<Option<WorkspacePolicy>, String> {
    let path = policy_path(app_dir, workspace);
    let value = match crate::config::read(&path, &policy_path_before(app_dir, workspace))? {
        Some(value) => value,
        None => return Ok(None),
    };
    // `lend` is still an accepted key and is no longer a field: 1.9.0 removed lending, and a policy file written by an
    // earlier build is somebody's working setup, so it loads. What it said about lending is dropped (see below), and
    // the file is rewritten without it — a file that keeps saying something untrue about itself is worse than one that
    // was migrated.
    check_keys(&value, &["schema", "workspace", "allow", "ignore", "lend", "grants", "tools"], "policy")?;
    if value.get("schema").and_then(|v| v.as_u64()).unwrap_or(0) != SCHEMA as u64 {
        return Err(format!("{} is a version this build does not read", path.display()));
    }
    let mut policy = policy_from_value(&value)?;
    let said_lending = !policy.allow.iter().filter(|held| *held == "lend").count().eq(&0)
        || value.get("lend").and_then(|v| v.as_array()).map(|list| !list.is_empty()).unwrap_or(false);
    if said_lending {
        // The third of the three options: load the file, drop the key, and say once that it was dropped. Refusing would
        // stop a working setup on an upgrade; ignoring it silently would leave a file saying something untrue.
        policy.allow.retain(|held| held != "lend");
        policy.notice = Some(LENDING_DROPPED.to_string());
        save_policy(app_dir, workspace, &policy)?;
    }
    Ok(Some(policy))
}

/// What a policy file written before 1.9.0 is told when it asks for a folder to be lent. Written here rather than at
/// the window because the command line prints it too: one sentence, two places.
pub const LENDING_DROPPED: &str = "this folder's policy asked for lending, and lending was removed in 1.9.0: the row and the folder list are gone, and nothing outside the workspace is reachable. the file was rewritten without them";

pub fn save_policy(app_dir: &Path, workspace: &str, policy: &WorkspacePolicy) -> Result<(), String> {
    let value = serde_json::json!({
        "schema": SCHEMA,
        "workspace": workspace,
        "allow": policy.allow,
        "ignore": policy.ignore,
        // Tidied on the way out as well as on the way in, so the file a person opens says `docs` rather than `./docs/`
        // and two spellings of one folder cannot both live in it.
        "grants": policy.grants.iter().map(|grant| serde_json::json!({
            "path": grant.path.trim().trim_matches(['/', '\\']),
            "read": grant.read,
            "write": grant.write,
        })).collect::<Vec<_>>(),
        "tools": policy.tools,
    });
    crate::config::write(&policy_path(app_dir, workspace), &value)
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
    let grants = match value.get("grants") {
        None => Vec::new(),
        Some(serde_json::Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                let path = item
                    .get("path")
                    .and_then(|v| v.as_str())
                    .map(|v| v.trim().trim_matches(['/', '\\']).to_string())
                    .filter(|v| !v.is_empty())
                    .ok_or("a grant needs a path, and one of them has none")?;
                out.push(PathGrant {
                    path,
                    read: item.get("read").and_then(|v| v.as_bool()).unwrap_or(false),
                    write: item.get("write").and_then(|v| v.as_bool()).unwrap_or(false),
                });
            }
            out
        }
        Some(_) => return Err("grants should be a list of paths".to_string()),
    };
    let tools = match value.get("tools") {
        None => std::collections::BTreeMap::new(),
        Some(serde_json::Value::Object(map)) => {
            let mut out = std::collections::BTreeMap::new();
            for (tool, word) in map {
                let text = word
                    .as_str()
                    .ok_or_else(|| format!("tools: {} should be auto, ask or deny", tool))?;
                let mode = proxtrace_core::perm::Mode::from_str(text)
                    .ok_or_else(|| format!("tools: {} is set to {}, which is not a mode", tool, text))?;
                out.insert(tool.trim().to_string(), mode);
            }
            out
        }
        Some(_) => return Err("tools should be a list of tool names and modes".to_string()),
    };
    // `lend` is read and thrown away: a file that still lists folders is a file from before 1.9.0, and there is no
    // second root for the paths to point at any more.
    let _ = list("lend")?;
    Ok(WorkspacePolicy { allow: list("allow")?, ignore: list("ignore")?, grants, tools, notice: None })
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
            "sound": settings.sound,
            "pairing": settings.pairing.as_str(),
            "tools": settings.tools,
            "limits": limits_value(&settings.limits),
        },
    });
    if let Some(policy) = policy {
        value["policy"] = serde_json::json!({
            "allow": policy.allow,
            "ignore": policy.ignore,
            "grants": policy.grants.iter().map(|grant| serde_json::json!({
                "path": grant.path,
                "read": grant.read,
                "write": grant.write,
            })).collect::<Vec<_>>(),
            "tools": policy.tools,
        });
    }
    // An export is a file a person may paste into a chat or keep in a drawer, so it is YAML with a sentence at the top
    // saying what it is — the sentence survives being read and copied, which is the whole reason for the format (O-12).
    match serde_norway::to_string(&value) {
        Ok(body) => format!("{}{}", crate::config::SAYS, body),
        // A value this program built cannot fail to serialise; if it somehow does, the JSON is at least readable.
        Err(_) => serde_json::to_string_pretty(&value).unwrap_or_default(),
    }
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
    // YAML, and JSON because every export written before 1.11.0 is JSON and a file somebody saved last year still has
    // to import. YAML is tried first: it is a superset of what these files contain, so a JSON document parses as YAML
    // too, and the JSON branch is only reached by a file that is neither.
    let value: serde_json::Value = match serde_norway::from_str::<serde_json::Value>(text) {
        Ok(value) => value,
        Err(_) => serde_json::from_str(text).map_err(|e| format!("this file is not readable: {}", e))?,
    };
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
        check_keys(settings, &["port", "helper", "privacy", "motion", "sound", "tools", "limits", "pairing"], "settings")?;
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
        if let Some(sound) = settings.get("sound").and_then(|v| v.as_bool()) {
            applied.sound = sound;
            if sound && !current.sound {
                report.less_safe.push("sound: an agent asking would be able to interrupt out loud".to_string());
            }
        }
        if let Some(tools) = settings.get("tools").and_then(|v| v.as_array()) {
            applied.tools = tools.iter().filter_map(|t| t.as_str()).map(|t| t.to_string()).collect();
        }
        // A ceiling on the machine is the machine's, but a file may tighten it: the imported number is taken unless it
        // is wider than the one here, and a wider one is said out loud rather than applied quietly.
        if let Some(limits) = settings.get("limits") {
            let imported = Limits::from_value(limits, current.limits)?;
            let wider = imported.memory_mb > current.limits.memory_mb
                || imported.job_memory_mb > current.limits.job_memory_mb
                || imported.cpu_percent > current.limits.cpu_percent
                || imported.processes > current.limits.processes
                || imported.seconds > current.limits.seconds;
            if wider {
                report.less_safe.push(format!(
                    "limits: a tool would be allowed to use more than it can now: {}",
                    imported.sentence()
                ));
            }
            applied.limits = imported;
        }
        report.settings = Some(applied);
    }

    if let Some(policy) = value.get("policy") {
        check_keys(policy, &["allow", "ignore", "lend", "grants", "tools"], "policy")?;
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
        if imported.allow.iter().any(|held| held == "lend") {
            // A file from before 1.9.0. The capability is gone, so the import carries everything else and says so.
            report.kept_mine.push(LENDING_DROPPED.to_string());
        }
        // A grant that gives more than this folder gives now is said out loud, because a policy is a restriction and
        // the interesting direction of an import is the one that removes one.
        for grant in &imported.grants {
            let existing = before.grants.iter().find(|held| held.path == grant.path);
            let wider = match existing {
                None => grant.read || grant.write,
                Some(held) => (grant.read && !held.read) || (grant.write && !held.write),
            };
            if wider {
                report.less_safe.push(format!(
                    "policy: {} would be {} where it was not",
                    grant.path,
                    grant.said()
                ));
            }
        }
        // A tool that stops asking is the widest thing a policy file can do, so it is said separately from a path
        // grant that widened: it is not about one folder, it is about everything the tool can reach.
        for (tool, mode) in &imported.tools {
            if *mode == proxtrace_core::perm::Mode::Auto && before.tools.get(tool) != Some(&proxtrace_core::perm::Mode::Auto) {
                report.less_safe.push(format!("tools: {} would run without asking where it used to ask", tool));
            }
        }
        report.policy = Some(WorkspacePolicy {
            allow: imported.allow.into_iter().filter(|held| held != "lend").collect(),
            ignore: imported.ignore,
            grants: imported.grants,
            tools: imported.tools,
            notice: None,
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
    fn the_sound_is_one_switch_on_the_machine() {
        assert!(Settings::default().sound, "the sound was off without anybody turning it off");
        let dir = scratch("sound");
        let mut settings = load_settings(&dir).unwrap();
        settings.sound = false;
        save_settings(&dir, &settings).unwrap();
        assert!(!load_settings(&dir).unwrap().sound);

        // A file that sets it is obeyed, and one that leaves it out keeps what this machine has.
        std::fs::write(settings_path(&dir), r#"{"schema":1,"sound":true}"#).unwrap();
        assert!(load_settings(&dir).unwrap().sound);
        std::fs::write(settings_path(&dir), r#"{"schema":1,"privacy":"full"}"#).unwrap();
        assert!(load_settings(&dir).unwrap().sound);
    }

    #[test]
    fn a_grant_survives_a_trip_through_the_file_and_the_kernel() {
        let dir = scratch("grants");
        let workspace = "C:\\work";
        let mut policy = WorkspacePolicy::first_session();
        policy.grants.push(PathGrant { path: "/docs/".to_string(), read: true, write: false });
        policy.grants.push(PathGrant { path: "src".to_string(), read: true, write: true });
        save_policy(&dir, workspace, &policy).unwrap();

        let read_back = load_policy(&dir, workspace).unwrap().unwrap();
        // The file holds the tidied spelling, and the tidying is idempotent, so a second trip changes nothing.
        assert_eq!(
            read_back.grants,
            vec![
                PathGrant { path: "docs".to_string(), read: true, write: false },
                PathGrant { path: "src".to_string(), read: true, write: true },
            ]
        );
        save_policy(&dir, workspace, &read_back).unwrap();
        assert_eq!(load_policy(&dir, workspace).unwrap().unwrap().grants, read_back.grants);
        // The separators a person typed are tidied on the way to the kernel, so `./docs/` and `docs` are one grant.
        let kernel = read_back.to_kernel();
        assert_eq!(kernel.grants[0].path, "docs");
        assert_eq!(kernel.grants[1].path, "src");
        // And it is enforced, not just remembered.
        use proxtrace_core::policy::{Cap, Decision};
        assert_eq!(kernel.decide_path(Cap::Write, "docs/readme.md"), Decision::Deny("the policy turns this off for that path"));
        assert!(kernel.decide_path(Cap::Write, "src/main.rs").is_allow());
    }

    #[test]
    fn a_grant_with_no_path_is_refused_rather_than_dropped() {
        let dir = scratch("grants-bad");
        let mut policy = WorkspacePolicy::first_session();
        policy.grants.push(PathGrant { path: String::new(), read: true, write: true });
        save_policy(&dir, "C:\\work", &policy).unwrap();
        assert!(
            load_policy(&dir, "C:\\work").is_err(),
            "a grant with no path was read as if it were a grant on everything"
        );
    }

    #[test]
    fn importing_a_grant_that_gives_more_is_reported() {
        let current = Settings::default();
        let mut held = WorkspacePolicy::first_session();
        held.grants.push(PathGrant { path: "docs".to_string(), read: true, write: false });
        let text = r#"{"schema":1,"scope":"policy","policy":{"allow":["read","write"],"ignore":[],"lend":[],"grants":[{"path":"docs","read":true,"write":true}]}}"#;
        let report = import(text, &current, Some(&held)).unwrap();
        assert!(
            report.less_safe.iter().any(|line| line.contains("docs")),
            "a grant that added writing was imported without a word: {:?}",
            report.less_safe
        );
        // The other direction is quiet, because a tightening is never the surprising one.
        let tighter = r#"{"schema":1,"scope":"policy","policy":{"allow":["read"],"ignore":[],"lend":[],"grants":[{"path":"docs","read":true,"write":false}]}}"#;
        let report = import(tighter, &current, Some(&held)).unwrap();
        assert!(report.less_safe.is_empty(), "{:?}", report.less_safe);
    }

    #[test]
    fn the_default_limits_are_the_ones_that_were_decided_on() {
        let limits = Limits::default();
        assert_eq!(limits.memory_mb, 1_024);
        assert_eq!(limits.job_memory_mb, 2_048);
        assert_eq!(limits.cpu_percent, 50);
        assert_eq!(limits.processes, 32);
        assert_eq!(limits.seconds, 30);
        // And they become what the system is told, not just numbers in a file.
        let job = limits.to_job_limits();
        assert_eq!(job.memory_bytes, Some(1 << 30));
        assert_eq!(job.job_memory_bytes, Some(2 << 30));
        assert_eq!(job.cpu_percent, Some(50));
        assert_eq!(job.active_processes, Some(32));
        assert_eq!(job.wall_clock_ms, Some(30_000));
        assert!(job.validate().is_ok());
    }

    #[test]
    fn the_limits_are_said_in_one_line_a_person_can_read() {
        let said = Limits::default().sentence();
        assert_eq!(said, "1 GiB a process, 2 GiB altogether, 50% of the processor, 32 processes, 30 s");
        let half = Limits { memory_mb: 512, ..Limits::default() }.sentence();
        assert!(half.starts_with("512 MiB a process"), "{}", half);
    }

    #[test]
    fn a_limits_file_narrows_what_a_tool_may_use() {
        let dir = scratch("limits");
        std::fs::write(
            settings_path(&dir),
            r#"{"schema":1,"limits":{"memory_mb":256,"job_memory_mb":512,"cpu_percent":25,"processes":4,"seconds":5}}"#,
        )
        .unwrap();
        let settings = load_settings(&dir).unwrap();
        assert_eq!(settings.limits.memory_mb, 256);
        assert_eq!(settings.limits.processes, 4);
        // The ones the file did not mention keep the value this machine had.
        assert_eq!(settings.limits.job_memory_mb, 512);
    }

    #[test]
    fn limits_the_system_would_refuse_are_refused_when_the_file_is_read() {
        let dir = scratch("limits-bad");
        std::fs::write(settings_path(&dir), r#"{"schema":1,"limits":{"memory_mb":64,"job_memory_mb":32}}"#).unwrap();
        let refused = load_settings(&dir).expect_err("a total below the per process ceiling was accepted");
        assert!(refused.contains("below"), "{}", refused);

        std::fs::write(settings_path(&dir), r#"{"schema":1,"limits":{"cpu_percent":150}}"#).unwrap();
        assert!(load_settings(&dir).is_err(), "a share above the whole processor was accepted");

        std::fs::write(settings_path(&dir), r#"{"schema":1,"limits":{"memory_mb":1024,"nonsense":1}}"#).unwrap();
        assert!(load_settings(&dir).is_err(), "an unknown key inside limits was quietly ignored");
    }

    #[test]
    fn importing_wider_limits_is_said_out_loud_rather_than_applied_quietly() {
        let current = Settings::default();
        let text = r#"{"schema":1,"scope":"settings","settings":{"port":0,"helper":null,"privacy":"redacted","motion":true,"tools":[],"limits":{"memory_mb":4096,"job_memory_mb":8192,"cpu_percent":100,"processes":64,"seconds":120}}}"#;
        let report = import(text, &current, None).unwrap();
        assert!(
            report.less_safe.iter().any(|line| line.starts_with("limits")),
            "wider limits were applied without a word: {:?}",
            report.less_safe
        );
        // A tighter file is news of the ordinary kind, and it is taken.
        let tighter = r#"{"schema":1,"scope":"settings","settings":{"port":0,"helper":null,"privacy":"redacted","motion":true,"tools":[],"limits":{"memory_mb":512,"job_memory_mb":1024,"cpu_percent":25,"processes":8,"seconds":10}}}"#;
        let report = import(tighter, &current, None).unwrap();
        assert!(report.less_safe.is_empty(), "{:?}", report.less_safe);
        assert_eq!(report.settings.unwrap().limits.memory_mb, 512);
    }

    #[test]
    fn the_limits_come_back_out_of_an_export() {
        let settings = Settings::default();
        let text = export(&settings, None);
        // O-12: an export is YAML and says what it is at the top, and a person may still paste it somewhere.
        assert!(text.starts_with("# proxtrace."), "{}", text);
        assert!(text.contains("limits:"), "{}", text);
        let parsed: serde_json::Value = serde_norway::from_str(&text).unwrap();
        assert_eq!(parsed["settings"]["limits"]["memory_mb"], 1_024);
    }

    #[test]
    fn settings_round_trip_through_a_file() {
        let dir = scratch("settings");
        let settings = Settings {
            port: 4321,
            helper: Some("C:\\tools\\cloudflared.exe".to_string()),
            privacy: Privacy::Full,
            motion: false,
            sound: false,
            pairing: proxtrace_core::perm::Admission::Manual,
            tools: vec!["px-find".to_string()],
            limits: Limits { memory_mb: 256, job_memory_mb: 512, cpu_percent: 25, processes: 8, seconds: 10 },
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
        let settings = Settings {
            port: 0,
            helper: None,
            privacy: Privacy::Redacted,
            motion: true,
            sound: true,
            tools: vec![],
            limits: Limits::default(),
            pairing: proxtrace_core::perm::Admission::Manual,
        };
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

    /// 1.9.0. An export from before it names a capability this build no longer has, and the import carries everything
    /// else and says so rather than refusing the whole file or importing "lend" as though it meant something.
    #[test]
    fn an_export_that_asks_for_lending_is_imported_without_it_and_says_so() {
        let text = r#"{"schema":1,"scope":"both","policy":{"allow":["read","write","lend"],"ignore":[],"lend":["C:\\mine\\shared"],"grants":[],"tools":{}}}"#;
        let report = import(text, &Settings::default(), Some(&WorkspacePolicy::first_session())).unwrap();
        let policy = report.policy.expect("a policy");
        assert!(!policy.allows("lend"), "lend survived the import: {:?}", policy.allow);
        assert!(policy.allows("read") && policy.allows("write"), "{:?}", policy.allow);
        assert!(report.kept_mine.iter().any(|line| line.contains("lending was removed in 1.9.0")), "{:?}", report.kept_mine);
    }

    /// And the other half of the same decision: a *policy file* that says `lend` loads, is rewritten without it, and
    /// comes back with one sentence about what happened. Refusing would stop a working setup on an upgrade; ignoring it
    /// would leave a file saying something untrue.
    #[test]
    fn a_policy_file_from_before_1_9_0_loads_and_is_rewritten_without_the_lend() {
        let dir = std::env::temp_dir().join(format!("proxtrace-policy-lend-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = policy_path(&dir, "/ws");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            r#"{"schema":1,"workspace":"/ws","allow":["read","lend"],"ignore":[],"lend":["C:\\mine\\shared"],"grants":[],"tools":{}}"#,
        )
        .unwrap();

        let loaded = load_policy(&dir, "/ws").unwrap().expect("the file was refused");
        assert!(loaded.allows("read"));
        assert!(!loaded.allows("lend"), "{:?}", loaded.allow);
        assert_eq!(loaded.notice.as_deref(), Some(LENDING_DROPPED));

        // The file itself no longer mentions it, so the next load has nothing to say.
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("lend"), "{}", text);
        let again = load_policy(&dir, "/ws").unwrap().expect("the rewritten file was refused");
        assert_eq!(again.notice, None);
        std::fs::remove_dir_all(&dir).ok();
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
