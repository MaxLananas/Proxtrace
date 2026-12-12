//! Boundary two: the operation set, and the order they must happen in.
//!
//! Every operation is the same five steps, in this order, with no exceptions:
//!
//! 1. the session gate
//! 2. the folder line, lexical half
//! 3. the permission decision
//! 4. the audit record, written and flushed
//! 5. the act itself, then the final path check, then the outcome record
//!
//! Step four before step five is the whole point. The only thing that may happen before a record exists is a
//! refusal.

use crate::audit::Chain;
use crate::jail::{Jail, Refusal};
use crate::policy::{Cap, Decision, Policy};
use crate::session::State;

/// Why a guarded read refused.
#[derive(Debug, PartialEq, Eq)]
pub enum GuardedError {
    /// The resolved path is not inside the workspace.
    Outside,
    /// The platform could not resolve or read it.
    Io(String),
    /// A system error number, where the platform has one.
    Os(u32),
    /// There is nothing at that path. Its own variant because "nothing is there" is an answer an agent can act on,
    /// and a 500 that says the machine broke is not: it reads as "try again", which is the one thing that will not
    /// help.
    Missing,
}

/// The platform boundary. This is where Win32 lands, and the only place it does.
/// The kernel runs on the server thread, so the platform has to be able to travel there with it.
/// What is at a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub size: u64,
    pub is_dir: bool,
}

/// What a path turned out to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stat {
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
}

/// One line a search found: which file, which line, and the text of it. Deliberately flat, because it is what an
/// agent has to read and what a person sees in the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: String,
    pub line: usize,
    pub text: String,
}

/// What a search looked at, so a result set of zero can be told apart from a search that never happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub hits: Vec<Hit>,
    pub files_looked_at: usize,
    /// True when the search stopped because it had enough, rather than because it had run out of files.
    pub stopped_early: bool,
}

/// How far a search will go. Each of these is a way for a workspace to be too big to answer in one call, and every
/// one of them is reported rather than silently rounded off.
pub const SEARCH_MAX_FILES: usize = 400;
pub const SEARCH_MAX_HITS: usize = 100;
pub const SEARCH_MAX_DEPTH: usize = 24;
pub const SEARCH_MAX_BYTES: usize = 1_048_576;

/// What an edit did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    pub places: u32,
    pub bytes: usize,
    /// Bytes removed by the edit; negative when it added more than it took away.
    pub delta: i64,
}


pub trait Platform: Send {
    /// Where a file actually ended up, resolved from an open handle on Windows. The second half of the folder
    /// line depends on this, because a junction or a symlink passes the lexical half and still escapes.
    fn canonical(&self, absolute: &str) -> Result<String, String>;
    fn read(&self, absolute: &str) -> Result<Vec<u8>, String>;
    fn write(&self, absolute: &str, bytes: &[u8]) -> Result<(), String>;
    fn list(&self, absolute: &str) -> Result<Vec<String>, String>;

    /// Open once, ask where that open handle actually lives, check, then read from the same handle.
    ///
    /// The default here is the two step version: resolve, check, then open again. That leaves a window between
    /// the check and the open in which the path may be swapped for a link pointing somewhere else. A platform
    /// that can hold a single handle across all three steps must override this, and the Windows one does.
    fn read_guarded(&self, absolute: &str, contained: &dyn Fn(&str) -> bool) -> Result<Vec<u8>, GuardedError> {
        let resolved = self.canonical(absolute).map_err(GuardedError::Io)?;
        if !contained(&resolved) {
            return Err(GuardedError::Outside);
        }
        self.read(absolute).map_err(GuardedError::Io)
    }

    /// Whether something is there, and distinctly not "whether it can be read". The write path needs to tell
    /// "there is nothing here to destroy" from "there is something here I cannot read", because the first is a file
    /// to remove on undo and the second is a reason not to write at all.
    fn exists(&self, absolute: &str) -> Result<bool, String> {
        match std::fs::metadata(absolute) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.kind().to_string()),
        }
    }

    /// Size and kind of whatever is at a path, without reading it. Separate from `read` because an agent asking
    /// "how big is this" should not pull a hundred megabytes through the session to find out.
    fn metadata(&self, absolute: &str) -> Result<Info, String> {
        let meta = std::fs::metadata(absolute).map_err(|e| e.kind().to_string())?;
        Ok(Info { size: meta.len(), is_dir: meta.is_dir() })
    }

    /// Make a folder, and anything missing above it. The caller has already checked that the path is inside the
    /// workspace; this is the act, not the decision.
    fn create_dir(&self, absolute: &str) -> Result<(), String> {
        std::fs::create_dir_all(absolute).map_err(|e| e.kind().to_string())
    }

    /// Remove a file. Undoing a write that created a file means taking it away again. Removing a path removes the
    /// entry itself rather than following it, so this cannot be used to delete something outside by pointing at it.
    fn remove(&self, absolute: &str) -> Result<(), String> {
        std::fs::remove_file(absolute).map_err(|e| e.kind().to_string())
    }

    /// Write with the same promise the guarded read makes. The default resolves the nearest thing along the
    /// path that already exists, checks that, and then writes through the name. It is the weaker arrangement: a
    /// link could be swapped in after the check. The Windows implementation does not have that window.
    fn write_guarded(&self, absolute: &str, bytes: &[u8], contained: &dyn Fn(&str) -> bool) -> Result<(), GuardedError> {
        let mut candidate = absolute.to_string();
        loop {
            match self.canonical(&candidate) {
                Ok(resolved) => {
                    if !contained(&resolved) {
                        return Err(GuardedError::Outside);
                    }
                    return self.write(absolute, bytes).map_err(GuardedError::Io);
                }
                Err(_) => {
                    // A path that does not exist yet still has to be checked where it will land, so walk up
                    // until something exists and check that instead. Either separator, because the folder line
                    // produces Windows ones whatever machine this is running on.
                    match candidate.rfind(|c| c == '\\' || c == '/') {
                        Some(cut) if cut > 0 => candidate.truncate(cut),
                        _ => return Err(GuardedError::Io("nothing along that path exists".to_string())),
                    }
                }
            }
        }
    }
}

/// What an undo actually did, which is what a screen shows and a log line records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Undone {
    pub path: String,
    /// True when the write had created the file, so undoing it took the file away.
    pub removed: bool,
    /// True size of what was put back.
    pub bytes: u64,
}

/// The real filesystem. Fine on any platform for the checks that are not Windows specific; Windows replaces
/// `canonical` with the handle based call.
pub struct LocalFs;

/// The folder line always produces Windows separators, because the app is a Windows app. This shim exists so
/// that the folder line can be attacked on a POSIX machine during development. It is test scaffolding, not a
/// portability layer, and Windows never takes this branch.
fn native(path: &str) -> String {
    #[cfg(windows)]
    {
        path.to_string()
    }
    #[cfg(not(windows))]
    {
        path.replace('\\', "/")
    }
}

impl Platform for LocalFs {
    fn canonical(&self, absolute: &str) -> Result<String, String> {
        std::fs::canonicalize(native(absolute))
            .map(|p| p.to_string_lossy().to_string())
            .map_err(|e| e.kind().to_string())
    }
    fn read(&self, absolute: &str) -> Result<Vec<u8>, String> {
        std::fs::read(native(absolute)).map_err(|e| e.kind().to_string())
    }
    fn write(&self, absolute: &str, bytes: &[u8]) -> Result<(), String> {
        let path = native(absolute);
        if let Some(parent) = std::path::Path::new(&path).parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.kind().to_string())?;
        }
        std::fs::write(path, bytes).map_err(|e| e.kind().to_string())
    }
    fn list(&self, absolute: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(native(absolute)).map_err(|e| e.kind().to_string())? {
            let entry = entry.map_err(|e| e.kind().to_string())?;
            out.push(entry.file_name().to_string_lossy().to_string());
        }
        out.sort();
        Ok(out)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum KernelError {
    NotAdmitted,
    Paused,
    Jail(Refusal),
    Denied(&'static str),
    NeedsApproval(&'static str),
    OutsideRoot,
    BudgetExhausted,
    Platform(String),
    Audit(String),
    /// The journal could not be written, so the write it would have made reversible is refused.
    Journal(String),
    /// Nothing left to take back. Not an error in the machine, a state of the session.
    NothingToUndo,
    /// A search for nothing. Refused rather than answered with every line in the folder, which is what matching the
    /// empty string would do.
    EmptyNeedle,
    /// There is nothing at that path. Found by an agent reading a file it had just undone, which got `500
    /// px1.kernel.platform` and "system error 2" — a machine error for a fact about the folder.
    Missing,
    /// An environment variable that is not on the list this build will read, or whose name says it is a secret, or
    /// which this machine does not have set.
    Env(crate::env::Refusal),
    /// A move whose destination is already there. Merging two files is not a rename, and guessing which one the person
    /// meant is not this program's job.
    WouldOverwrite,
    /// The path is in a folder somebody lent, and a lent folder is read-only. Named on its own because "you cannot
    /// write here" and "you cannot read here" are different sentences for an agent that is trying to do the right
    /// thing.
    LentReadOnly,
    /// The edit does not describe one place in the file: the text was not there, or it was there more than once.
    /// Named separately because "your search text appears four times" is the difference between an agent that fixes
    /// itself and one that guesses.
    Ambiguous(String),
}

impl KernelError {
    /// A failure from the platform, sorted into the two things it can mean: the path is not there, or the machine
    /// gave up. The platforms speak strings (and Windows speaks system error numbers, which are sorted before they get
    /// here), and `std::io::ErrorKind::NotFound` writes itself as `entity not found` — the exact string, pinned by a
    /// test below, because a Rust release that rewords it must break a test rather than quietly start answering 500.
    pub fn platform_or_missing(reason: String) -> KernelError {
        match reason.as_str() {
            "entity not found" => KernelError::Missing,
            _ => KernelError::Platform(reason),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            KernelError::NotAdmitted => "px1.session.not_admitted",
            KernelError::Paused => crate::wire::codes::SESSION_PAUSED,
            KernelError::Jail(r) => r.code(),
            KernelError::Denied(_) => crate::wire::codes::POLICY_DENIED,
            KernelError::NeedsApproval(_) => crate::wire::codes::POLICY_NEEDS_APPROVAL,
            KernelError::OutsideRoot => "px1.jail.outside_root",
            KernelError::BudgetExhausted => crate::wire::codes::BUDGET_EXHAUSTED,
            KernelError::Platform(_) => "px1.kernel.platform",
            KernelError::Audit(_) => "px1.audit.unavailable",
            KernelError::Journal(_) => "px1.journal.unavailable",
            KernelError::NothingToUndo => "px1.undo.nothing",
            KernelError::LentReadOnly => "px1.jail.lent_read_only",
            KernelError::EmptyNeedle => "px1.search.empty",
            KernelError::Missing => "px1.fs.not_found",
            KernelError::Env(refusal) => refusal.code(),
            KernelError::WouldOverwrite => "px1.fs.exists",
            KernelError::Ambiguous(_) => "px1.fs.no_single_match",
        }
    }
}

pub struct Kernel {
    jail: Jail,
    policy: Policy,
    chain: Chain,
    platform: Box<dyn Platform>,
    journal: proxtrace_journal::Journal,
    state: State,
    budget: u32,
    ops: u64,
}

impl Kernel {
    pub fn new(
        jail: Jail,
        policy: Policy,
        chain: Chain,
        platform: Box<dyn Platform>,
        budget: u32,
        journal: proxtrace_journal::Journal,
    ) -> Self {
        Kernel { jail, policy, chain, platform, journal, state: State::Unpaired, budget, ops: 0 }
    }

    pub fn set_state(&mut self, state: State) {
        self.state = state;
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// Adopt a policy read from disk. Replacing a policy with a wider one is a human act, and it is recorded here
    /// rather than in the caller so there is exactly one place that decides a policy may change mid session.
    pub fn set_policy(&mut self, policy: Policy) {
        self.policy = policy;
    }

    /// Adopt ignore patterns read from disk. The folder line is rebuilt, because it is the only thing that refuses.
    pub fn set_ignores(&mut self, patterns: Vec<String>) {
        self.jail.set_ignores(patterns);
    }

    pub fn ignores(&self) -> &[String] {
        self.jail.ignores()
    }

    pub fn tighten(&mut self, cap: Cap) {
        self.policy = self.policy.clone().denying(cap);
    }

    pub fn ops_seen(&self) -> u64 {
        self.ops
    }

    fn gate(&self) -> Result<(), KernelError> {
        match self.state {
            State::Admitted => Ok(()),
            State::Paused => Err(KernelError::Paused),
            _ => Err(KernelError::NotAdmitted),
        }
    }

    /// A refusal is not an act, so it may be recorded after the decision. It is still recorded, because a
    /// denial is a security event and the log should show who kept knocking.
    fn admit_logged(&mut self, at_ms: u64, op: &str, requested: &str, cap: Cap) -> Result<String, KernelError> {
        match self.admit(requested, cap) {
            Ok(joined) => Ok(joined),
            Err(e) => {
                let _ = self.chain.begin(at_ms, &format!("{}.refused", op), &format!("{} {}", e.code(), requested));
                Err(e)
            }
        }
    }

    /// Lent folders, by the name an agent types. The app sets these once and again whenever a person lends or takes
    /// one back, so the list an agent is told about is the list the jail enforces.
    pub fn set_lent(&mut self, lent: Vec<crate::jail::Lent>) {
        self.jail.set_lent(lent);
    }

    pub fn lent_names(&self) -> Vec<String> {
        self.jail.lent().iter().map(|lent| format!("@{}", lent.name)).collect()
    }

    fn admit(&self, requested: &str, cap: Cap) -> Result<String, KernelError> {
        let admitted = self.jail.admit(requested).map_err(KernelError::Jail)?;
        if admitted.is_lent() {
            // A lent folder is outside the workspace, so the workspace's read/write split does not describe it. It is
            // read-only whatever the policy says, and whether an agent may look in one at all is the `lend` row.
            if cap != Cap::Read {
                return Err(KernelError::LentReadOnly);
            }
            return match self.policy.decide(Cap::Lend) {
                Decision::Allow => Ok(admitted.joined),
                Decision::Deny(reason) => Err(KernelError::Denied(reason)),
                Decision::Ask(reason) => Err(KernelError::NeedsApproval(reason)),
            };
        }
        // The path decides as well as the row: a grant on a folder is the whole point of having them, and the jail has
        // already told us what the path is once it is spelled out — so the decision is taken on the path the platform
        // will actually be given rather than on what the caller typed.
        match self.policy.decide_path(cap, &admitted.relative) {
            Decision::Allow => Ok(admitted.joined),
            Decision::Deny(reason) => Err(KernelError::Denied(reason)),
            Decision::Ask(reason) => Err(KernelError::NeedsApproval(reason)),
        }
    }

    /// Read. The audit record exists and is flushed before a single byte is touched.
    pub fn read(&mut self, at_ms: u64, requested: &str) -> Result<Vec<u8>, KernelError> {
        self.gate()?;
        self.spend()?;
        let joined = self.admit_logged(at_ms, "read", requested, Cap::Read)?;
        self.chain
            .begin(at_ms, "read.intent", requested)
            .map_err(KernelError::Audit)?;

        // One handle inside the platform covers resolve, check and read, so there is no window between them.
        match self.platform.read_guarded(&joined, &|resolved| self.jail.contains_final(resolved)) {
            Ok(bytes) => {
                let _ = self.chain.finish(at_ms, "read.done", &format!("{} bytes", bytes.len()));
                Ok(bytes)
            }
            Err(GuardedError::Outside) => {
                let _ = self.chain.finish(at_ms, "read.refused", "resolved outside the workspace");
                Err(KernelError::OutsideRoot)
            }
            Err(GuardedError::Io(e)) => {
                let _ = self.chain.finish(at_ms, "read.failed", &e);
                Err(KernelError::platform_or_missing(e))
            }
            Err(GuardedError::Missing) => {
                let _ = self.chain.finish(at_ms, "read.failed", "there is nothing at that path");
                Err(KernelError::Missing)
            }
            Err(GuardedError::Os(code)) => {
                let detail = format!("system error {}", code);
                let _ = self.chain.finish(at_ms, "read.failed", &detail);
                Err(KernelError::platform_or_missing(detail))
            }
        }
    }

    pub fn write(&mut self, at_ms: u64, requested: &str, bytes: &[u8]) -> Result<(), KernelError> {
        self.gate()?;
        self.spend()?;
        let joined = self.admit_logged(at_ms, "write", requested, Cap::Write)?;
        self.chain
            .begin(at_ms, "write.intent", &format!("{} ({} bytes)", requested, bytes.len()))
            .map_err(KernelError::Audit)?;

        // What this write is about to destroy, written down and flushed before a byte of the new content exists. A
        // write that cannot be taken back is not made, which is the only version of undo that can be trusted.
        let previous = match self.platform.read_guarded(&joined, &|resolved| self.jail.contains_final(resolved)) {
            Ok(bytes) => Some(bytes),
            Err(GuardedError::Outside) => {
                let _ = self.chain.finish(at_ms, "write.refused", "resolved outside the workspace");
                return Err(KernelError::OutsideRoot);
            }
            Err(_) => {
                // Not readable. That is either "there is nothing here" or "there is something here I cannot
                // read", and the difference decides whether this write happens at all.
                match self.platform.exists(&joined) {
                    Ok(false) => None,
                    Ok(true) => {
                        let reason = "there is a file there that cannot be read";
                        let _ = self.chain.finish(at_ms, "write.refused", reason);
                        return Err(KernelError::platform_or_missing(reason.to_string()));
                    }
                    Err(reason) => {
                        let _ = self.chain.finish(at_ms, "write.refused", &reason);
                        return Err(KernelError::platform_or_missing(reason));
                    }
                }
            }
        };
        let entry = match self.journal.capture(at_ms, requested, previous.as_deref()) {
            Ok(entry) => entry,
            Err(reason) => {
                let _ = self.chain.finish(at_ms, "write.refused", &reason);
                return Err(KernelError::Journal(reason));
            }
        };
        let _ = self.chain.begin(at_ms, "write.journalled", &entry.summary());

        match self.platform.write_guarded(&joined, bytes, &|resolved| self.jail.contains_final(resolved)) {
            Ok(()) => {
                let _ = self.chain.finish(at_ms, "write.done", requested);
                Ok(())
            }
            Err(GuardedError::Outside) => {
                let _ = self.chain.finish(at_ms, "write.refused", "resolved outside the workspace");
                Err(KernelError::OutsideRoot)
            }
            Err(GuardedError::Io(e)) => {
                let _ = self.chain.finish(at_ms, "write.failed", &e);
                Err(KernelError::platform_or_missing(e))
            }
            Err(GuardedError::Missing) => {
                let _ = self.chain.finish(at_ms, "write.failed", "there is nothing at that path");
                Err(KernelError::Missing)
            }
            Err(GuardedError::Os(code)) => {
                let detail = format!("system error {}", code);
                let _ = self.chain.finish(at_ms, "write.failed", &detail);
                Err(KernelError::platform_or_missing(detail))
            }
        }
    }

    pub fn list(&mut self, at_ms: u64, requested: &str) -> Result<Vec<String>, KernelError> {
        self.gate()?;
        self.spend()?;
        let joined = self.admit_logged(at_ms, "list", requested, Cap::Read)?;
        self.chain.begin(at_ms, "list.intent", requested).map_err(KernelError::Audit)?;
        let final_path = self.platform.canonical(&joined).map_err(KernelError::platform_or_missing)?;
        if !self.jail.contains_final(&final_path) {
            let _ = self.chain.finish(at_ms, "list.refused", "resolved outside the workspace");
            return Err(KernelError::OutsideRoot);
        }
        let entries = self.platform.list(&joined).map_err(KernelError::platform_or_missing)?;
        let _ = self.chain.finish(at_ms, "list.done", &format!("{} entries", entries.len()));
        Ok(entries)
    }

    /// Search the folder for a piece of text.
    ///
    /// This is the tool the notes asked for by name: agents reach for PowerShell to grep, and every one of those calls
    /// is a shell this app did not want to open. Doing it here means the search is inside the same folder line as
    /// everything else — every file is admitted before it is read, so the ignore list and the lent folders apply
    /// without a second implementation of either — and that a file is read through the guarded handle rather than by
    /// path.
    ///
    /// The limits are part of the answer rather than a hidden truncation: a search that stopped because it had a
    /// hundred matches says so, and an agent that needs the rest can ask for a narrower one.
    pub fn search(&mut self, at_ms: u64, requested: &str, needle: &str) -> Result<Found, KernelError> {
        self.gate()?;
        self.spend()?;
        if needle.trim().is_empty() {
            return Err(KernelError::EmptyNeedle);
        }
        // No path means the top of the workspace: `.` is the one spelling of that the folder line admits, and a
        // search with no path is exactly what an agent means by "look in the project".
        let requested = if requested.trim().is_empty() { "." } else { requested };
        let start = self.admit_logged(at_ms, "search", requested, Cap::Read)?;
        self.chain
            .begin(at_ms, "search.intent", &format!("{} in {}", needle, requested))
            .map_err(KernelError::Audit)?;

        let mut found = Found { hits: Vec::new(), files_looked_at: 0, stopped_early: false };
        let mut queue: Vec<(String, String, usize)> = vec![(requested.to_string(), start, 0)];
        while let Some((relative, absolute, depth)) = queue.pop() {
            if found.files_looked_at >= SEARCH_MAX_FILES || found.hits.len() >= SEARCH_MAX_HITS {
                found.stopped_early = true;
                break;
            }
            let names = match self.platform.list(&absolute) {
                Ok(names) => names,
                // A folder that cannot be listed is skipped rather than ending the search: one unreadable
                // directory should not make a workspace unsearchable.
                Err(_) => continue,
            };
            for name in names {
                if found.files_looked_at >= SEARCH_MAX_FILES || found.hits.len() >= SEARCH_MAX_HITS {
                    found.stopped_early = true;
                    break;
                }
                let child_relative = if relative.is_empty() { name.clone() } else { format!("{}\\{}", relative, name) };
                // The folder line decides, exactly as it does for a read. A kept-out path is not searched.
                let Ok(child) = self.jail.admit(&child_relative) else { continue };
                let is_dir = match self.platform.metadata(&child.joined) {
                    Ok(info) => info.is_dir,
                    Err(_) => continue,
                };
                if is_dir {
                    if depth + 1 <= SEARCH_MAX_DEPTH {
                        queue.push((child.relative.clone(), child.joined.clone(), depth + 1));
                    }
                    continue;
                }
                found.files_looked_at += 1;
                let bytes = match self.platform.read_guarded(&child.joined, &|resolved| self.jail.contains_final(resolved))
                {
                    Ok(bytes) => bytes,
                    Err(_) => continue,
                };
                if bytes.len() > SEARCH_MAX_BYTES || bytes.contains(&0) {
                    // A binary file, or one too big to be worth reading twice. Named in the count and not matched.
                    continue;
                }
                let text = String::from_utf8_lossy(&bytes);
                for (index, line) in text.lines().enumerate() {
                    if !line.to_lowercase().contains(&needle.to_lowercase()) {
                        continue;
                    }
                    found.hits.push(Hit {
                        path: child.relative.clone(),
                        line: index + 1,
                        text: line.chars().take(240).collect(),
                    });
                    if found.hits.len() >= SEARCH_MAX_HITS {
                        found.stopped_early = true;
                        break;
                    }
                }
            }
        }
        let _ = self.chain.finish(
            at_ms,
            "search.done",
            &format!("{} hits in {} files", found.hits.len(), found.files_looked_at),
        );
        Ok(found)
    }

    /// One of the machine's own settings, if it is on the list in [`crate::env`].
    ///
    /// The value is not written to the record. The audit line says which name was asked for and whether it was
    /// answered, because a log that records `PATH` is a log nobody has a reason to be afraid of, and a log that
    /// records what was in it is a log with a copy of somebody's token in it.
    pub fn env_get(&mut self, at_ms: u64, name: &str) -> Result<String, KernelError> {
        self.gate()?;
        self.spend()?;
        match self.policy.decide(Cap::Env) {
            Decision::Allow => {}
            Decision::Deny(reason) => {
                let _ = self.chain.begin(at_ms, "env.refused", &format!("policy: {}", name));
                return Err(KernelError::Denied(reason));
            }
            Decision::Ask(reason) => return Err(KernelError::NeedsApproval(reason)),
        }
        self.chain.begin(at_ms, "env.intent", name).map_err(KernelError::Audit)?;
        let answer = crate::env::read(name, |wanted| std::env::var(wanted).ok());
        match &answer {
            Ok(value) => {
                let _ = self.chain.finish(at_ms, "env.done", &format!("{}: {} bytes", name, value.len()));
            }
            Err(refusal) => {
                let _ = self.chain.finish(at_ms, "env.refused", &format!("{}: {}", name, refusal.code()));
            }
        }
        answer.map_err(KernelError::Env)
    }

    /// The names [`Kernel::env_get`] will answer for. Read through the same capability, because a list of what the
    /// machine has is still a thing about the machine.
    pub fn env_names(&mut self, at_ms: u64) -> Result<Vec<&'static str>, KernelError> {
        self.gate()?;
        match self.policy.decide(Cap::Env) {
            Decision::Allow => {}
            Decision::Deny(reason) => return Err(KernelError::Denied(reason)),
            Decision::Ask(reason) => return Err(KernelError::NeedsApproval(reason)),
        }
        let _ = self.chain.begin(at_ms, "env.list", &format!("{} names", crate::env::NAMES.len()));
        Ok(crate::env::names())
    }

    /// Rename one file inside the workspace.
    ///
    /// A move is a write to two paths, so it is admitted twice, journalled once, and refused if the destination is
    /// already there. The journal entry is the move itself rather than a copy of the file: undoing it puts the file
    /// back under its old name and takes the new name away, which is what a person means by taking a rename back.
    pub fn move_file(&mut self, at_ms: u64, from: &str, to: &str) -> Result<(), KernelError> {
        self.gate()?;
        self.spend()?;
        let from_joined = self.admit_logged(at_ms, "move", from, Cap::Write)?;
        let to_joined = self.admit_logged(at_ms, "move", to, Cap::Write)?;
        if from_joined == to_joined {
            // The same name twice is not a move, and saying so is better than a rename onto itself, which some file
            // systems accept and some refuse.
            return Err(KernelError::WouldOverwrite);
        }
        self.chain
            .begin(at_ms, "move.intent", &format!("{} to {}", from, to))
            .map_err(KernelError::Audit)?;

        // The file that is about to be moved has to exist and be readable, and the place it is going must not.
        let bytes = match self.platform.read_guarded(&from_joined, &|resolved| self.jail.contains_final(resolved)) {
            Ok(bytes) => bytes,
            Err(GuardedError::Outside) => {
                let _ = self.chain.finish(at_ms, "move.refused", "resolved outside the workspace");
                return Err(KernelError::OutsideRoot);
            }
            Err(_) => {
                let reason = "there is nothing readable at that name, so nothing was moved";
                let _ = self.chain.finish(at_ms, "move.refused", reason);
                return Err(KernelError::platform_or_missing(reason.to_string()));
            }
        };
        if self.platform.metadata(&to_joined).is_ok() {
            let _ = self.chain.finish(at_ms, "move.refused", "the destination already exists");
            return Err(KernelError::WouldOverwrite);
        }
        let entry = match self.journal.capture_move(at_ms, to, from, &bytes) {
            Ok(entry) => entry,
            Err(reason) => {
                let _ = self.chain.finish(at_ms, "move.refused", &reason);
                return Err(KernelError::Journal(reason));
            }
        };
        let _ = self.chain.begin(at_ms, "move.journalled", &entry.summary());

        // Written first, then removed: a crash in between leaves two copies of the file, which a person can see and
        // sort out, rather than none, which they cannot.
        match self.platform.write_guarded(&to_joined, &bytes, &|resolved| self.jail.contains_final(resolved)) {
            Ok(()) => {}
            Err(GuardedError::Outside) => {
                let _ = self.chain.finish(at_ms, "move.refused", "the destination resolved outside the workspace");
                return Err(KernelError::OutsideRoot);
            }
            Err(GuardedError::Io(e)) => {
                let _ = self.chain.finish(at_ms, "move.failed", &e);
                return Err(KernelError::platform_or_missing(e));
            }
            Err(GuardedError::Missing) => {
                let _ = self.chain.finish(at_ms, "move.failed", "there is nothing at that path");
                return Err(KernelError::Missing);
            }
            Err(GuardedError::Os(code)) => {
                let detail = format!("system error {}", code);
                let _ = self.chain.finish(at_ms, "move.failed", &detail);
                return Err(KernelError::platform_or_missing(detail));
            }
        }
        if let Err(reason) = self.platform.remove(&from_joined) {
            let _ = self.chain.finish(at_ms, "move.failed", &reason);
            return Err(KernelError::platform_or_missing(reason));
        }
        let _ = self.chain.finish(at_ms, "move.done", &format!("{} to {}", from, to));
        Ok(())
    }

    /// What is at a path: size, and whether it is a folder. Read-only, so it is admitted as a read and costs a unit
    /// like any other act — a session that can stat ten thousand files is a session doing ten thousand things.
    pub fn stat(&mut self, at_ms: u64, requested: &str) -> Result<Stat, KernelError> {
        self.gate()?;
        self.spend()?;
        let joined = self.admit_logged(at_ms, "stat", requested, Cap::Read)?;
        self.chain.begin(at_ms, "stat.intent", requested).map_err(KernelError::Audit)?;
        let info = match self.platform.metadata(&joined) {
            Ok(info) => info,
            Err(reason) => {
                let _ = self.chain.finish(at_ms, "stat.failed", &reason);
                return Err(KernelError::platform_or_missing(reason));
            }
        };
        let _ = self.chain.finish(at_ms, "stat.done", &format!("{} bytes, folder: {}", info.size, info.is_dir));
        Ok(Stat { path: requested.to_string(), size: info.size, is_dir: info.is_dir })
    }

    /// A folder, and any folders above it that are missing, inside the workspace. Admitted as a write because a
    /// folder is a thing this session made in somebody's disk.
    pub fn make_dir(&mut self, at_ms: u64, requested: &str) -> Result<(), KernelError> {
        self.gate()?;
        self.spend()?;
        let joined = self.admit_logged(at_ms, "mkdir", requested, Cap::Write)?;
        self.chain.begin(at_ms, "mkdir.intent", requested).map_err(KernelError::Audit)?;
        match self.platform.create_dir(&joined) {
            Ok(()) => {
                let _ = self.chain.finish(at_ms, "mkdir.done", requested);
                Ok(())
            }
            Err(reason) => {
                let _ = self.chain.finish(at_ms, "mkdir.failed", &reason);
                Err(KernelError::platform_or_missing(reason))
            }
        }
    }

    /// Replace one piece of text with another, and only when the piece appears exactly as many times as the caller
    /// says it does. This is the operation an agent needs for a surgical change to a file, and it is deliberately the
    /// strictest one here: a replace that happens in four places when the agent meant one is not a small bug.
    ///
    /// It is a read and then a write, which means it costs two units of the budget and appears in the record twice.
    /// That is honest: an edit really is both, and pretending otherwise would hide the read from the log.
    pub fn edit(
        &mut self,
        at_ms: u64,
        requested: &str,
        find: &str,
        replace: &str,
        expected: Option<u32>,
    ) -> Result<Edit, KernelError> {
        if find.is_empty() {
            return Err(KernelError::Ambiguous("there is nothing to look for: the search text is empty".to_string()));
        }
        let before = self.read(at_ms, requested)?;
        let text = match String::from_utf8(before.clone()) {
            Ok(text) => text,
            Err(_) => {
                let _ = self.chain.finish(at_ms, "edit.refused", "the file is not text");
                return Err(KernelError::platform_or_missing(
                    "this file is not text, so it cannot be edited by matching text".to_string(),
                ));
            }
        };
        let found = text.matches(find).count() as u32;
        let wanted = expected.unwrap_or(1);
        if found != wanted {
            let reason = if found == 0 {
                format!("the text to replace is not in this file, so nothing was changed")
            } else {
                format!(
                    "the text to replace appears {} times and this asked for {}. nothing was changed: give a longer piece of text, or set count to {}.",
                    found, wanted, found
                )
            };
            let _ = self.chain.begin(at_ms, "edit.refused", &format!("{} ({})", reason, requested));
            return Err(KernelError::Ambiguous(reason));
        }
        let after = text.replacen(find, replace, found as usize);
        let removed = before.len() as i64 - after.len() as i64;
        self.write(at_ms, requested, after.as_bytes())?;
        let _ = self.chain.begin(at_ms, "edit.done", &format!("{} ({} places, {} bytes)", requested, found, after.len()));
        Ok(Edit { path: requested.to_string(), places: found, bytes: after.len(), delta: removed })
    }

    /// Delete one file, journalled first. Undo puts the bytes back, which is the only reason this is allowed to exist
    /// in a program whose whole claim is that nothing it does is final.
    pub fn delete(&mut self, at_ms: u64, requested: &str) -> Result<u64, KernelError> {
        self.gate()?;
        self.spend()?;
        let joined = self.admit_logged(at_ms, "delete", requested, Cap::Delete)?;
        self.chain
            .begin(at_ms, "delete.intent", requested)
            .map_err(KernelError::Audit)?;

        // The bytes are read before the file is removed, and the journal is flushed, so a crash in between leaves a
        // file that can still be put back rather than one that cannot.
        let previous = match self.platform.read_guarded(&joined, &|resolved| self.jail.contains_final(resolved)) {
            Ok(bytes) => bytes,
            Err(GuardedError::Outside) => {
                let _ = self.chain.finish(at_ms, "delete.refused", "resolved outside the workspace");
                return Err(KernelError::OutsideRoot);
            }
            Err(_) => {
                let reason = "there is nothing readable there, so nothing was deleted";
                let _ = self.chain.finish(at_ms, "delete.refused", reason);
                return Err(KernelError::platform_or_missing(reason.to_string()));
            }
        };
        let entry = match self.journal.capture(at_ms, requested, Some(&previous)) {
            Ok(entry) => entry,
            Err(reason) => {
                let _ = self.chain.finish(at_ms, "delete.refused", &reason);
                return Err(KernelError::Journal(reason));
            }
        };
        let _ = self.chain.begin(at_ms, "delete.journalled", &entry.summary());
        if let Err(reason) = self.platform.remove(&joined) {
            let _ = self.chain.finish(at_ms, "delete.failed", &reason);
            return Err(KernelError::platform_or_missing(reason));
        }
        let _ = self.chain.finish(at_ms, "delete.done", requested);
        Ok(previous.len() as u64)
    }

    /// A tool call is an act with no file of its own: the gate, the budget, the policy decision and the audit line
    /// all apply, and the folder line does not, because a tool call is not a path. The paths a tool will touch are
    /// admitted separately, one by one, with [`Kernel::admit_path`].
    ///
    /// The refusal is written to the log as well as returned, because "the agent kept asking for something it may
    /// not have" is exactly the shape of event somebody reads the log to find.
    pub fn begin_tool_call(&mut self, at_ms: u64, tool: &str, command: &str, cap: Cap) -> Result<(), KernelError> {
        self.gate()?;
        self.spend()?;
        match self.policy.decide(cap) {
            Decision::Allow => {}
            Decision::Deny(reason) => {
                let _ = self.chain.begin(at_ms, "tool.refused", &format!("{} {} ({})", tool, command, reason));
                return Err(KernelError::Denied(reason));
            }
            Decision::Ask(reason) => {
                let _ = self.chain.begin(at_ms, "tool.refused", &format!("{} {} ({})", tool, command, reason));
                return Err(KernelError::NeedsApproval(reason));
            }
        }
        self.chain
            .begin(at_ms, "tool.intent", &format!("{} {}", tool, command))
            .map_err(KernelError::Audit)?;
        Ok(())
    }

    /// How the call ended. `outcome` is one of the words used elsewhere: done, failed.
    pub fn end_tool_call(&mut self, at_ms: u64, tool: &str, outcome: &str) {
        let _ = self.chain.begin(at_ms, &format!("tool.{}", outcome), tool);
    }

    /// The folder line, without the policy and without a record: used for the paths a tool is about to be given.
    /// They are checked before the call, so a tool is never handed a path the app would have refused itself.
    pub fn admit_path(&self, requested: &str) -> Result<String, KernelError> {
        let admitted = self.jail.admit(requested).map_err(KernelError::Jail)?;
        // A tool is a program this app did not write, and a lent folder is somebody else's paperwork. A tool that
        // wants to work in the workspace is the only shape of that which was ever asked for, so a path into a lent
        // folder is refused here rather than being left to the manifest to promise not to write.
        if admitted.is_lent() {
            return Err(KernelError::LentReadOnly);
        }
        Ok(admitted.joined)
    }

    /// Take back the most recent write that has not already been taken back.
    ///
    /// Undo is a write, so it goes through the same gate, the same policy and the same record. It is not a way
    /// around anything: an agent whose write permission has since been removed cannot undo with it.
    pub fn undo_last(&mut self, at_ms: u64) -> Result<Undone, KernelError> {
        self.gate()?;
        self.spend()?;
        let Some(entry) = self.journal.last_live() else {
            let _ = self.chain.begin(at_ms, "undo.refused", "there is nothing left to take back");
            return Err(KernelError::NothingToUndo);
        };
        self.chain
            .begin(at_ms, "undo.intent", &format!("{} {}", entry.id, entry.summary()))
            .map_err(KernelError::Audit)?;

        // The path is admitted again rather than trusted from the record: the folder may have been re-rooted or the
        // policy tightened since the write, and undo does not get to ignore that.
        let joined = match self.admit(&entry.path, Cap::Write) {
            Ok(joined) => joined,
            Err(error) => {
                let _ = self.chain.finish(at_ms, "undo.refused", error.code());
                return Err(error);
            }
        };

        let plan = match self.journal.restore_plan(&entry.id) {
            Ok(plan) => plan,
            Err(reason) => {
                let _ = self.chain.finish(at_ms, "undo.failed", &reason);
                return Err(KernelError::Journal(reason));
            }
        };

        let outcome: Result<Undone, KernelError> = match plan {
            proxtrace_journal::Restore::Remove => match self.platform.remove(&joined) {
                Ok(()) => Ok(Undone { path: entry.path.clone(), removed: true, bytes: 0 }),
                Err(reason) => Err(KernelError::platform_or_missing(reason)),
            },
            proxtrace_journal::Restore::Move { from, size, hash } => {
                // The file is read from where the move left it, checked against what was recorded, and then put back
                // under its old name. Reading first means a file that has changed since cannot be moved back as if it
                // had not.
                let bytes = match self.platform.read_guarded(&joined, &|resolved| self.jail.contains_final(resolved)) {
                    Ok(bytes) => bytes,
                    Err(GuardedError::Outside) => {
                        let _ = self.chain.finish(at_ms, "undo.refused", "resolved outside the workspace");
                        return Err(KernelError::OutsideRoot);
                    }
                    Err(_) => {
                        let reason = "the file that was moved is not there any more, so it cannot be put back";
                        let _ = self.chain.finish(at_ms, "undo.refused", reason);
                        return Err(KernelError::platform_or_missing(reason.to_string()));
                    }
                };
                let digest = proxtrace_journal::hash_of(&bytes);
                if bytes.len() as u64 != size || digest != hash {
                    let reason = "the file has changed since it was moved, so it was not put back";
                    let _ = self.chain.finish(at_ms, "undo.refused", reason);
                    return Err(KernelError::Journal(reason.to_string()));
                }
                let back = match self.admit(&from, Cap::Write) {
                    Ok(joined) => joined,
                    Err(error) => {
                        let _ = self.chain.finish(at_ms, "undo.refused", error.code());
                        return Err(error);
                    }
                };
                match self.platform.write_guarded(&back, &bytes, &|resolved| self.jail.contains_final(resolved)) {
                    Ok(()) => {}
                    Err(GuardedError::Outside) => return Err(KernelError::OutsideRoot),
                    Err(GuardedError::Io(reason)) => return Err(KernelError::platform_or_missing(reason)),
                    Err(GuardedError::Missing) => return Err(KernelError::Missing),
                    Err(GuardedError::Os(code)) => {
                        return Err(KernelError::platform_or_missing(format!("system error {}", code)))
                    }
                }
                match self.platform.remove(&joined) {
                    Ok(()) => Ok(Undone { path: from.clone(), removed: false, bytes: size }),
                    Err(reason) => Err(KernelError::platform_or_missing(reason)),
                }
            }
            proxtrace_journal::Restore::Write(bytes) => {
                let len = bytes.len() as u64;
                match self.platform.write_guarded(&joined, &bytes, &|resolved| self.jail.contains_final(resolved)) {
                    Ok(()) => Ok(Undone { path: entry.path.clone(), removed: false, bytes: len }),
                    Err(GuardedError::Outside) => Err(KernelError::OutsideRoot),
                    Err(GuardedError::Io(reason)) => Err(KernelError::platform_or_missing(reason)),
                    Err(GuardedError::Missing) => Err(KernelError::Missing),
                    Err(GuardedError::Os(code)) => Err(KernelError::platform_or_missing(format!("system error {}", code))),
                }
            }
        };

        match outcome {
            Ok(undone) => {
                // Marked only after the file is back, so a crash in between leaves an entry that can be tried again.
                if let Err(reason) = self.journal.mark_undone(&entry.id) {
                    let _ = self.chain.finish(at_ms, "undo.failed", &reason);
                    return Err(KernelError::Journal(reason));
                }
                let _ = self.chain.finish(
                    at_ms,
                    "undo.done",
                    &format!("{} {} ({})", entry.id, undone.path, if undone.removed { "removed" } else { "restored" }),
                );
                Ok(undone)
            }
            Err(error) => {
                let _ = self.chain.finish(at_ms, "undo.failed", error.code());
                Err(error)
            }
        }
    }

    pub fn journal(&self) -> &proxtrace_journal::Journal {
        &self.journal
    }

    fn spend(&mut self) -> Result<(), KernelError> {
        if self.budget == 0 {
            return Err(KernelError::BudgetExhausted);
        }
        self.budget -= 1;
        self.ops += 1;
        Ok(())
    }

    pub fn remaining(&self) -> u32 {
        self.budget
    }
}
