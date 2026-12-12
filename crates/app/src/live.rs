//! The running session, seen from the person's side.
//!
//! One object holds everything that is live: the server, the tunnel, the tail of the record, the pairing code, the
//! policy in force. Both ways of watching it are built on this. The screen draws it, and `serve` prints it, and
//! neither of them owns any state of its own, which is why they cannot disagree about what is happening.
//!
//! The keys are deliberately few. Everything the app can do to a session from the keyboard is here, and there is no
//! key that widens anything without saying so on screen afterwards.

use crate::feed::{Line as RecordLine, Tail};
use crate::handoff;
use crate::settings::{self, Settings, WorkspacePolicy, ENFORCED};
use crate::fetch::{self, Helper, Progress};
use crate::toolbox_folder;
use std::path::Path;
use proxtrace_screen::hint::HintBox;
use proxtrace_screen::{FeedLine, JournalRow, Key, PolicyRow, RowState, Screen, SettingRow, Tab, View};
use proxtrace_server::pairing::Notice;
use proxtrace_server::Server;
use proxtrace_tunnel::{ProcessLauncher, Supervisor, TunnelEvent};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How many lines of the record the screen keeps. A session that fills this up is one where the file is the record
/// and the screen is a window onto it, which is the arrangement the whole app is built around.
const FEED_LIMIT: usize = 400;

/// What a line being typed on the Policy tab will become.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typing {
    /// A path inside the folder, with the read and write it will start with.
    Grant { text: String, read: bool, write: bool },
    /// A pattern to keep out of the agent's reach.
    KeptOut(String),
    /// A release key's fingerprint, typed out in full because a key change is one deliberate act.
    Fingerprint(String),
    /// A file to import a policy or a machine's settings from.
    ImportPath(String),
    /// The word that has to be typed before everything this program keeps is deleted.
    Uninstall(String),
}

impl Typing {
    /// The line the bottom of the window shows while something is being typed, cursor and all.
    pub fn line(&self) -> String {
        match self {
            Typing::Grant { text, read, write } => format!(
                "a path inside the folder: {}_   ({}  enter to add, escape to cancel)",
                text,
                said(*read, *write)
            ),
            Typing::KeptOut(text) => format!("a pattern to keep out: {}_   (enter to add, escape to cancel)", text),
            Typing::Fingerprint(text) => format!(
                "the fingerprint of the key to accept: {}_   (enter to accept it, escape to leave things alone)",
                text
            ),
            Typing::ImportPath(text) => {
                format!("a file to import from: {}_   (enter to read it, escape to cancel)", text)
            }
            Typing::Uninstall(text) => format!(
                "type uninstall and press enter to delete everything this program keeps: {}_   (escape keeps it)",
                text
            ),
        }
    }
}

/// Which row of the Policy tab the cursor is on, since the tab is one list of three kinds of thing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyRowRef {
    Capability(&'static str),
    Grant(usize),
    KeptOut(usize),
}

/// `read and write`, `read`, `write`, or the awkward truth.
fn said(read: bool, write: bool) -> &'static str {
    match (read, write) {
        (true, true) => "read and write",
        (true, false) => "read only",
        (false, true) => "write only",
        (false, false) => "nothing at all",
    }
}

pub struct Live {
    pub server: Arc<Mutex<Server>>,
    pub notices: Receiver<Notice>,
    pub supervisor: Option<Supervisor<ProcessLauncher>>,
    pub feed: Vec<FeedLine>,
    pub tail: Tail,
    pub app_dir: PathBuf,
    pub workspace: String,
    /// The session id from the server: every request an agent makes after pairing is signed with it, so the window has
    /// to be able to show it. It is the one fact an agent cannot work out for itself.
    pub session: String,
    pub settings: Settings,
    pub policy: WorkspacePolicy,
    pub code: Option<String>,
    pub address: Option<String>,
    pub tunnel: String,
    pub tools: Vec<(String, String)>,
    /// The line at the bottom: what just happened, until the keys come back.
    pub hint: HintBox,
    pub tab: Tab,
    pub selected: usize,
    /// Where the last problem report went, if one has been written this session.
    pub reported: Option<PathBuf>,
    /// The contents of the tools folder, as last read. Refreshed by `r` and once when the session starts.
    pub tool_rows: Vec<proxtrace_screen::ToolRow>,
    /// Whether there is a tunnel helper, and a fetch of one while it is running.
    pub helper: Helper,
    /// What the jail keeps out: the person's policy list with the folder's own `.harnessignore` merged into it. This
    /// is the list the kernel is given, so the two can never drift apart.
    pub ignoring: Vec<String>,
    /// What the folder's ignore file said, so the Policy tab can show that it was read.
    pub folder_ignores: crate::workspace_ignore::FromFile,
    /// One line about the folders lent to this session, in the words the policy tab uses.
    pub lent_note: String,
    /// The note last handed over: on the clipboard, in the record, and available again on `c`.
    pub handoff_note: String,
    /// A line being typed on the Policy tab: which list it will go into, and what has been typed so far. `None` when
    /// nothing is being typed, which is most of the time.
    pub typing: Option<Typing>,
    /// The lent folders as read, so the kernel can be given exactly what the line above describes.
    pub lent: crate::lend::Parsed,
    fetching: Option<std::sync::mpsc::Receiver<Progress>>,
    /// Lines for the printed mode. The screen ignores them: it has the same facts, arranged.
    pub output: Vec<String>,
    pub done: bool,
    local: String,
    handoff_printed: bool,
}

impl Live {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        server: Arc<Mutex<Server>>,
        notices: Receiver<Notice>,
        supervisor: Option<Supervisor<ProcessLauncher>>,
        app_dir: PathBuf,
        workspace: String,
        session: String,
        settings: Settings,
        policy: WorkspacePolicy,
        tools: Vec<(String, String)>,
        audit_path: PathBuf,
        local: String,
        started_ms: u64,
    ) -> Live {
        // A session with no tunnel still has an address, and it is this machine. Saying so once at the start means
        // nobody waits for an agent that cannot arrive.
        let local_only = supervisor.is_none();
        let mut live = Live {
            server,
            notices,
            supervisor,
            feed: Vec::new(),
            tail: Tail::new(audit_path, started_ms),
            app_dir,
            workspace,
            session,
            settings,
            policy,
            code: None,
            address: None,
            tunnel: if local_only { "none".to_string() } else { "starting".to_string() },
            tools,
            hint: HintBox::default(),
            tab: Tab::Session,
            selected: 0,
            reported: None,
            tool_rows: Vec::new(),
            helper: Helper::None,
            ignoring: Vec::new(),
            folder_ignores: crate::workspace_ignore::FromFile::default(),
            lent_note: String::new(),
            handoff_note: String::new(),
            typing: None,
            lent: crate::lend::Parsed { lent: Vec::new(), refused: Vec::new() },
            fetching: None,
            output: Vec::new(),
            done: false,
            local,
            handoff_printed: false,
        };
        live.refresh_ignores();
        // The tools tab has something to show before a key is pressed. Cheap: no program is started for this.
        live.rescan_tools();
        live.helper = fetch::status(&live.app_dir);
        live
    }

    /// Re-read the folder's ignore file and rebuild the one list the jail uses. Called at the start and whenever the
    /// person changes the policy, so a file added to the folder mid-session takes effect without a restart.
    pub fn refresh_ignores(&mut self) {
        self.folder_ignores = crate::workspace_ignore::read(std::path::Path::new(&self.workspace));
        self.ignoring = crate::workspace_ignore::merge(&self.policy.ignore, &self.folder_ignores);
        let lent = crate::lend::parse(&self.policy.lend, &self.workspace);
        self.lent_note = lent.summary();
        self.lent = lent;
    }

    fn lock(&self) -> MutexGuard<'_, Server> {
        self.server.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Everything that has to happen between two frames: notices from the wire, events from the tunnel, and new
    /// lines in the record.
    pub fn pump(&mut self) {
        // A hint is a moment, not a mode: after a few seconds the keys come back to the line. Unless somebody is
        // typing, in which case the line is theirs and it stays until they finish.
        if self.typing.is_none() {
            self.hint.age();
        }
        self.poll_helper();
        self.pump_notices();
        self.pump_tunnel();
        // With no helper there is no address to wait for, and waiting for one would mean a person who is already
        // reachable hears nothing. The local address is the note, and it is made once, the same way a tunnel address is.
        // A helper can take seconds to announce an address and can fail to announce one at all, so the note is made
        // for the local address first: it is true, it is usable from this machine, and when a tunnel address does
        // arrive the note is made again for that. Waiting for one would mean a person with no tunnel hears nothing.
        if !self.handoff_printed && self.address.is_none() && self.code.is_none() {
            self.handoff_printed = true;
            // The address is set as well as the note, so the screen says the same thing the clipboard does: this is
            // where the agent has to be sent, and it is this machine's own address rather than nothing.
            self.address = Some(self.local.clone());
            self.hand_over();
        }
        self.pump_record();
    }

    /// Make the note for whoever is about to be let in, print it, and put it where a person can paste it.
    ///
    /// Two notes: an agent that has never been here needs the shape of the whole thing, and a folder that has admitted
    /// an agent before is a reconnect — the endpoint is the same and the session id is not, which is the one sentence
    /// that matters to somebody whose last signature has just stopped verifying.
    fn hand_over(&mut self) {
        let address = match &self.address {
            Some(address) => address.clone(),
            None => self.local.clone(),
        };
        // Loopback is the one thing a note must not get wrong: an agent told it can reach this from anywhere will
        // wait forever. So the note says which it is by looking at the address it is naming, not at configuration.
        let local_only = self.address.as_deref().map(|address| address == self.local).unwrap_or(true);
        let returning = crate::paths::load_paired(&self.app_dir).map(|(name, _)| name);
        self.handoff_note = match &returning {
            Some(name) => handoff::again(&address, &self.tools, local_only, name),
            None => handoff::text(&address, &self.tools, local_only),
        };

        // The app copies it; the person pastes. This is the window doing something for the person in front of it, not
        // a capability an agent has: `clip.write` is still not built and still does not answer.
        let copied = proxtrace_platform::clipboard::set_text(&self.handoff_note);
        self.output.push(if copied {
            format!(
                "handoff: the note is on the clipboard{}. paste it to the agent, then read it the code when it asks.",
                if returning.is_some() { ", the reconnect one" } else { "" }
            )
        } else {
            format!(
                "handoff: the note is below{}. nothing could be copied on this machine, so select it and copy it by hand.",
                if returning.is_some() { ", the reconnect one" } else { "" }
            )
        });
        self.hint.set(if copied {
            "the note is on the clipboard. paste it to the agent; it will ask you for the code."
        } else {
            "the note is on the screen below; it could not be copied. select it and copy it."
        });
        self.output.push("handoff: everything below is for the agent. paste it as it is.".to_string());
        for line in self.handoff_note.lines() {
            self.output.push(line.to_string());
        }
    }

    /// What a tool started from this window may use. Read from the machine's settings every time rather than kept as a
    /// copy, so a limit changed in the settings file applies to the next program that starts rather than the next
    /// launch of the app.
    fn limits(&self) -> proxtrace_platform::limits::JobLimits {
        self.settings.limits.to_job_limits()
    }

    fn pump_notices(&mut self) {
        while let Ok(notice) = self.notices.try_recv() {
            match notice {
                Notice::Asking { name, code } => {
                    self.code = Some(code.clone());
                    self.hint.set(format!("{} is asking. read the code out to it.", name));
                    self.output.push(format!("pairing: {} is asking. the code is {}", name, code));
                    self.output
                        .push("pairing: read that code to the agent you are talking to. nobody is admitted yet.".to_string());
                    // Somebody asking is the one event worth interrupting a person for: nothing else happens until a
                    // human answers. The sound is made only if the machine has been quiet for a while, and what
                    // happened is written down as well, because a person who is deaf in one ear and away from the
                    // desk should not have to guess whether anything was said.
                    // One switch for the sound, on the machine's settings: a person who has turned it off has said
                    // so, and an app that beeps anyway is not listening.
                    let said = if self.settings.sound {
                        proxtrace_platform::notice::tell().to_string()
                    } else {
                        "the sound is off, so nothing was heard. it is on the settings tab.".to_string()
                    };
                    self.output.push(format!("pairing: {}", said));
                }
                Notice::Refused { name, code } => {
                    self.hint.set(format!("{} was refused ({})", name, code));
                    self.output.push(format!("pairing: {} was refused ({})", name, code));
                }
                Notice::Paired { name, public } => {
                    self.code = None;
                    self.hint.set(format!("{} is in", name));
                    self.output.push(format!("paired: {}", name));
                    self.output.push("session: admitted".to_string());
                    match crate::paths::save_paired(&self.app_dir, &name, &public) {
                        Ok(()) => self
                            .output
                            .push(format!("pairing: remembered, so {} comes back next time", name)),
                        Err(reason) => self.output.push(format!("pairing: {}", reason)),
                    }
                }
            }
        }
    }

    fn pump_tunnel(&mut self) {
        let now = proxtrace_server::now_ms();
        let Some(supervisor) = self.supervisor.as_mut() else { return };
        for event in supervisor.poll(now) {
            match event {
                TunnelEvent::Address { url, .. } => {
                    self.tunnel = url.clone();
                    self.address = Some(url.clone());
                    self.output.push(format!("tunnel: {}", url));
                    // A new address is a new address, so the note is made again rather than edited. The session itself
                    // survives: the pairing is the agent's key, not the address.
                    self.handoff_printed = true;
                    self.hand_over();
                }
                TunnelEvent::Exited { code } => {
                    self.tunnel = "down".to_string();
                    self.output.push(format!("tunnel: helper stopped, code {:?}", code));
                }
                TunnelEvent::RestartScheduled { attempt, in_ms } => {
                    self.tunnel = format!("restart {} in {}s", attempt, in_ms / 1000);
                    self.output.push(format!("tunnel: restart {} in {} ms", attempt, in_ms));
                }
                TunnelEvent::GaveUp { reason } => {
                    self.tunnel = "gave up".to_string();
                    self.hint.set(format!("the tunnel gave up: {}", reason));
                    self.output.push(format!("tunnel: gave up, {}", reason));
                }
                TunnelEvent::Stopped => {
                    self.tunnel = "stopped".to_string();
                    self.output.push("tunnel: stopped".to_string());
                }
            }
        }
    }

    fn pump_record(&mut self) {
        for RecordLine { at_ms, kind, detail } in self.tail.read() {
            self.feed.push(FeedLine { at: self.tail.elapsed(at_ms), kind, detail });
        }
        if self.feed.len() > FEED_LIMIT {
            let extra = self.feed.len() - FEED_LIMIT;
            self.feed.drain(..extra);
        }
    }

    /// The note for the agent, for the printed mode. The screen shows the address instead and the note is written
    /// by hand from it.
    pub fn print_handoff_if_idle(&mut self) {
        // If the note has already been made — which happens as soon as a local address exists — there is nothing to
        // add, and printing a second header over the top of it would read as two different notes.
        if self.handoff_printed || self.supervisor.is_some() || !self.handoff_note.is_empty() {
            return;
        }
        self.handoff_printed = true;
        let address = self.local.clone();
        self.output.push("handoff: everything below is for the agent. paste it as it is.".to_string());
        for line in handoff::text(&address, &self.tools, true).lines() {
            self.output.push(line.to_string());
        }
    }

    pub fn undo(&mut self) {
        let now = proxtrace_server::now_ms();
        let outcome = {
            let server = self.lock();
            let mut kernel = server.kernel();
            kernel.undo_last(now)
        };
        match outcome {
            Ok(undone) => {
                self.hint.set(if undone.removed {
                    format!("took back the creation of {}", undone.path)
                } else {
                    format!("put {} back as it was", undone.path)
                });
            }
            Err(proxtrace_core::kernel::KernelError::NothingToUndo) => {
                self.hint.set("there is nothing left to take back");
            }
            Err(error) => self.hint.set(format!("{}: nothing was taken back", error.code())),
        }
    }

    /// Turn one capability on or off, save it, and put it into force. A policy that only existed on disk would be a
    /// setting that looks applied and is not.
    pub fn set_capability(&mut self, capability: &str, on: bool) {
        self.policy.set(capability, on);
        self.save_and_apply_policy();
        if self.hint.text().starts_with("not saved") {
            return;
        }
        self.hint.set(format!("{} is now {}", capability, if on { "allowed" } else { "not allowed" }));
    }

    /// Save the policy and put it into force. One function, because a policy that is only saved is a policy that looks
    /// applied and is not.
    fn save_and_apply_policy(&mut self) {
        if let Err(reason) = settings::save_policy(&self.app_dir, &self.workspace, &self.policy) {
            self.hint.set(format!("not saved: {}", reason));
            return;
        }
        self.refresh_ignores();
        self.apply_policy();
    }

    /// Put a path inside the folder into the policy, or change what may be done in it. A folder covers everything
    /// under it, which is what the kernel enforces and what the row means.
    pub fn grant(&mut self, path: &str, read: bool, write: bool) {
        let path = path.trim().trim_matches(['/', '\\']).to_string();
        if path.is_empty() {
            self.hint.set("a grant needs a path inside the folder");
            return;
        }
        // The path has to be there, because a grant on nothing describes nothing and would read as protection that
        // is not protecting anything.
        if !Path::new(&self.workspace).join(&path).exists() {
            self.hint.set(format!("{} is not in this folder, so a grant on it would describe nothing", path));
            return;
        }
        match self.policy.grants.iter_mut().find(|held| held.path == path) {
            Some(held) => {
                held.read = read;
                held.write = write;
            }
            None => self.policy.grants.push(settings::PathGrant { path: path.clone(), read, write }),
        }
        self.save_and_apply_policy();
        self.hint.set(format!("{} is {} inside this folder", path, said(read, write)));
    }

    /// Take a path grant away. The rows above decide again, which is the whole reason a grant is not a restriction.
    pub fn take_grant_back(&mut self, path: &str) {
        self.policy.grants.retain(|held| held.path != path);
        self.save_and_apply_policy();
        self.hint.set(format!("{} is decided by the rows above again", path));
    }

    /// Keep a pattern out of the agent's reach, or stop keeping it out.
    pub fn ignore(&mut self, pattern: &str, keep_out: bool) {
        let pattern = pattern.trim().to_string();
        if pattern.is_empty() {
            self.hint.set("a pattern is not an empty line");
            return;
        }
        self.policy.ignore.retain(|held| held != &pattern);
        if keep_out {
            self.policy.ignore.push(pattern.clone());
        }
        self.save_and_apply_policy();
        self.hint.set(if keep_out {
            format!("{} is kept out, and written down as kept out", pattern)
        } else {
            format!("{} is not kept out any more", pattern)
        });
    }

    /// Accept a new release key by hand, having typed its fingerprint out. The typing is the confirmation: this is
    /// the one act in the program that can turn a newer version into somebody else's program, and it should cost more
    /// than a keypress.
    fn accept_key(&mut self, typed: &str) {
        let wanted = crate::keys::tidy(typed);
        if !crate::keys::is_fingerprint(&wanted) {
            self.hint.set(format!("{} is not a fingerprint. they look like 4F2C 9AB1", wanted));
            return;
        }
        let seen = crate::keys::load(&self.app_dir);
        if seen.fingerprint.as_deref() == Some(wanted.as_str()) {
            self.hint.set(format!("{} is already the one this machine accepts. nothing changed.", wanted));
            return;
        }
        match crate::keys::remember(&self.app_dir, &wanted) {
            Ok(()) => {
                let replaced = seen.fingerprint.unwrap_or_else(|| "nothing".to_string());
                self.hint.set(format!("{} is now the key this machine accepts, in place of {}", wanted, replaced));
                self.output.push(format!("keys: {} accepted by hand, replacing {}", wanted, replaced));
            }
            Err(reason) => self.hint.set(format!("not saved: {}", reason)),
        }
    }

    /// Read a policy or a machine's settings out of a file. The rules are the ones the command line uses, including the
    /// one that matters most: a file with an unknown key is refused whole rather than half applied.
    fn import(&mut self, file: &str) {
        let path = std::path::Path::new(file);
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(reason) => {
                self.hint.set(format!("{} could not be read: {}", file, reason));
                return;
            }
        };
        let Ok(text) = String::from_utf8(bytes) else {
            self.hint.set(format!("{} is not text", file));
            return;
        };
        let report = match settings::import(&text, &self.settings, Some(&self.policy)) {
            Ok(report) => report,
            Err(reason) => {
                self.hint.set(format!("nothing was imported: {}", reason));
                return;
            }
        };
        let mut applied = Vec::new();
        if let Some(settings_now) = report.settings {
            self.settings = settings_now;
            if let Err(reason) = settings::save_settings(&self.app_dir, &self.settings) {
                self.hint.set(format!("the settings were read and not saved: {}", reason));
                return;
            }
            applied.push("the machine's settings".to_string());
        }
        if let Some(policy) = report.policy {
            self.policy = policy;
            self.save_and_apply_policy();
            applied.push("this folder's policy".to_string());
        }
        for line in &report.kept_mine {
            self.output.push(format!("import: kept mine: {}", line));
        }
        for line in &report.less_safe {
            self.output.push(format!("import: less safe: {}", line));
        }
        self.hint.set(if applied.is_empty() {
            "that file had nothing in it this build could apply".to_string()
        } else {
            format!("imported {}. the record says what changed.", applied.join(" and "))
        });
        self.output.push(format!(
            "import: {} (less safe: {}, kept mine: {})",
            file,
            report.less_safe.len(),
            report.kept_mine.len()
        ));
    }

    /// Write this machine's settings and this folder's policy to one file, in the app's own folder so an agent that can
    /// write the workspace cannot read or change it.
    fn export(&mut self) {
        let text = settings::export(&self.settings, Some(&self.policy));
        let name = format!("export-{}.json", proxtrace_server::now_ms());
        let path = self.app_dir.join(&name);
        match std::fs::write(&path, text) {
            Ok(()) => {
                self.hint.set(format!("written: {}. it holds no secrets, so it is safe to keep or share.", path.display()));
                self.output.push(format!("export: {}", path.display()));
            }
            Err(reason) => self.hint.set(format!("the file was not written: {}", reason)),
        }
    }

    /// Delete everything this program keeps, after the word has been typed. The window cannot draw after this, because
    /// the record it is reading is part of what goes; that is said on the line before it happens.
    fn uninstall(&mut self, typed: &str) {
        if typed.trim().to_lowercase() != "uninstall" {
            self.hint.set("that is not the word, so nothing was deleted");
            return;
        }
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(reason) => {
                self.hint.set(format!("this program cannot find itself: {}", reason));
                return;
            }
        };
        self.stop();
        match crate::removal::remove(&self.app_dir, &exe) {
            Ok(aside) => {
                self.output.push(format!("uninstall: everything this program keeps is gone. {}", aside.display()));
                self.done = true;
            }
            Err(reason) => {
                self.hint.set(format!(
                    "some of it could not be deleted ({}). run `proxtrace uninstall --yes` once this window is closed.",
                    reason
                ));
            }
        }
    }

    /// Flip read or write on the path the cursor is on. Only a path has these; the rows above are the folder-wide
    /// switch and are flipped with `r` and `w`.
    fn toggle_grant_flag(&mut self, reading: bool) {
        let Some(PolicyRowRef::Grant(index)) = self.policy_row() else {
            self.hint.set("put the cursor on a path first: up and down move, and `g` adds one");
            return;
        };
        let (path, read, write) = {
            let held = &mut self.policy.grants[index];
            if reading {
                held.read = !held.read;
            } else {
                held.write = !held.write;
            }
            (held.path.clone(), held.read, held.write)
        };
        self.grant(&path, read, write);
    }

    /// A key while a line is being typed. Enter commits it, escape abandons it, and everything else is text.
    fn type_key(&mut self, key: Key) {
        let Some(typing) = self.typing.clone() else { return };
        match key {
            Key::Interrupt => {
                self.typing = None;
                self.hint.set("nothing was added");
            }
            Key::Enter => {
                self.typing = None;
                match typing {
                    Typing::Grant { text, read, write } => self.grant(&text, read, write),
                    Typing::KeptOut(text) => self.ignore(&text, true),
                    Typing::Fingerprint(text) => self.accept_key(&text),
                    Typing::ImportPath(text) => self.import(&text),
                    Typing::Uninstall(text) => self.uninstall(&text),
                }
            }
            Key::Backspace => {
                let shorter = match &typing {
                    Typing::Grant { text, .. } => Typing::Grant {
                        text: text.chars().rev().skip(1).collect::<String>().chars().rev().collect(),
                        read: match typing {
                            Typing::Grant { read, .. } => read,
                            _ => true,
                        },
                        write: match typing {
                            Typing::Grant { write, .. } => write,
                            _ => true,
                        },
                    },
                    Typing::KeptOut(text) => {
                        Typing::KeptOut(text.chars().rev().skip(1).collect::<String>().chars().rev().collect())
                    }
                    Typing::Fingerprint(text) => {
                        Typing::Fingerprint(text.chars().rev().skip(1).collect::<String>().chars().rev().collect())
                    }
                    Typing::ImportPath(text) => {
                        Typing::ImportPath(text.chars().rev().skip(1).collect::<String>().chars().rev().collect())
                    }
                    Typing::Uninstall(text) => {
                        Typing::Uninstall(text.chars().rev().skip(1).collect::<String>().chars().rev().collect())
                    }
                };
                self.typing = Some(shorter);
            }
            Key::Character(c) => {
                let longer = match typing {
                    Typing::Grant { mut text, read, write } => {
                        text.push(c);
                        Typing::Grant { text, read, write }
                    }
                    Typing::KeptOut(mut text) => {
                        text.push(c);
                        Typing::KeptOut(text)
                    }
                    Typing::Fingerprint(mut text) => {
                        text.push(c);
                        Typing::Fingerprint(text)
                    }
                    Typing::ImportPath(mut text) => {
                        text.push(c);
                        Typing::ImportPath(text)
                    }
                    Typing::Uninstall(mut text) => {
                        text.push(c);
                        Typing::Uninstall(text)
                    }
                };
                self.typing = Some(longer);
            }
            _ => {}
        }
    }

    /// The row the cursor is on, in the Policy tab's one long list: a capability, a path, or a pattern.
    pub fn policy_row(&self) -> Option<PolicyRowRef> {
        let caps = settings::ENFORCED.len();
        if self.selected < caps {
            return Some(PolicyRowRef::Capability(settings::ENFORCED[self.selected].0));
        }
        let grants = self.selected - caps;
        if grants < self.policy.grants.len() {
            return Some(PolicyRowRef::Grant(grants));
        }
        let ignores = grants - self.policy.grants.len();
        if ignores < self.ignoring.len() {
            return Some(PolicyRowRef::KeptOut(ignores));
        }
        None
    }

    pub fn toggle_setting(&mut self, name: &str) {
        match name {
            "motion" => {
                self.settings.motion = !self.settings.motion;
                self.hint.set(format!("motion is {}", if self.settings.motion { "on" } else { "off" }));
            }
            "sound" => {
                self.settings.sound = !self.settings.sound;
                self.hint.set(if self.settings.sound {
                    "the sound is on: an agent asking to pair may make one, if the machine has been quiet"
                } else {
                    "the sound is off. an agent asking still writes the code on the screen and in the record"
                });
            }
            "privacy" => {
                self.settings.privacy = match self.settings.privacy {
                    settings::Privacy::Full => settings::Privacy::Redacted,
                    settings::Privacy::Redacted => settings::Privacy::Full,
                };
                self.hint.set(format!(
                    "privacy is {}. it applies to the next line written, not to the ones already there.",
                    self.settings.privacy.as_str()
                ));
            }
            _ => return,
        }
        if let Err(reason) = settings::save_settings(&self.app_dir, &self.settings) {
            self.hint.set(format!("not saved: {}", reason));
        }
    }

    /// Fetch the tunnel helper from inside the session, for the case where somebody picked a folder and only then
    /// found out that nothing outside this machine can reach them.
    pub fn fetch_helper(&mut self) {
        if self.fetching.is_some() {
            self.hint.set("the helper is already being fetched. it is about 55 MB.");
            return;
        }
        if self.helper.is_there() {
            self.hint.set("there is already a helper, so nothing was fetched.");
            return;
        }
        self.fetching = Some(fetch::spawn(self.app_dir.clone()));
        self.hint.set(
            "fetching Cloudflare's release for this platform, about 55 MB. the window keeps drawing; the tunnel starts on the next session, because this one was built without one.",
        );
    }

    fn poll_helper(&mut self) {
        let Some(receiver) = &self.fetching else { return };
        let mut finished = false;
        while let Ok(progress) = receiver.try_recv() {
            match progress {
                Progress::Reading { .. } | Progress::Read { .. } => {}
                Progress::Installed { version, blake3, bytes } => {
                    self.helper = fetch::status(&self.app_dir);
                    self.hint.set(format!("the tunnel helper is installed: {} ({} bytes, blake3 {}).", version, bytes, blake3));
                    finished = true;
                }
                Progress::Failed(reason) => {
                    self.hint.set(format!("the helper was not fetched: {}", reason));
                    finished = true;
                }
            }
        }
        if finished {
            self.fetching = None;
        }
    }

    /// Read the tools folder again. Cheap: it hashes the programs and reads the folder, and it only starts one when
    /// the tools tab is on screen, because describing a program means running it.
    pub fn rescan_tools(&mut self) {
        let describing = self.tab == Tab::Tools;
        let found = toolbox_folder::scan(&self.app_dir, Path::new(&self.workspace), describing, self.limits());
        let mut rows: Vec<proxtrace_screen::ToolRow> = proxtrace_core::caps::BUILTIN
            .iter()
            .map(|tool| proxtrace_screen::ToolRow {
                name: tool.name.to_string(),
                caps: tool.caps.iter().map(|cap| cap.as_str()).collect::<Vec<_>>().join(","),
                note: tool.summary.to_string(),
                state: proxtrace_screen::ToolState::Builtin,
            })
            .collect();
        for each in found {
            rows.push(proxtrace_screen::ToolRow {
                name: each.name.clone(),
                caps: String::new(),
                note: if each.summary.is_empty() { each.path.clone() } else { each.summary.clone() },
                state: match each.state {
                    toolbox_folder::State::Ready => proxtrace_screen::ToolState::Ready,
                    toolbox_folder::State::NeedsApproval => proxtrace_screen::ToolState::NeedsApproval,
                    toolbox_folder::State::Changed => proxtrace_screen::ToolState::Changed,
                    toolbox_folder::State::Gone => proxtrace_screen::ToolState::Missing,
                    toolbox_folder::State::NotATool => proxtrace_screen::ToolState::NotATool,
                },
            });
        }
        self.tool_rows = rows;
    }

    /// Approve the program on the selected row, at the hash it has right now. The question is not asked twice: the row
    /// says what it is, and a key that says "yes, that one" is the whole ceremony.
    pub fn approve_selected_tool(&mut self) {
        let found = toolbox_folder::scan(&self.app_dir, Path::new(&self.workspace), true, self.limits());
        let builtin = proxtrace_core::caps::BUILTIN.len();
        let Some(row) = self.tool_rows.get(self.selected).cloned() else { return };
        if self.selected < builtin {
            self.hint.set("built-in tools are part of the program. there is nothing to approve.");
            return;
        }
        let Some(each) = found.iter().find(|each| each.name == row.name) else { return };
        if each.state == toolbox_folder::State::Gone {
            self.hint.set("that program is not in the folder any more, so there is nothing to approve.");
            return;
        }
        match toolbox_folder::approve(each, &self.app_dir, proxtrace_server::now_ms()) {
            Ok(()) => {
                self.hint.set(format!(
                    "{} is approved at {}. it starts with the next session; this one was built before you said yes.",
                    each.name,
                    &each.blake3[..each.blake3.len().min(12)]
                ));
                self.rescan_tools();
            }
            Err(reason) => self.hint.set(format!("not approved: {}", reason)),
        }
    }

    pub fn forget_selected_tool(&mut self) {
        let builtin = proxtrace_core::caps::BUILTIN.len();
        if self.selected < builtin {
            self.hint.set("built-in tools are part of the program and cannot be taken off the list.");
            return;
        }
        let Some(row) = self.tool_rows.get(self.selected).cloned() else { return };
        let found = toolbox_folder::scan(&self.app_dir, Path::new(&self.workspace), false, self.limits());
        let Some(each) = found.iter().find(|each| each.name == row.name) else { return };
        match toolbox_folder::forget(&each.path, &self.app_dir) {
            Ok(()) => {
                self.hint.set(format!("{} is no longer approved. the program itself was not touched.", each.name));
                self.rescan_tools();
            }
            Err(reason) => self.hint.set(format!("not changed: {}", reason)),
        }
    }

    /// Write a problem report beside the app's own record and say where it went. Nothing is sent: the screen has no
    /// network of its own, and a report a person chooses to send is the only kind worth having.
    pub fn write_report(&mut self) {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_millis() as u64)
            .unwrap_or(0);
        let folder = self.app_dir.join("reports");
        if let Err(reason) = std::fs::create_dir_all(&folder) {
            self.hint.set(format!("the report was not written: {}", reason));
            return;
        }
        let path = folder.join(format!("report-{}.txt", at));
        let text = crate::report::build(&self.app_dir, "");
        if let Err(reason) = std::fs::write(&path, text) {
            self.hint.set(format!("the report was not written: {}", reason));
            return;
        }
        self.reported = Some(path.clone());
        self.hint.set(format!("{} was written. send it to {} — nothing has been sent.", path.display(), crate::report::ISSUES));
    }

    pub fn forget_agent(&mut self) {
        self.lock().forget_agent();
        self.code = None;
        self.hint.set("forgotten. the next agent has to pair from the beginning.");
    }

    /// Start the app with a policy read from disk. Called once, before anything is served.
    pub fn apply_policy(&self) {
        let server = self.lock();
        let mut kernel = server.kernel();
        kernel.set_policy(self.policy.to_kernel());
        kernel.set_ignores(self.ignoring.clone());
        kernel.set_lent(self.lent.lent.clone());
    }

    /// Say something once, on the line the screen keeps for what a person should read next, and in the printed mode
    /// as a line of its own. Used for the things the app knows before anything has happened.
    pub fn say(&mut self, text: &str) {
        self.hint.set(text.to_string());
        self.output.push(text.to_string());
    }

    /// Stop the tunnel. Called when the window closes, so nothing outlives the session a person was watching.
    pub fn stop(&mut self) {
        if let Some(supervisor) = self.supervisor.as_mut() {
            let _ = supervisor.stop();
        }
        self.supervisor = None;
    }

    pub fn take_output(&mut self) -> Vec<String> {
        std::mem::take(&mut self.output)
    }

    fn now(&self) -> u64 {
        proxtrace_server::now_ms()
    }
}

impl Screen for Live {
    fn view(&self) -> View {
        let (state, agent, ops, remaining, journal, limit) = {
            let server = self.lock();
            let kernel = server.kernel();
            let agent = server.room().paired().map(|paired| paired.name.clone());
            let journal = kernel.journal();
            (
                kernel.state().as_str().to_string(),
                agent,
                kernel.ops_seen().to_string(),
                kernel.remaining().to_string(),
                journal.entries().to_vec(),
                journal.limit(),
            )
        };

        let now = self.now();
        let rows: Vec<JournalRow> = journal
            .iter()
            .rev()
            .map(|entry| JournalRow {
                path: entry.path.clone(),
                state: if entry.undone { RowState::Undone } else { RowState::Live },
                size: format!("{} B", entry.size()),
                age: self.tail.age(entry.at_ms, now),
            })
            .collect();
        let live = journal.iter().filter(|entry| !entry.undone).count();

        let policy = ENFORCED
            .iter()
            .map(|(name, _)| {
                let allowed = self.policy.allows(name);
                PolicyRow {
                    cap: name.to_string(),
                    decision: if allowed { "allow" } else { "deny" }.to_string(),
                    restrictive: !allowed,
                }
            })
            .collect();

        let settings_rows = vec![
            SettingRow {
                name: "Privacy".to_string(),
                value: self.settings.privacy.as_str().to_string(),
                note: "what the record is allowed to keep".to_string(),
            },
            SettingRow {
                name: "Motion".to_string(),
                value: if self.settings.motion { "on" } else { "off" }.to_string(),
                note: "text may move when it does not fit".to_string(),
            },
            SettingRow {
                name: "Sound".to_string(),
                value: if self.settings.sound { "On" } else { "Off" }.to_string(),
                note: "an agent asking may make one, if the machine has been quiet".to_string(),
            },
            SettingRow {
                name: "Session".to_string(),
                value: self.session.clone(),
                note: "every request after pairing is signed with it".to_string(),
            },
            SettingRow {
                name: "Address".to_string(),
                value: self.address.clone().unwrap_or_else(|| self.local.clone()),
                note: if self.address.is_some() { "public" } else { "this machine only" }.to_string(),
            },
            SettingRow {
                name: "Folder".to_string(),
                value: crate::paths::shown_text(&self.workspace),
                note: String::new(),
            },
            SettingRow {
                name: "Tunnel helper".to_string(),
                value: match &self.helper {
                    Helper::None => "none — nothing outside this machine can reach it".to_string(),
                    Helper::Installed { version, path } => format!("{} ({})", path, version),
                    Helper::OnPath { path } => format!("{} (found on your path)", path),
                },
                note: if self.helper.is_there() { String::new() } else { "h fetches Cloudflare's release".to_string() },
            },
            SettingRow {
                name: "Problem".to_string(),
                value: if self.reported.is_some() { "written, not sent".to_string() } else { "e writes a report".to_string() },
                note: "it holds nothing about you, and you send it".to_string(),
            },
            SettingRow {
                name: "Release key".to_string(),
                value: crate::trust::release_key()
                    .map(|key| crate::keys::fingerprint(&key))
                    .unwrap_or_else(|| "none in this build".to_string()),
                note: "the key an update has to be signed by".to_string(),
            },
            SettingRow {
                name: "Accepted key".to_string(),
                value: crate::keys::load(&self.app_dir)
                    .fingerprint
                    .unwrap_or_else(|| "nothing yet".to_string()),
                note: "k types another fingerprint, and a key change is the one act worth typing out".to_string(),
            },
            SettingRow {
                name: "Tools".to_string(),
                value: if self.tools.is_empty() {
                    "none".to_string()
                } else {
                    self.tools.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>().join(", ")
                },
                note: String::new(),
            },
        ];

        View {
            // Shown without the verbatim prefix; keyed by the path exactly as it is.
            workspace: crate::paths::shown_text(&self.workspace),
            session: self.session.clone(),
            state,
            agent,
            address: self.address.clone(),
            tunnel: self.tunnel.clone(),
            code: self.code.clone(),
            ops,
            budget: remaining,
            feed: self.feed.clone(),
            journal: rows,
            journal_room: format!("{} of {} writes can be taken back", live, limit),
            policy,
            grants: self
                .policy
                .grants
                .iter()
                .map(|grant| proxtrace_screen::GrantRow {
                    path: grant.path.clone(),
                    read: grant.read,
                    write: grant.write,
                    note: String::new(),
                })
                .collect(),
            ignores: self.policy.ignore.clone(),
            folder_ignore_note: self.folder_ignores.summary(),
            lent_note: self.lent_note.clone(),
            settings: settings_rows,
            tool_rows: self.tool_rows.clone(),
            tools: self.tools.clone(),
            limits: self.settings.limits.sentence(),
            tab: self.tab,
            selected: self.selected,
            // A line being typed takes the bottom of the window, because it is the only thing the next keypress
            // is about.
            hint: match &self.typing {
                Some(typing) => typing.line(),
                None => self.hint.text().to_string(),
            },
            motion: self.settings.motion,
        }
    }

    fn key(&mut self, key: Key) {
        // While a line is being typed every key belongs to it: a `q` in a path is a letter, not "quit".
        if self.typing.is_some() {
            self.type_key(key);
            return;
        }
        match key {
            Key::Character('q') | Key::Interrupt => self.done = true,
            Key::Tab | Key::Right => {
                self.tab = self.tab.next();
                self.selected = 0;
            }
            Key::BackTab | Key::Left => {
                self.tab = self.tab.previous();
                self.selected = 0;
            }
            Key::Character('1') => {
                self.tab = Tab::Session;
                self.selected = 0;
            }
            Key::Character('2') => {
                self.tab = Tab::Journal;
                self.selected = 0;
            }
            Key::Character('3') => {
                self.tab = Tab::Policy;
                self.selected = 0;
            }
            Key::Character('4') => {
                self.tab = Tab::Tools;
                self.rescan_tools();
                // The cursor lands on the first program waiting for a decision, if there is one. Opening the tab on a
                // list of things that always work would leave the only key that matters pointing at nothing.
                self.selected = self
                    .tool_rows
                    .iter()
                    .position(|row| !matches!(row.state, proxtrace_screen::ToolState::Builtin))
                    .unwrap_or(0);
            }
            Key::Character('5') => {
                self.tab = Tab::Settings;
                self.selected = 0;
            }
            Key::Up => {
                self.selected = self.selected.saturating_sub(1);
            }
            Key::Down => {
                let count = self.view().row_count();
                if count > 0 && self.selected + 1 < count {
                    self.selected += 1;
                }
            }
            Key::Character('c') => {
                if self.handoff_note.is_empty() {
                    self.hand_over();
                } else {
                    let copied = proxtrace_platform::clipboard::set_text(&self.handoff_note);
                    self.hint.set(if copied {
                        "copied again. the note has not changed since it was made."
                    } else {
                        "nothing could be copied on this machine; select the note and copy it by hand."
                    });
                    self.output.push("handoff: the note was copied again".to_string());
                }
            }
            Key::Character('u') => self.undo(),
            Key::Character('w') if self.tab == Tab::Policy => {
                let on = !self.policy.allows("write");
                self.set_capability("write", on);
            }
            Key::Character('r') if self.tab == Tab::Policy => {
                let on = !self.policy.allows("read");
                self.set_capability("read", on);
            }
            Key::Character('g') if self.tab == Tab::Policy => {
                self.typing = Some(Typing::Grant { text: String::new(), read: true, write: true });
            }
            Key::Character('i') if self.tab == Tab::Policy => {
                self.typing = Some(Typing::KeptOut(String::new()));
            }
            Key::Character('R') if self.tab == Tab::Policy => self.toggle_grant_flag(true),
            Key::Character('W') if self.tab == Tab::Policy => self.toggle_grant_flag(false),
            Key::Character('x') if self.tab == Tab::Policy => match self.policy_row() {
                Some(PolicyRowRef::Grant(index)) => {
                    let path = self.policy.grants[index].path.clone();
                    self.take_grant_back(&path);
                }
                Some(PolicyRowRef::KeptOut(index)) => {
                    let pattern = self.policy.ignore[index].clone();
                    self.ignore(&pattern, false);
                }
                _ => self.hint.set("that row is not a path or a pattern, so there is nothing to take away"),
            },
            Key::Character('f') => self.forget_agent(),
            Key::Character('m') if self.tab == Tab::Settings => self.toggle_setting("motion"),
            Key::Character('s') if self.tab == Tab::Settings => self.toggle_setting("sound"),
            Key::Character('p') if self.tab == Tab::Settings => self.toggle_setting("privacy"),
            Key::Character('e') if self.tab == Tab::Settings => self.write_report(),
            Key::Character('h') if self.tab == Tab::Settings => self.fetch_helper(),
            // Everything the command line can do to this machine, without leaving the window: the keys, a file in or
            // out, the entry in installed apps, and the end of it all.
            Key::Character('k') if self.tab == Tab::Settings => {
                self.typing = Some(Typing::Fingerprint(String::new()));
            }
            Key::Character('x') if self.tab == Tab::Settings => self.export(),
            Key::Character('i') if self.tab == Tab::Settings => {
                self.typing = Some(Typing::ImportPath(String::new()));
            }
            Key::Character('r') if self.tab == Tab::Settings => match std::env::current_exe() {
                Ok(exe) => match crate::removal::register(&exe, crate::VERSION) {
                    Ok(()) => self.hint.set("it is in installed apps now, with an uninstall button."),
                    Err(reason) => self.hint.set(format!("not registered: {}", reason)),
                },
                Err(reason) => self.hint.set(format!("this program cannot find itself: {}", reason)),
            },
            Key::Character('U') if self.tab == Tab::Settings => {
                self.typing = Some(Typing::Uninstall(String::new()));
            }
            Key::Character('a') if self.tab == Tab::Tools => self.approve_selected_tool(),
            Key::Character('x') if self.tab == Tab::Tools => self.forget_selected_tool(),
            Key::Character('r') if self.tab == Tab::Tools => {
                self.rescan_tools();
                self.hint.set("the tools folder was read again.");
            }
            _ => {}
        }
    }

    fn tick(&mut self) {
        self.pump();
    }

    fn done(&self) -> bool {
        self.done
    }
}

/// How often the session is pumped. Ten times a second is fast enough that a key feels immediate and slow enough
/// that a laptop fan does not notice.
pub fn tick_period() -> Duration {
    Duration::from_millis(100)
}

/// A short account of where things are, for a person opening the app for the first time.
pub fn first_run_lines(workspace: &str) -> Vec<String> {
    vec![
        format!("this is the first run for {}", crate::paths::shown_text(workspace)),
        "the folder is opened to one agent at a time, and nothing runs until an agent pairs.".to_string(),
        "press 3 for the policy, 2 for what can be taken back, 1 for what is happening.".to_string(),
        "q quits, and quitting stops the tunnel and the agent with it.".to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_run_lines_do_not_promise_anything_that_is_not_there() {
        let lines = first_run_lines("C:\\work");
        assert!(lines[0].contains("C:\\work"));
        assert!(lines.iter().any(|line| line.contains("pair")));
        assert!(lines.iter().any(|line| line.contains("q quits")));
    }

    #[test]
    fn the_tick_period_is_the_one_the_record_describes() {
        assert_eq!(tick_period(), Duration::from_millis(100));
    }
}
