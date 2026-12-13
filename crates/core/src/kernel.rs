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

/// What a folder delete took with it, and how much of it there was. The counts are the answer rather than decoration:
/// a delete is the one act that cannot be taken back, so "12 files, 3 folders, 4096 bytes" is what a person reads to
/// know that what they meant to lose is what they lost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeGone {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
}

/// One entry the walk found: where it is, what it is, and how much of it there is.
struct Entry {
    relative: String,
    joined: String,
    is_dir: bool,
    bytes: u64,
}

/// "1 entry", "3 entries", and the same for files and folders. One counter so the counting sentence reads like a
/// sentence whether it is about one file or twelve.
fn count_words(count: usize, one: &str, many: &str) -> String {
    format!("{} {}", count, if count == 1 { one } else { many })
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

    /// Whether something is there, and distinctly not "whether it can be read". The write path used to need the
    /// difference to decide what an undo would restore; it still needs it, because a path that exists and cannot be
    /// read is a reason not to write at all rather than a file to create.
    fn exists(&self, absolute: &str) -> Result<bool, String> {
        match std::fs::metadata(native(absolute)) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.kind().to_string()),
        }
    }

    /// Size and kind of whatever is at a path, without reading it. Separate from `read` because an agent asking
    /// "how big is this" should not pull a hundred megabytes through the session to find out.
    fn metadata(&self, absolute: &str) -> Result<Info, String> {
        let meta = std::fs::metadata(native(absolute)).map_err(|e| e.kind().to_string())?;
        Ok(Info { size: meta.len(), is_dir: meta.is_dir() })
    }

    /// Make a folder, and anything missing above it. The caller has already checked that the path is inside the
    /// workspace; this is the act, not the decision.
    fn create_dir(&self, absolute: &str) -> Result<(), String> {
        std::fs::create_dir_all(native(absolute)).map_err(|e| e.kind().to_string())
    }

    /// Remove a file. Undoing a write that created a file means taking it away again. Removing a path removes the
    /// entry itself rather than following it, so this cannot be used to delete something outside by pointing at it.
    fn remove(&self, absolute: &str) -> Result<(), String> {
        std::fs::remove_file(native(absolute)).map_err(|e| e.kind().to_string())
    }

    /// Remove a folder that is empty. Its own call because asking `remove_file` to take a folder away answers with a
    /// machine error on every platform, and the refusal an agent gets has to be about the folder.
    fn remove_dir(&self, absolute: &str) -> Result<(), String> {
        std::fs::remove_dir(native(absolute)).map_err(|e| e.kind().to_string())
    }

    /// Whether the entry at this path is a link, a junction or another reparse point — asked without following it.
    ///
    /// A walk that followed one would delete whatever is on the other side, which may be outside the folder: the same
    /// class of mistake as a path that climbs out, arrived at from a different direction. Windows reports junctions and
    /// mount points as reparse points rather than as symlinks, which is why that build overrides this.
    fn is_link(&self, absolute: &str) -> Result<bool, String> {
        let meta = std::fs::symlink_metadata(native(absolute)).map_err(|e| e.kind().to_string())?;
        Ok(meta.file_type().is_symlink())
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
    /// A refusal this build decided on with a sentence worth reading and a code of its own, rather than a policy or a
    /// jail answer. The folder deletes need several of these — not empty, not a folder, the count does not match — and
    /// each one tells an agent something different about what to do next, which is the whole reason codes exist.
    Refused { code: &'static str, detail: String },
    /// A link or a junction inside the folder being deleted. Refused rather than skipped, because a walk that steps
    /// over one leaves a folder behind after "delete the folder" was told it had succeeded.
    LinkRefused(String),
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
            KernelError::LentReadOnly => "px1.jail.lent_read_only",
            KernelError::EmptyNeedle => "px1.search.empty",
            KernelError::Missing => "px1.fs.not_found",
            KernelError::Env(refusal) => refusal.code(),
            KernelError::WouldOverwrite => "px1.fs.exists",
            KernelError::Ambiguous(_) => "px1.fs.no_single_match",
            KernelError::Refused { code, .. } => code,
            KernelError::LinkRefused(_) => "px1.fs.link_refused",
        }
    }
}

pub struct Kernel {
    jail: Jail,
    policy: Policy,
    chain: Chain,
    platform: Box<dyn Platform>,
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
        ) -> Self {
        Kernel { jail, policy, chain, platform, state: State::Unpaired, budget, ops: 0 }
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
    /// A move is a write to two paths, so it is admitted twice and refused if the destination is already there. There
    /// is no undo behind it: once this returns, the old name is gone.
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

    /// Delete one file. Nothing puts the bytes back any more: they are read first only so the answer can say how many
    /// of them went. The `delete` row of the policy is the whole of the protection, which is why it starts at `deny`.
    pub fn delete(&mut self, at_ms: u64, requested: &str) -> Result<u64, KernelError> {
        self.gate()?;
        self.spend()?;
        let joined = self.admit_logged(at_ms, "delete", requested, Cap::Delete)?;
        // O-8: a folder used to be answered with "there is nothing readable there", which is true about the read and
        // misleading about the cause — an agent reads that as "this path is not a file" and tries another spelling
        // rather than learning that folders have their own two tools.
        if let Ok(info) = self.platform.metadata(&joined) {
            if info.is_dir {
                let entries = self.platform.list(&joined).map(|list| list.len()).unwrap_or(0);
                let reason = format!(
                    "that is a folder: {}. fs.rmdir removes an empty one, and fs.delete_tree removes one with things in it",
                    count_words(entries, "entry", "entries")
                );
                let _ = self.chain.begin(at_ms, "delete.refused", &format!("{} ({})", reason, requested));
                return Err(KernelError::Refused { code: "px1.fs.is_a_folder", detail: reason });
            }
        }
        self.chain
            .begin(at_ms, "delete.intent", requested)
            .map_err(KernelError::Audit)?;

        // The bytes are read before the file is removed so the answer can say how many were lost. They are not kept.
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
        if let Err(reason) = self.platform.remove(&joined) {
            let _ = self.chain.finish(at_ms, "delete.failed", &reason);
            return Err(KernelError::platform_or_missing(reason));
        }
        let _ = self.chain.finish(at_ms, "delete.done", requested);
        Ok(previous.len() as u64)
    }

    /// Remove a folder that is empty.
    ///
    /// The smallest of the three delete acts and the one scripts need most: one path, one record line, and nothing it
    /// can take with it. Razor thin on purpose — a folder with anything in it is refused with the count, because
    /// "nothing happened" and "everything happened" should not be one keypress apart.
    pub fn remove_dir(&mut self, at_ms: u64, requested: &str) -> Result<(), KernelError> {
        self.gate()?;
        self.spend()?;
        let joined = self.admit_logged(at_ms, "rmdir", requested, Cap::Delete)?;
        let admitted = self.jail.admit(requested).map_err(KernelError::Jail)?;
        if admitted.is_root() {
            let reason = "that is the folder this session works in, and a session does not remove the folder it was given";
            let _ = self.chain.begin(at_ms, "rmdir.refused", reason);
            return Err(KernelError::Refused { code: "px1.fs.root", detail: reason.to_string() });
        }
        match self.platform.metadata(&joined) {
            Ok(info) if info.is_dir => {}
            Ok(_) => {
                let reason = "there is a file at that path. fs.delete removes a file, and fs.rmdir removes a folder";
                let _ = self.chain.begin(at_ms, "rmdir.refused", reason);
                return Err(KernelError::Refused { code: "px1.fs.not_a_folder", detail: reason.to_string() });
            }
            Err(reason) => {
                let _ = self.chain.begin(at_ms, "rmdir.refused", &reason);
                return Err(KernelError::platform_or_missing(reason));
            }
        }
        let entries = match self.platform.list(&joined) {
            Ok(entries) => entries,
            Err(reason) => {
                let _ = self.chain.begin(at_ms, "rmdir.refused", &reason);
                return Err(KernelError::platform_or_missing(reason));
            }
        };
        if !entries.is_empty() {
            let reason = format!(
                "that folder has things in it: {}. fs.delete_tree removes a folder and everything in it, and it is a separate permission",
                count_words(entries.len(), "entry", "entries")
            );
            let _ = self.chain.begin(at_ms, "rmdir.refused", &format!("{} ({})", reason, requested));
            return Err(KernelError::Refused { code: "px1.fs.not_empty", detail: reason });
        }
        self.chain.begin(at_ms, "rmdir.intent", requested).map_err(KernelError::Audit)?;
        match self.platform.remove_dir(&joined) {
            Ok(()) => {
                let _ = self.chain.finish(at_ms, "rmdir.done", requested);
                Ok(())
            }
            Err(reason) => {
                let _ = self.chain.finish(at_ms, "rmdir.failed", &reason);
                Err(KernelError::Platform(reason))
            }
        }
    }

    /// Remove a folder and everything in it, refusing unless the caller has said how much it believes is there.
    ///
    /// This is the largest irreversible act in the program, and three promises collide at it:
    ///
    /// 1. **every change is recorded before it happens** — so the walk writes one `delete.intent` line per file, not
    ///    one line for the folder. A record that says "a folder went" and cannot say what was in it answers nothing;
    /// 2. **nothing is taken back afterwards** — so `expect` is the safety, not an undo. The caller states the number
    ///    of entries it believes are below the folder, the walk counts them, and a mismatch is a refusal. A folder that
    ///    grew since it was listed is then a refusal rather than a surprise;
    /// 3. **a path that leaves the folder is refused** — so a link or junction is refused rather than followed, and
    ///    every path in the walk is admitted on its own through the jail and checked against the policy's grants.
    ///
    /// The walk is not atomic and does not pretend to be. If something goes while it is running, the act stops, the
    /// record says which entries are gone, and the answer says so too.
    pub fn delete_tree(&mut self, at_ms: u64, requested: &str, expect: u64) -> Result<TreeGone, KernelError> {
        self.gate()?;
        self.spend()?;
        let joined = self.admit_logged(at_ms, "delete_tree", requested, Cap::DeleteTree)?;
        let admitted = self.jail.admit(requested).map_err(KernelError::Jail)?;
        if admitted.is_root() {
            let reason = "that is the folder this session works in, and a session does not remove the folder it was given";
            let _ = self.chain.begin(at_ms, "delete_tree.refused", reason);
            return Err(KernelError::Refused { code: "px1.fs.root", detail: reason.to_string() });
        }
        match self.platform.metadata(&joined) {
            Ok(info) if info.is_dir => {}
            Ok(_) => {
                let reason = "there is a file at that path. fs.delete removes one file, and fs.delete_tree removes a folder";
                let _ = self.chain.begin(at_ms, "delete_tree.refused", reason);
                return Err(KernelError::Refused { code: "px1.fs.not_a_folder", detail: reason.to_string() });
            }
            Err(reason) => {
                let _ = self.chain.begin(at_ms, "delete_tree.refused", &reason);
                return Err(KernelError::platform_or_missing(reason));
            }
        }

        // Count first, so a stale number costs a refusal rather than a folder.
        let mut found: Vec<Entry> = Vec::new();
        self.walk(&joined, &admitted.relative, &mut found, 0)?;
        let files = found.iter().filter(|entry| !entry.is_dir).count() as u64;
        let folders = found.iter().filter(|entry| entry.is_dir).count() as u64;
        let wanted = files + folders;
        if wanted != expect {
            let reason = format!(
                "you said {} below {}, and there are {}: {} and {}. nothing was deleted",
                count_words(expect as usize, "entry", "entries"),
                if admitted.relative.is_empty() { "the folder" } else { &admitted.relative },
                count_words(wanted as usize, "entry", "entries"),
                count_words(files as usize, "file", "files"),
                count_words(folders as usize, "folder", "folders")
            );
            let _ = self.chain.begin(at_ms, "delete_tree.refused", &format!("{} ({})", reason, requested));
            return Err(KernelError::Refused { code: "px1.fs.count_mismatch", detail: reason });
        }

        let bytes: u64 = found.iter().map(|entry| entry.bytes).sum();
        self.chain
            .begin(
                at_ms,
                "delete_tree.intent",
                &format!(
                    "{} ({}, {} and {})",
                    requested,
                    count_words(wanted as usize, "entry", "entries"),
                    count_words(files as usize, "file", "files"),
                    count_words(folders as usize, "folder", "folders")
                ),
            )
            .map_err(KernelError::Audit)?;

        // Files first, each with its own intent line, in the order the walk found them.
        let mut gone_files = 0u64;
        for entry in found.iter().filter(|entry| !entry.is_dir) {
            self.chain.begin(at_ms, "delete.intent", &entry.relative).map_err(KernelError::Audit)?;
            match self.platform.remove(&entry.joined) {
                Ok(()) => {
                    let _ = self.chain.finish(at_ms, "delete.done", &entry.relative);
                    gone_files += 1;
                }
                Err(reason) => {
                    let _ = self.chain.finish(at_ms, "delete.failed", &format!("{} ({})", entry.relative, reason));
                    let detail = format!(
                        "{} and then {} could not be removed: {}. the rest of the folder is still there, and the record says which entries are gone",
                        if gone_files == 1 { "1 entry was removed".to_string() } else { format!("{} entries were removed", gone_files) },
                        entry.relative,
                        reason
                    );
                    let _ = self.chain.finish(at_ms, "delete_tree.failed", &detail);
                    return Err(KernelError::Refused { code: "px1.fs.tree_partial", detail });
                }
            }
        }
        // Then the folders, deepest first, so each one is empty by the time it is asked to go.
        for entry in found.iter().filter(|entry| entry.is_dir).rev() {
            if let Err(reason) = self.platform.remove_dir(&entry.joined) {
                let detail = format!(
                    "every file went, and then the folder {} could not be removed: {}",
                    entry.relative, reason
                );
                let _ = self.chain.finish(at_ms, "delete_tree.failed", &detail);
                return Err(KernelError::Refused { code: "px1.fs.tree_partial", detail });
            }
        }
        let _ = self.platform.remove_dir(&joined);
        let _ = self.chain.finish(
            at_ms,
            "delete_tree.done",
            &format!(
                "{} ({}, {}, {} bytes)",
                requested,
                count_words(files as usize, "file", "files"),
                count_words(folders as usize, "folder", "folders"),
                bytes
            ),
        );
        Ok(TreeGone { files, folders, bytes })
    }

    /// One folder of a tree delete: every entry below it, checked as it is found.
    ///
    /// A link stops the whole act rather than being skipped, and so does a path the policy's grants protect — a folder
    /// whose `docs` is read only is not a folder a tree delete may take, whatever the row above it says.
    fn walk(&self, joined: &str, relative: &str, out: &mut Vec<Entry>, depth: usize) -> Result<(), KernelError> {
        if depth > 64 {
            let detail = format!("{} is more than 64 folders deep, so the walk stopped there", relative);
            return Err(KernelError::Refused { code: "px1.fs.too_deep", detail });
        }
        let names = match self.platform.list(joined) {
            Ok(names) => names,
            Err(reason) => return Err(KernelError::platform_or_missing(reason)),
        };
        for name in names {
            let child_relative = if relative.is_empty() { name.clone() } else { format!("{}\\{}", relative, name) };
            let child_joined = format!("{}\\{}", joined.trim_end_matches(['\\', '/']), name);
            // Each entry goes through the jail on its own, so a name the jail would refuse is refused here rather
            // than acted on because its parent happened to be admitted.
            let checked = self.jail.admit(&child_relative).map_err(KernelError::Jail)?;
            if self.platform.is_link(&child_joined).unwrap_or(false) {
                let detail = format!(
                    "{} is a link or a junction. following one could delete outside the folder, so nothing was deleted",
                    checked.relative
                );
                return Err(KernelError::LinkRefused(detail));
            }
            let info = match self.platform.metadata(&child_joined) {
                Ok(info) => info,
                Err(reason) => return Err(KernelError::platform_or_missing(reason)),
            };
            if !self.policy.decide_path(Cap::Delete, &checked.relative).is_allow() {
                let detail = format!(
                    "the policy has a rule about {} that is not an allow, and a folder delete does not go through it. nothing was deleted",
                    checked.relative
                );
                return Err(KernelError::Refused { code: crate::wire::codes::POLICY_DENIED, detail });
            }
            out.push(Entry {
                relative: checked.relative.clone(),
                joined: child_joined.clone(),
                is_dir: info.is_dir,
                bytes: if info.is_dir { 0 } else { info.size },
            });
            if info.is_dir {
                self.walk(&child_joined, &checked.relative, out, depth + 1)?;
            }
        }
        Ok(())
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
