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
use proxtrace_core::kernel::Kernel;
use proxtrace_core::perm::{Mode, ToolPerms};
use proxtrace_server::ask::{Answer, AskDesk};
use proxtrace_screen::hint::HintBox;
use proxtrace_screen::{FeedLine, Key, PolicyRow, Screen, SettingRow, Tab, View};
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
    /// Why a request was refused, typed for the agent to read. The one field in this program that writes a sentence a
    /// program will act on, which is why it is typed rather than picked from a list.
    DenyNote(String),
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
            Typing::DenyNote(text) => format!(
                "why not, for the agent: {}_   (enter refuses with this sentence, escape refuses with none)",
                text
            ),
        }
    }
}

/// Which row of the Policy tab the cursor is on, since the tab is one list of four kinds of thing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PolicyRowRef {
    Capability(&'static str),
    Grant(usize),
    KeptOut(usize),
    /// A tool and what it does unasked, e.g. `fs.write` and `ask`.
    Tool(String),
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
    pub host: Arc<Mutex<proxtrace_server::host::Host>>,
    pub notices: Receiver<Notice>,
    pub supervisor: Option<Supervisor<ProcessLauncher>>,
    pub feed: Vec<FeedLine>,
    /// How many feed lines came from before this window opened.
    pub earlier: usize,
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
    /// Whether the Session tab is showing the line under the cursor in full.
    pub session_open: bool,
    /// O-10 item 2: the section of a sectioned tab the cursor is standing on when that section has no rows. `None` is
    /// the ordinary case, where the cursor is on a row.
    pub section_cursor: Option<usize>,
    /// Where the last problem report went, if one has been written this session.
    pub reported: Option<PathBuf>,
    /// The contents of the tools folder, as last read. Refreshed by `r` and once when the session starts.
    pub tool_rows: Vec<proxtrace_screen::ToolRow>,
    /// Whether there is a tunnel helper, and a fetch of one while it is running.
    pub helper: Helper,
    /// What the jail keeps out: the person's policy list with the folder's own `.harnessignore` merged into it. This
    /// is the list the kernel is given, so the two can never drift apart.
    pub ignoring: Vec<String>,
    /// One line the policy file asked to have said — a migration, in practice: the load dropped something from the
    /// file and this is how the person is told. Empty is every ordinary session.
    pub notice: String,
    /// The note last handed over: on the clipboard, in the record, and available again on `c`.
    pub handoff_note: String,
    /// What the server said each act was, waiting for the line in the record it belongs to.
    ///
    /// The two arrive by different roads — the record is a file read from a byte offset, the facts come down a channel
    /// — so they are matched by kind, oldest first, and a fact that never finds its line is dropped rather than
    /// attached to whatever happens to be next. Nothing here is written down: the record is the record.
    pub said: std::collections::VecDeque<(String, Vec<(String, String)>)>,
    /// The row the cursor was on in each section of the Policy tab, so `]` and `[` are a round trip rather than a
    /// reset. One number per section; a section left parked on its empty line remembers the park.
    section_memory: Vec<Option<usize>>,
    /// A line being typed on the Policy tab: which list it will go into, and what has been typed so far. `None` when
    /// nothing is being typed, which is most of the time.
    pub typing: Option<Typing>,
    /// The same kernel the server uses, held directly. The window draws from this rather than through the server,
    /// because a request that is waiting for a person holds the server for as long as it waits — and a window that
    /// cannot draw is a window that cannot answer the question it is showing.
    pub kernel: Arc<Mutex<Kernel>>,
    /// The name of the agent that is in, kept here for the same reason: asking the server would be a second thing
    /// that stops when a question does.
    pub agent_name: Option<String>,
    /// Whether a correct pairing code is the whole door. Shared with the server, which asks when it is not.
    pub admission: Arc<Mutex<proxtrace_core::perm::Admission>>,
    /// Where a request is waiting for a person. Shared with the server thread that is holding the request.
    pub desk: AskDesk,
    /// What each tool does unasked. Shared with the server for the same reason the desk is.
    pub perms: Arc<Mutex<ToolPerms>>,
    /// The id of the last ask that was announced, so a question is printed once rather than once per frame.
    announced_ask: u64,
    fetching: Option<std::sync::mpsc::Receiver<Progress>>,
    /// How far the helper download has got, drawn as a bar on the line above the keys. `None` unless one is running.
    helper_bar: Option<(u64, Option<u64>)>,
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
        desk: AskDesk,
        perms: Arc<Mutex<ToolPerms>>,
        kernel: Arc<Mutex<Kernel>>,
        agent_name: Option<String>,
        admission: Arc<Mutex<proxtrace_core::perm::Admission>>,
    ) -> Live {
        // A session with no tunnel still has an address, and it is this machine. Saying so once at the start means
        // nobody waits for an agent that cannot arrive.
        let local_only = supervisor.is_none();
        let host = server.lock().unwrap_or_else(|p| p.into_inner()).host();
        let mut live = Live {
            host,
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
            session_open: false,
            section_cursor: None,
            helper: Helper::None,
            ignoring: Vec::new(),
            notice: String::new(),
            section_memory: Vec::new(),
            handoff_note: String::new(),
            said: std::collections::VecDeque::new(),
            typing: None,
            kernel,
            agent_name,
            admission,
            desk,
            perms,
            announced_ask: 0,
            fetching: None,
            helper_bar: None,
            earlier: 0,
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
        // One list, in one place: the folder's policy. There is deliberately no file inside the folder that can change
        // what the folder allows or hides — the thing being governed can edit a file inside it, and a guard the guarded
        // thing can edit is not a guard. What the agent may not see is set in this window and nowhere else.
        self.ignoring = self.policy.ignore.clone();
        // What the file asked to have said when it was loaded. 1.9.0 is the case: a policy that named a lent folder is
        // rewritten without it, and the tab says so once rather than the change happening in silence.
        self.notice = self.policy.notice.clone().unwrap_or_default();
    }

    fn lock(&self) -> MutexGuard<'_, Server> {
        self.server.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Everything that has to happen between two frames: notices from the wire, events from the tunnel, and new
    /// lines in the record.
    pub fn pump(&mut self) {
        let expired = self.host.lock().unwrap_or_else(|p| p.into_inner()).expire();
        if expired { self.revoke_host(); }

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
        self.pump_asks();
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
        let returning = crate::paths::load_last_agent(&self.app_dir, &self.workspace);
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
            "note copied; paste it to the agent"
        } else {
            "nothing could be copied; the note is below, select it"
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
                    self.copy_door();
                    self.hint.set(format!("{} is asking; copied", name));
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
                        "sound off".to_string()
                    };
                    self.output.push(format!("pairing: {}", said));
                    // On the screen too, not only in the printed record: "I do not think the sound works" is what
                    // somebody concludes when the app decides not to make one and never says so.
                    self.hint.set(format!("{} is asking; {}", name, said));
                }
                Notice::Refused { name, code } => {
                    self.hint.set(format!("{} was refused ({})", name, code));
                    self.output.push(format!("pairing: {} was refused ({})", name, code));
                }
                Notice::Act { kind, facts } => {
                    // Held, not written. The line in the record this belongs to may not have been read yet: the
                    // record is a file the window follows, and the facts come down a channel.
                    self.said.push_back((kind, facts));
                    while self.said.len() > 32 {
                        self.said.pop_front();
                    }
                }
                Notice::Paired { name, public } => {
                    self.agent_name = Some(name.clone());
                    self.code = None;
                    self.output.push(format!("paired: {}", name));
                    self.output.push("session: admitted".to_string());
                    let _ = public;
                    match crate::paths::save_last_agent(&self.app_dir, &self.workspace, &name) {
                        // Said plainly, because the previous sentence here said the opposite and a person who has
                        // read it once will otherwise expect the agent to be in tomorrow without being asked.
                        Ok(()) => self.output.push(format!(
                            "pairing: {} is in until this app closes; the next run starts unpaired",
                            name
                        )),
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
                    // Somebody may already be at the door while the tunnel is still coming up. The three lines name the
                    // address, so they are copied again: the ones on the clipboard name an address this machine can
                    // reach and nobody else can.
                    self.copy_door();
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

    /// A request that is waiting for this person, announced once and then drawn every frame until it is answered.
    ///
    /// The question is not a notification: it is a request that is genuinely held on the other side, so a person who
    /// ignores it gets a refusal after two minutes rather than a write that happened while they were reading.
    fn pump_asks(&mut self) {
        let Some(ask) = self.desk.head() else { return };
        if ask.id == self.announced_ask {
            return;
        }
        self.announced_ask = ask.id;
        self.output.push(format!("ask: {}", ask.line()));
        if let Some(detail) = ask.detail_line() {
            self.output.push(detail);
        }
        self.hint.set(format!("{} — y lets it run, n refuses, t refuses with a note", ask.line()));
        // The tab is not changed. The question is drawn above the keys on every tab, and moving somebody away from the
        // policy row they were editing would be a bigger interruption than the question itself.
    }

    /// Answer the question that is on the screen. A question that has already gone is said out loud rather than
    /// silently dropped, because the two ways it can go — timed out, or answered twice — matter to the person.
    pub fn answer_ask(&mut self, answer: Answer) {
        let Some(ask) = self.desk.head() else {
            self.hint.set("no question waiting");
            return;
        };
        if self.desk.answer(ask.id, answer.clone()) {
            let said = answer.said(&ask.tool);
            self.output.push(format!("ask: {}", said));
            self.hint.set(said);
        } else {
            self.hint.set(format!("too late: {} was answered", ask.tool));
        }
        self.announced_ask = 0;
    }

    /// The tool list as the window shows it, with the mode that is in force now.
    pub fn tool_modes(&self) -> Vec<proxtrace_core::perm::Row> {
        let perms = self.perms.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        perms.rows()
    }

    /// Set one tool's mode, in force for the next request rather than the next launch.
    pub fn set_tool_mode(&mut self, tool: &str, mode: Mode) {
        // O-8's one new idea, decided rather than slipped in: a folder delete always asks. Its capability can be
        // allowed — that is the row above — but it cannot be made silent, because the difference between "the agent
        // may do this with my consent" and "the agent may do this while I am out" is the whole of the ceremony around
        // a folder that cannot be put back. `A` on that row says so instead of doing nothing.
        if tool == "fs.delete" && mode == Mode::Auto {
            // O-14, 1.10.0: the rule did not merge away with the tool. A file delete can run unasked if the person
            // allowed it; a request carrying `expect` — a folder — always asks, whatever this row says. The row still
            // cannot be set to `auto` at all, because a mode that is only sometimes true is not a mode.
            self.hint.set(
                "a folder always asks; the row can refuse it, not silence it",
            );
            return;
        }
        {
            let mut perms = self.perms.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            perms.set(tool, mode);
            // The policy file keeps only what somebody changed, so the file says what a person decided rather than
            // repeating the eleven defaults back at them.
            self.policy.tools = perms.to_map();
        }
        self.save_and_apply_policy();
        self.hint.set(format!("{}: {}", tool, mode.as_str()));
        self.output.push(format!("permission: {} is {}", tool, mode.as_str()));
    }

    fn pump_record(&mut self) {
        let opened_at = self.tail.start();
        for RecordLine { at_ms, kind, detail } in self.tail.read() {
            // Counted before the facts are attached, because a line from a previous session has none: the window was
            // not open to be told.
            if at_ms < opened_at {
                self.earlier += 1;
            }
            let facts = match self.said.iter().position(|(wanted, _)| *wanted == kind) {
                Some(at) => self.said.remove(at).map(|(_, facts)| facts).unwrap_or_default(),
                None => Vec::new(),
            };
            self.feed.push(FeedLine { at: self.tail.elapsed(at_ms), kind, detail, facts });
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

    /// Turn one capability on or off, save it, and put it into force. A policy that only existed on disk would be a
    /// setting that looks applied and is not.
    pub fn set_capability(&mut self, capability: &str, on: bool) {
        self.policy.set(capability, on);
        self.save_and_apply_policy();
        if self.hint.text().starts_with("not saved") {
            return;
        }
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
            self.hint.set(format!("{} is not in this folder", path));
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
    }

    /// Take a path grant away. The rows above decide again, which is the whole reason a grant is not a restriction.
    pub fn take_grant_back(&mut self, path: &str) {
        self.policy.grants.retain(|held| held.path != path);
        self.save_and_apply_policy();
    }

    /// Keep a pattern out of the agent's reach, or stop keeping it out.
    pub fn ignore(&mut self, pattern: &str, keep_out: bool) {
        let pattern = pattern.trim().to_string();
        if pattern.is_empty() {
            self.hint.set("an empty pattern");
            return;
        }
        self.policy.ignore.retain(|held| held != &pattern);
        if keep_out {
            self.policy.ignore.push(pattern.clone());
        }
        self.save_and_apply_policy();
    }

    /// Accept a new release key by hand, having typed its fingerprint out. The typing is the confirmation: this is
    /// the one act in the program that can turn a newer version into somebody else's program, and it should cost more
    /// than a keypress.
    fn accept_key(&mut self, typed: &str) {
        let wanted = crate::keys::tidy(typed);
        if !crate::keys::is_fingerprint(&wanted) {
            self.hint.set(format!("{} is not a fingerprint; they look like 4F2C 9AB1", wanted));
            return;
        }
        let seen = crate::keys::load(&self.app_dir);
        if seen.fingerprint.as_deref() == Some(wanted.as_str()) {
            self.hint.set("already accepted");
            return;
        }
        match crate::keys::remember(&self.app_dir, &wanted) {
            Ok(()) => {
                let replaced = seen.fingerprint.unwrap_or_else(|| "nothing".to_string());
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
                self.hint.set(format!("nothing imported: {}", reason));
                return;
            }
        };
        let mut applied = Vec::new();
        if let Some(settings_now) = report.settings {
            self.settings = settings_now;
            if let Err(reason) = settings::save_settings(&self.app_dir, &self.settings) {
                self.hint.set(format!("not saved: {}", reason));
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
            "nothing in that file to apply".to_string()
        } else {
            format!("imported {}", applied.join(", "))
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
        // YAML, like every other file a person may read (O-12): an export is the one of them most likely to be pasted
        // somewhere, and a comment at the top survives that.
        let name = format!("export-{}.yaml", proxtrace_server::now_ms());
        let path = self.app_dir.join(&name);
        match std::fs::write(&path, text) {
            Ok(()) => {
                // O-10 item 8: the path is the message. The sentence about sharing was also not quite true — an export
                // holds the record, and the record names paths in this folder.
                self.output.push(format!("export: {}", path.display()));
            }
            Err(reason) => self.hint.set(format!("not written: {}", reason)),
        }
    }

    /// Delete everything this program keeps, after the word has been typed. The window cannot draw after this, because
    /// the record it is reading is part of what goes; that is said on the line before it happens.
    fn uninstall(&mut self, typed: &str) {
        if typed.trim().to_lowercase() != "uninstall" {
            self.hint.set("not the word; nothing deleted");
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
            self.hint.set("no row under the cursor; g adds one");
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

    /// Pick a folder with the system's own window, or type a path when there is no window to pick from.
    ///
    /// The typing path is not a fallback in the sense of a lesser thing: on a machine where the dialog cannot be
    /// opened, and on every platform that is not Windows, it is the only way, and it works. But where the dialog is
    /// there it is what a person expects: a typo in a path makes a grant that covers nothing, and nobody has to
    /// remember where a folder is.
    pub fn grant_by_picking(&mut self) {
        if !proxtrace_platform::picker::available() {
            self.typing = Some(Typing::Grant { text: String::new(), read: true, write: true });
            return;
        }
        match proxtrace_platform::picker::pick(proxtrace_platform::picker::Ask::Folder) {
            Some(chosen) => match proxtrace_platform::picker::relative_to(&chosen, Path::new(&self.workspace)) {
                Some(relative) if relative.is_empty() => {
                    self.hint.set("that is the folder itself")
                }
                Some(relative) => self.grant(&relative, true, true),
                None => self.hint.set("outside this workspace"),
            },
            None => {}
        }
    }

    /// The same for the list of things the agent may not touch: the pattern is the path it chose, relative to the
    /// folder, which is exactly what a person would have typed.
    pub fn keep_out_by_picking(&mut self) {
        if !proxtrace_platform::picker::available() {
            self.typing = Some(Typing::KeptOut(String::new()));
            return;
        }
        match proxtrace_platform::picker::pick(proxtrace_platform::picker::Ask::File) {
            Some(chosen) => match proxtrace_platform::picker::relative_to(&chosen, Path::new(&self.workspace)) {
                Some(relative) if !relative.is_empty() => {
                    let pattern = relative.clone();
                    self.ignore(&pattern, true);
                }
                Some(_) => self.hint.set("the folder itself; that would close the session"),
                None => self.hint.set("outside this workspace"),
            },
            None => self.hint.set("nothing was chosen"),
        }
    }

    /// Import a settings or policy file, by choosing it rather than typing it.
    ///
    /// O-18 (1.10.0): the picker is used everywhere a person would otherwise type a path. A path is the one thing
    /// nobody can type reliably — spaces, backslashes, a `.json` that may or may not be there — and this program
    /// already asks Windows for the folder in two other places. Where there is no dialog (not Windows, no PowerShell)
    /// the keyboard is still there, unchanged, because a key that opens nothing would be worse than the typing it
    /// replaced.
    pub fn import_by_picking(&mut self) {
        if !proxtrace_platform::picker::available() {
            self.typing = Some(Typing::ImportPath(String::new()));
            return;
        }
        match proxtrace_platform::picker::pick(proxtrace_platform::picker::Ask::File) {
            Some(chosen) => self.import(&chosen.to_string_lossy()),
            None => {}
        }
    }

    /// Enter on the row under the cursor: a capability turns on or off, and anything else says what its own key is.
    fn change_row(&mut self) {
        match self.policy_row() {
            Some(PolicyRowRef::Capability(name)) => {
                let on = !self.policy.allows(name);
                self.set_capability(name, on);
            }
            // A path has two flags and one key, so it cycles: read and write, read only, write only, and back. R and W
            // still set one flag alone, so the cycle never has to be walked.
            Some(PolicyRowRef::Grant(at)) => {
                let (read, write) = match self.policy.grants.get(at) {
                    Some(grant) => (grant.read, grant.write),
                    None => return,
                };
                // Three states, not four: "neither" is not a rule, it is a row that should not exist, and `x` is the
                // key that takes one away. A cycle that passed through it would delete the row it was cycling.
                let (next_read, next_write) = match (read, write) {
                    (true, true) => (true, false),
                    (true, false) => (false, true),
                    _ => (true, true),
                };
                let path = self.policy.grants[at].path.clone();
                self.grant(&path, next_read, next_write);
            }
            Some(PolicyRowRef::KeptOut(_)) => {
                self.hint.set("a pattern has no value; x takes it away")
            }
            // Stricter first: a single Enter can make a tool ask, and can never make it run unasked in one press.
            Some(PolicyRowRef::Tool(name)) => {
                let now = {
                    let perms = self.perms.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    perms.mode(&name)
                };
                let next = match now {
                    Mode::Auto => Mode::Ask,
                    Mode::Ask => Mode::Deny,
                    Mode::Deny => Mode::Auto,
                };
                self.set_tool_mode(&name, next);
            }
            None => {
                if self.section_cursor.is_some() {
                    self.hint.set("no rows in this section");
                }
            }
        }
    }

    /// `Enter` on the Settings tab: a switch cycles, and a row that is a fact says where the thing is acted on rather
    /// than doing nothing quietly. That second half matters — a fact row that swallowed the key would leave a person
    /// unable to tell a broken key from a row with nothing to change.
    fn change_setting(&mut self) {
        let Some(row) = self.view().settings.get(self.selected).cloned() else { return };
        match row.name.as_str() {
            "Privacy" => self.toggle_setting("privacy"),
            "Motion" => self.toggle_setting("motion"),
            "Sound" => self.toggle_setting("sound"),
            "Admission" => self.toggle_setting("admission"),
            "Session" => self.hint.set("not a switch; c copies it"),
            "Address" => self.hint.set("not a switch; c copies it"),
            "Folder" => self.hint.set("not a switch; open another folder from the launcher"),
            "Tunnel helper" => self.hint.set("not a switch; h fetches it"),
            "Problem" => self.hint.set("not a switch"),
            _ if row.name.starts_with("Release key") || row.name.starts_with("Accepted key") => {
                self.hint.set("not a switch; k types one")
            }
            _ if row.name == "Tools" => self.hint.set("not a switch; r rereads the tools folder, on Tools"),
            _ => self.hint.set("not a switch"),
        }
    }

    /// `A`, `S` or `D` on the row under the cursor: the tool, or the whole row it names.
    fn mode_on_row(&mut self, mode: Mode) {
        match self.policy_row() {
            Some(PolicyRowRef::Tool(name)) => self.set_tool_mode(&name, mode),
            _ => self.hint.set("that row is not a tool; A, S and D set what a tool does unasked"),
        }
    }

    /// A key while a line is being typed. Enter commits it, escape abandons it, and everything else is text.
    fn type_key(&mut self, key: Key) {
        let Some(typing) = self.typing.clone() else { return };
        match key {
            // Escape and Control-C both cancel, and both were promised: every one of these prompts ends with
            // "escape to cancel". Escape was not handled at all until 1.8.8, so the one key the screen named did
            // nothing and the only way out was Control-C — a key nobody had been told about.
            Key::Interrupt | Key::Escape => {
                self.typing = None;
            }
            Key::Enter => {
                self.typing = None;
                match typing {
                    Typing::Grant { text, read, write } => self.grant(&text, read, write),
                    Typing::KeptOut(text) => self.ignore(&text, true),
                    Typing::Fingerprint(text) => self.accept_key(&text),
                    Typing::ImportPath(text) => self.import(&text),
                    Typing::Uninstall(text) => self.uninstall(&text),
                    Typing::DenyNote(text) => {
                        if text.trim().is_empty() {
                            // An empty note is a plain refusal, which is a different thing and has its own key. Saying
                            // so beats storing a note that says nothing.
                            self.hint.set("refused without a note");
                            self.answer_ask(Answer::Deny);
                        } else {
                            self.answer_ask(Answer::DenyNote(text));
                        }
                    }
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
                    Typing::DenyNote(text) => {
                        Typing::DenyNote(text.chars().rev().skip(1).collect::<String>().chars().rev().collect())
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
                    Typing::DenyNote(mut text) => {
                        text.push(c);
                        Typing::DenyNote(text)
                    }
                };
                self.typing = Some(longer);
            }
            _ => {}
        }
    }

    /// The row the cursor is on, in the Policy tab's one long list: a capability, a path, or a pattern.
    pub fn policy_row(&self) -> Option<PolicyRowRef> {
        // O-10 item 2: the cursor can be parked on a section that has no rows. Nothing is under it, so a key that acts
        // on "the row" has to answer that, rather than acting on whichever row happened to be selected last.
        if self.section_cursor.is_some() {
            return None;
        }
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
        let tools = ignores - self.ignoring.len();
        let rows = self.tool_modes();
        if tools < rows.len() {
            return Some(PolicyRowRef::Tool(rows[tools].name.clone()));
        }
        None
    }

    pub fn toggle_setting(&mut self, name: &str) {
        match name {
            "motion" => {
                // O-10 item 6: the value changing on the row is the message. The hint line is for things the frame
                // cannot show — this is a switch that shows itself.
                self.settings.motion = !self.settings.motion;
            }
            "sound" => {
                self.settings.sound = !self.settings.sound;
                if self.settings.sound {
                    // Turning it on makes the sound once, right now, on purpose. "I do not think the sound works" is
                    // otherwise unanswerable from inside this window: the beep only happens when an agent asks while
                    // the machine is quiet, which is exactly the situation somebody cannot arrange to test.
                    let made = proxtrace_platform::notice::beep();
                    self.hint.set(if made {
                        "sound on"
                    } else {
                        "sound on, but this machine makes no sound"
                    });
                } else {
                    self.hint.set("sound off");
                }
            }
            "admission" => {
                let mut held = self.admission.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                *held = match *held {
                    proxtrace_core::perm::Admission::Auto => proxtrace_core::perm::Admission::Manual,
                    proxtrace_core::perm::Admission::Manual => proxtrace_core::perm::Admission::Auto,
                };
                self.settings.pairing = *held;
            }
            "privacy" => {
                self.settings.privacy = match self.settings.privacy {
                    settings::Privacy::Full => settings::Privacy::Redacted,
                    settings::Privacy::Redacted => settings::Privacy::Full,
                };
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
            self.hint.set("already fetching");
            return;
        }
        if self.helper.is_there() {
            return;
        }
        self.fetching = Some(fetch::spawn(self.app_dir.clone()));
        self.helper_bar = Some((0, None));
        self.hint.set("fetching, about 55 MB");
    }

    fn poll_helper(&mut self) {
        let Some(receiver) = &self.fetching else { return };
        let mut finished = false;
        while let Ok(progress) = receiver.try_recv() {
            match progress {
                // The bar rather than the line at the bottom: 55 MB takes a minute on a slow line, and a percentage
                // that is redrawn every frame is the one thing a person watches while they wait.
                Progress::Got { got, total } => self.helper_bar = Some((got, total)),
                Progress::Reading { .. } | Progress::Read { .. } => {}
                Progress::Installed { version, .. } => {
                    self.helper_bar = None;
                    self.helper = fetch::status(&self.app_dir);
                    self.hint.set(format!("helper installed: {}", version));
                    finished = true;
                }
                Progress::Failed(reason) => {
                    self.helper_bar = None;
                    self.hint.set(format!("not fetched: {}", reason));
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

    /// Move the cursor to the first row of the section before or after this one, so a person can cross the whole tab
    /// without walking the rows in between.
    fn jump_section(&mut self, direction: i32) {
        let sections = self.view().sections();
        if sections.is_empty() {
            return;
        }
        // O-10 item 2: a section with no rows is a place, and `[` and `]` have to be able to stand on it. It used to be
        // stepped over — so on a fresh policy the two keys could not reach `Paths` or `Kept out` at all, and the tab
        // said they were empty without letting anybody go and look. The cursor now parks on the section's own empty
        // line, which the body draws with a marker so it reads as a place rather than a fault.
        let here = match self.section_cursor {
            Some(group) => group,
            None => self.view().active_section().unwrap_or(0),
        };
        // One press, one section, whichever kind it is. The old test compared where sections *start*, which was how it
        // stepped over the empty ones — and two empty sections start in the same place, so it could not have told them
        // apart even if it had wanted to.
        let target = if direction < 0 {
            here.checked_sub(1)
        } else if here + 1 < sections.len() {
            Some(here + 1)
        } else {
            None
        };
        // O-22: nothing to say. The rail already shows which page is lit and that this is the last one; a sentence
        // confirming that a key at the end of a list did not wrap is the window talking to itself.
        let Some(target) = target else {
            return;
        };
        // Remember where the cursor was on the page being left, so coming back is a round trip (O-13).
        let leaving = self.view().active_section().unwrap_or(0);
        if self.section_memory.len() <= leaving {
            self.section_memory.resize(leaving + 1, None);
        }
        self.section_memory[leaving] = if self.section_cursor == Some(leaving) { None } else { Some(self.selected) };
        let remembered = self.section_memory.get(target).copied().flatten();
        if sections[target].count == 0 {
            self.section_cursor = Some(target);
        } else {
            self.section_cursor = None;
            let first = sections[target].first;
            let last = first + sections[target].count - 1;
            self.selected = remembered.map(|at| at.clamp(first, last)).unwrap_or(first);
        }
    }

    /// Which rows the page the cursor is on holds: where the first one starts, and how many there are. Empty sections
    /// have a place but no rows, and answer `Some((first, 0))` so a parked cursor is still "in" a page.
    fn active_page(&self) -> Option<(usize, usize)> {
        let view = self.view();
        let group = view.active_section()?;
        let section = view.sections().into_iter().nth(group)?;
        Some((section.first, section.count))
    }

    /// The three lines the door is showing — address, code, session — as text.
    ///
    /// Decided 2026-12-13 (O-6): all three, automatically, so a person pastes once instead of retyping a tunnel address
    /// and reading a code aloud. That is a deliberate departure from the rule in `handoff.rs`, where the long note
    /// still has no code in it, because that note is pasted into a conversation that may be logged. Here the person
    /// has already decided the agent is the one they are letting in; the code is the last thing between them.
    pub fn door_lines(&self) -> Option<String> {
        let code = self.code.clone()?;
        let view = self.view();
        let address = view.address.clone().unwrap_or_else(|| view.tunnel.clone());
        Some(format!(
            "hand this to the agent, all of it:\n  Address {}\n  Code    {}\n  Session {}\n",
            address, code, view.session
        ))
    }

    /// Put the door's three lines on the clipboard. Called when somebody starts asking, and again if the tunnel
    /// address arrives while they are still asking — a clipboard holding a loopback address looks right on screen and
    /// is unreachable from anywhere else, which is the one way this could be worse than nothing.
    pub fn copy_door(&mut self) {
        let Some(text) = self.door_lines() else { return };
        if proxtrace_platform::clipboard::set_text(&text) {
            self.output
                .push("pairing: the address, the code and the session are on the clipboard, as three lines.".to_string());
        } else {
            self.output
                .push("pairing: nothing could be copied on this machine, so read the three lines off the screen.".to_string());
        }
    }

    /// Open the line under the cursor on the Session tab, or close it again.
    ///
    /// What it opens is what the window still remembers, which is not the record and says so. An act from before this
    /// window opened has nothing to show, and that is answered with a sentence rather than an empty pane, because a
    /// pane with nothing in it reads as a fault.
    pub fn open_line(&mut self) {
        if self.feed.is_empty() {
            self.hint.set("nothing yet");
            return;
        }
        // O-9 items 3 and 4: no hint either way. The detail appearing under the line, and disappearing again, is the
        // whole message, and the hint line is the one place the next keystroke happens — it is for things that would
        // not otherwise be visible, not for a frame that just redrew itself.
        self.session_open = !self.session_open;
    }

    /// Approve the program on the selected row, at the hash it has right now. The question is not asked twice: the row
    /// says what it is, and a key that says "yes, that one" is the whole ceremony.
    pub fn approve_selected_tool(&mut self) {
        let found = toolbox_folder::scan(&self.app_dir, Path::new(&self.workspace), true, self.limits());
        let builtin = proxtrace_core::caps::BUILTIN.len();
        let Some(row) = self.tool_rows.get(self.selected).cloned() else { return };
        if self.selected < builtin {
            self.hint.set("a built-in; nothing to approve");
            return;
        }
        let Some(each) = found.iter().find(|each| each.name == row.name) else { return };
        if each.state == toolbox_folder::State::Gone {
            self.hint.set("not in the folder any more");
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
            self.hint.set("a built-in; it cannot be taken off the list");
            return;
        }
        let Some(row) = self.tool_rows.get(self.selected).cloned() else { return };
        let found = toolbox_folder::scan(&self.app_dir, Path::new(&self.workspace), false, self.limits());
        let Some(each) = found.iter().find(|each| each.name == row.name) else { return };
        match toolbox_folder::forget(&each.path, &self.app_dir) {
            Ok(()) => {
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
        self.hint.set(format!("report written; nothing sent. it goes to {}", crate::report::ISSUES));
    }

    pub fn forget_agent(&mut self) {
        self.lock().forget_agent();
        self.agent_name = None;
        self.code = None;
        self.hint.set("forgotten");
    }

    /// Start the app with a policy read from disk. Called once, before anything is served.
    pub fn apply_policy(&self) {
        let mut kernel = self.kernel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        kernel.set_policy(self.policy.to_kernel());
        kernel.set_ignores(self.ignoring.clone());
    }

    /// Say something once, on the line the screen keeps for what a person should read next, and in the printed mode
    /// as a line of its own. Used for the things the app knows before anything has happened.
    pub fn say(&mut self, text: &str) {
        self.hint.set(text.to_string());
        self.output.push(text.to_string());
    }

    /// Stop the tunnel. Called when the window closes, so nothing outlives the session a person was watching.
    pub fn revoke_host(&mut self) {
        self.host.lock().unwrap_or_else(|p| p.into_inner()).revoke();
        for ask in self.desk.open() {
            if ask.tool.starts_with("host.") { self.desk.answer(ask.id, Answer::Deny); }
        }
        let _ = self.kernel.lock().unwrap_or_else(|p| p.into_inner()).note(crate::now_ms(), "host.access.revoked", "permission removed; cancellation requested");
    }

    pub fn emergency(&mut self) {
        self.host.lock().unwrap_or_else(|p| p.into_inner()).emergency();
        self.desk.close();
        let mut kernel = self.kernel.lock().unwrap_or_else(|p| p.into_inner());
        kernel.set_state(proxtrace_core::session::State::Revoked);
        let _ = kernel.note(crate::now_ms(), "session.emergency", "access revoked; controlled processes cancelled");
        self.done = true;
    }

    pub fn stop(&mut self) {
        self.host.lock().unwrap_or_else(|p| p.into_inner()).revoke();
        self.desk.close();
        if let Some(supervisor) = self.supervisor.as_mut() {
            let _ = supervisor.stop();
        }
        self.supervisor = None;
    }

    pub fn take_output(&mut self) -> Vec<String> {
        std::mem::take(&mut self.output)
    }

}

impl Screen for Live {
    fn view(&self) -> View {
        let (state, agent, ops, remaining) = {
            let kernel = self.kernel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let agent = self.agent_name.clone();
            (
                kernel.state().as_str().to_string(),
                agent,
                kernel.ops_seen().to_string(),
                kernel.remaining().to_string(),
            )
        };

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

        // What this machine has pinned, and what this build carries, so the two can be compared on the screen rather
        // than in a person's head.
        let built = crate::trust::release_key().map(|key| crate::keys::fingerprint(&key));
        let pinned = crate::keys::load(&self.app_dir).fingerprint;
        let accepted = pinned.clone().unwrap_or_else(|| "nothing yet".to_string());
        let settings_rows = vec![
            SettingRow {
                group: 0,
                name: "Privacy".to_string(),
                value: self.settings.privacy.as_str().to_string(),
                note: "what the record is allowed to keep".to_string(),
            },
            SettingRow {
                group: 0,
                name: "Motion".to_string(),
                value: if self.settings.motion { "on" } else { "off" }.to_string(),
                note: "text may move when it does not fit".to_string(),
            },
            SettingRow {
                group: 0,
                name: "Sound".to_string(),
                value: if self.settings.sound { "on" } else { "off" }.to_string(),
                note: "an agent asking may make one, if the machine has been quiet".to_string(),
            },
            SettingRow {
                group: 1,
                name: "Admission".to_string(),
                value: {
                    let held = self.admission.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    held.as_str().to_string()
                },
                note: "whether a correct code is enough, or you let each agent in".to_string(),
            },
            SettingRow {
                group: 1,
                name: "Session".to_string(),
                value: self.session.clone(),
                note: "every request after pairing is signed with it".to_string(),
            },
            SettingRow {
                group: 1,
                name: "Address".to_string(),
                value: self.address.clone().unwrap_or_else(|| self.local.clone()),
                note: if self.address.is_some() { "public" } else { "this machine only" }.to_string(),
            },
            SettingRow {
                group: 2,
                name: "Folder".to_string(),
                value: crate::paths::shown_text(&self.workspace),
                note: String::new(),
            },
            SettingRow {
                group: 2,
                name: "Tunnel helper".to_string(),
                value: match &self.helper {
                    Helper::None => "none — nothing outside this machine can reach it".to_string(),
                    Helper::Installed { version, path } => format!("{} ({})", path, version),
                    Helper::OnPath { path } => format!("{} (found on your path)", path),
                },
                note: if self.helper.is_there() { String::new() } else { "h fetches Cloudflare's release".to_string() },
            },
            SettingRow {
                group: 2,
                name: "Problem".to_string(),
                value: if self.reported.is_some() { "written, not sent".to_string() } else { "e writes a report".to_string() },
                note: "it holds nothing about you, and you send it".to_string(),
            },
            SettingRow {
                group: 3,
                name: "Release key".to_string(),
                value: crate::trust::release_key()
                    .map(|key| crate::keys::fingerprint(&key))
                    .unwrap_or_else(|| "none in this build".to_string()),
                // Compiled in rather than fetched, which is what makes it worth anything: a key that arrives with the
                // update it is supposed to check would agree with anything.
                note: "the key an update has to be signed by. it travels inside the program".to_string(),
            },
            SettingRow {
                group: 3,
                name: "Accepted key".to_string(),
                value: accepted.clone(),
                // The one comparison a person can make by eye: whether the key this machine pinned is the key this
                // build carries. A difference is not necessarily an attack — it is a rotation, or it is one.
                note: if pinned.is_some() && pinned == built {
                    "the same key this build carries. it comes from the last update this machine accepted".to_string()
                } else {
                    "k types another fingerprint, and a key change is the one act worth typing out".to_string()
                },
            },
            SettingRow {
                group: 3,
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
            modes: self.tool_modes().iter().map(proxtrace_screen::ModeRow::from_row).collect(),
            ask: self.desk.head().map(|ask| proxtrace_screen::AskRow {
                tool: ask.tool.clone(),
                summary: ask.summary.clone(),
                detail: ask.detail.clone(),
            }),
            ask_typing: matches!(self.typing, Some(Typing::DenyNote(_))),
            tunnel: self.tunnel.clone(),
            code: self.code.clone(),
            ops,
            budget: remaining,
            feed: self.feed.clone(),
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
            notice: self.notice.clone(),
            settings: settings_rows,
            tool_rows: self.tool_rows.clone(),
            section_cursor: self.section_cursor,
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
            busy: self.helper_bar.map(|(got, total)| {
                format!(
                    "cloudflared  {}  {} of {}",
                    proxtrace_screen::cells::bar(got, total, 24),
                    proxtrace_screen::cells::humans(got),
                    total.map(proxtrace_screen::cells::humans).unwrap_or_else(|| "?".to_string())
                )
            }),
            motion: self.settings.motion,
            session_open: self.session_open,
            session_note: if self.earlier == 0 {
                String::new()
            } else {
                format!(
                    "{} line{} from before this window",
                    self.earlier,
                    if self.earlier == 1 { "" } else { "s" }
                )
            },
        }
    }

    fn key(&mut self, key: Key) {
        if key == Key::Emergency { self.emergency(); return; }
        if key == Key::RevokeHost { self.revoke_host(); return; }
        // While a line is being typed every key belongs to it: a `q` in a path is a letter, not "quit".
        if self.typing.is_some() {
            self.type_key(key);
            return;
        }
        // A held request outranks the tab keys: the agent is stopped and a person is the only way it moves again.
        // `y` and `n` and `t` are only these things while a question is on the screen, which is why the footer names
        // them only then.
        if self.desk.head().is_some() {
            match key {
                Key::Character('y') => {
                    self.answer_ask(Answer::Accept);
                    return;
                }
                Key::Character('n') => {
                    self.answer_ask(Answer::Deny);
                    return;
                }
                Key::Character('t') => {
                    self.typing = Some(Typing::DenyNote(String::new()));
                    return;
                }
                _ => {}
            }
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
                self.section_cursor = None;
            }
            Key::Character('1') => {
                self.tab = Tab::Session;
                self.selected = 0;
            }
            Key::Character('2') => {
                self.tab = Tab::Policy;
                self.selected = 0;
                self.section_cursor = None;
            }
            Key::Character('3') => {
                self.tab = Tab::Tools;
                self.section_cursor = None;
                self.rescan_tools();
                // The cursor lands on the first program waiting for a decision, if there is one. Opening the tab on a
                // list of things that always work would leave the only key that matters pointing at nothing.
                self.selected = self
                    .tool_rows
                    .iter()
                    .position(|row| !matches!(row.state, proxtrace_screen::ToolState::Builtin))
                    .unwrap_or(0);
            }
            Key::Character('4') => {
                self.tab = Tab::Settings;
                self.selected = 0;
                self.section_cursor = None;
            }
            // O-13 (1.10.0): one section per page, so the arrows stay inside the page they are on. A parked cursor
            // (an empty section) has no rows to move to, and the arrows leave it where it is — the rail and `]`/`[`
            // are how a person changes page, which is the whole point of a page.
            // Inside a page the arrows stop at the page's edges; on a tab that is one list — Session, Tools — there
            // are no pages, and the arrows are the plain list they always were. 1.10.0 shipped the first half of that
            // and forgot the second: `active_page()` answers `None` when the tab has no sections, so both arrows did
            // nothing at all on Session and Tools (O-19, fixed in 1.11.0).
            Key::Up => match self.active_page() {
                Some((first, _)) => {
                    if self.selected > first {
                        self.selected -= 1;
                    }
                }
                None => {
                    self.section_cursor = None;
                    self.selected = self.selected.saturating_sub(1);
                }
            },
            Key::Down => match self.active_page() {
                Some((first, count)) => {
                    if count > 0 && self.selected + 1 < first + count {
                        self.selected += 1;
                    }
                }
                None => {
                    let count = self.view().row_count();
                    if count > 0 && self.selected + 1 < count {
                        self.selected += 1;
                    }
                }
            },
            Key::Character('c') => {
                if self.handoff_note.is_empty() {
                    self.hand_over();
                } else {
                    let copied = proxtrace_platform::clipboard::set_text(&self.handoff_note);
                    self.hint.set(if copied {
                        "note copied"
                    } else {
                        "nothing could be copied; the note is below, select it"
                    });
                    self.output.push("handoff: the note was copied again".to_string());
                }
            }
            // Between the sections of a tab that has sections. The arrows still walk every row, so this is a way to
            // get somewhere quickly rather than the only way to get there.
            Key::Character('[') if matches!(self.tab, Tab::Policy | Tab::Settings) => self.jump_section(-1),
            Key::Character(']') if matches!(self.tab, Tab::Policy | Tab::Settings) => self.jump_section(1),
            Key::Character('w') if self.tab == Tab::Policy => {
                let on = !self.policy.allows("write");
                self.set_capability("write", on);
            }
            Key::Character('r') if self.tab == Tab::Policy => {
                let on = !self.policy.allows("read");
                self.set_capability("read", on);
            }
            Key::Character('g') if self.tab == Tab::Policy => self.grant_by_picking(),
            Key::Character('i') if self.tab == Tab::Policy => self.keep_out_by_picking(),
            // The row under the cursor, flipped, whatever it is: until 1.8.5 only `read` and `write` had keys, so
            // `delete` and `env` were drawn on that tab and could not be turned on from the window at all.
            Key::Enter | Key::Character(' ') if self.tab == Tab::Session => self.open_line(),
            Key::Escape if self.tab == Tab::Session && self.session_open => self.open_line(),
            // O-17 (1.10.0): `Enter` changes the row under the cursor, whatever kind of row it is, and says why when
            // there is nothing to change. Policy, in one key, covers four kinds of row; Settings covers switches and
            // facts. The letters still work — the guides name them and the guides do not change.
            Key::Enter | Key::Character(' ') if self.tab == Tab::Policy => self.change_row(),
            Key::Enter | Key::Character(' ') if self.tab == Tab::Settings => self.change_setting(),
            Key::Character('A') if self.tab == Tab::Policy => self.mode_on_row(Mode::Auto),
            Key::Character('S') if self.tab == Tab::Policy => self.mode_on_row(Mode::Ask),
            Key::Character('D') if self.tab == Tab::Policy => self.mode_on_row(Mode::Deny),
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
                _ => self.hint.set("not a path or a pattern"),
            },
            Key::Character('f') => self.forget_agent(),
            Key::Character('a') if self.tab == Tab::Settings => self.toggle_setting("admission"),
            Key::Character('m') if self.tab == Tab::Settings => self.toggle_setting("motion"),
            Key::Character('s') if self.tab == Tab::Settings => self.toggle_setting("sound"),
            Key::Character('p') if self.tab == Tab::Settings => self.toggle_setting("privacy"),
            // The update check's answer, and the one key that acts on it. `y` first, because an update that is
            // waiting for a confirmation must not swallow the `y` that answers an agent's question.
            Key::Character('e') if self.tab == Tab::Settings => self.write_report(),
            Key::Character('h') if self.tab == Tab::Settings => self.fetch_helper(),
            // Everything the command line can do to this machine, without leaving the window: the keys, a file in or
            // out, the entry in installed apps, and the end of it all.
            Key::Character('k') if self.tab == Tab::Settings => {
                self.typing = Some(Typing::Fingerprint(String::new()));
            }
            Key::Character('x') if self.tab == Tab::Settings => self.export(),
            Key::Character('i') if self.tab == Tab::Settings => self.import_by_picking(),
            // O-16 (1.10.0): the key that registered the program in installed apps is gone. `main` calls
            // `removal::ensure_registered` before anything else on every run, so the key asked a person to do by hand
            // what had already been done — and the guide had been promising it opened the program's folder, which no
            // key has done for some time.
            Key::Character('U') if self.tab == Tab::Settings => {
                self.typing = Some(Typing::Uninstall(String::new()));
            }
            Key::Character('a') if self.tab == Tab::Tools => self.approve_selected_tool(),
            Key::Character('x') if self.tab == Tab::Tools => self.forget_selected_tool(),
            Key::Character('r') if self.tab == Tab::Tools => {
                self.rescan_tools();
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
        "press 2 for the policy, 3 for what this session can do, 1 for what is happening.".to_string(),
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

    /// A window with nothing behind it but a real kernel, a real desk and a folder to point at. Enough to press keys
    /// against, which is the only way to test what a key does without a terminal.
    /// O-25. The two keys a person might compare, on the screen rather than in their head: what the build carries and
    /// what this machine last accepted. When they are the same the note says so, because "nothing yet" and "the key
    /// everything is checked against" look identical to somebody who has not memorised a fingerprint.
    #[test]
    fn the_settings_screen_compares_the_pinned_key_with_the_one_the_build_carries() {
        let (mut live, _desk) = a_window("trust-keys");
        let built = crate::trust::release_key().expect("2.0.0 carries a release key");
        let fingerprint = crate::keys::fingerprint(&built);
        let row = |live: &Live, name: &str| {
            live.view()
                .settings
                .iter()
                .find(|row| row.name == name)
                .cloned()
                .unwrap_or_else(|| panic!("no {} row", name))
        };
        assert_eq!(row(&live, "Release key").value, fingerprint);
        assert_eq!(row(&live, "Accepted key").value, "nothing yet");

        crate::keys::remember(&live.app_dir, &fingerprint).unwrap();
        let accepted = row(&live, "Accepted key");
        assert_eq!(accepted.value, fingerprint);
        assert!(accepted.note.contains("the same key this build carries"), "{}", accepted.note);

        // And a machine pinned to a different key says something else, without pretending it is an error.
        live.hint.set("");
        crate::keys::remember(&live.app_dir, "9C11 0022").unwrap();
        let other = row(&live, "Accepted key");
        assert_eq!(other.value, "9C11 0022");
        assert!(!other.note.contains("the same key"), "{}", other.note);
        assert!(other.note.contains("k types another fingerprint"), "{}", other.note);
    }

    fn a_window(tag: &str) -> (Live, AskDesk) {
        use proxtrace_core::audit::Chain;
        use proxtrace_core::jail::Jail;
        use proxtrace_core::kernel::Kernel;
        use proxtrace_core::policy::{Cap, Policy};
        use proxtrace_server::pairing::PairingRoom;
        use proxtrace_core::tool::Manifest;
        use proxtrace_server::tools::ToolHost;

        struct NoTools;
        impl ToolHost for NoTools {
            fn list(&self) -> Vec<Manifest> {
                Vec::new()
            }
            fn call(
                &mut self,
                _tool: &str,
                _command: &str,
                _args: &serde_json::Map<String, serde_json::Value>,
            ) -> Result<serde_json::Value, proxtrace_core::errors::ToolError> {
                Ok(serde_json::json!({}))
            }
        }

        let base = std::env::temp_dir().join(format!("proxtrace-live-{}", tag));
        std::fs::remove_dir_all(&base).ok();
        std::fs::create_dir_all(base.join("ws")).unwrap();
        let root = base.join("ws").to_string_lossy().to_string();
        let kernel = Kernel::new(
            Jail::new(&root, false),
            Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write),
            Chain::new(Box::new(proxtrace_core::audit::VecSink::default())),
            Box::new(proxtrace_platform::ThisMachine),
            10,
        );
        let (notices, inbox) = std::sync::mpsc::channel();
        let desk = AskDesk::attended();
        let perms = Arc::new(Mutex::new(ToolPerms::new()));
        let kernel = Arc::new(Mutex::new(kernel));
        let server = Server::new_shared(kernel.clone(), PairingRoom::new(), "ses_test", notices, Box::new(NoTools))
            .answering_to(desk.clone(), perms.clone());
        let live = Live::new(
            Arc::new(Mutex::new(server)),
            inbox,
            None,
            base.join("app"),
            root,
            "ses_test".to_string(),
            Settings::default(),
            WorkspacePolicy::first_session(),
            Vec::new(),
            base.join("audit.log"),
            "http://127.0.0.1:9".to_string(),
            0,
            desk.clone(),
            perms,
            kernel,
            None,
            Arc::new(Mutex::new(proxtrace_core::perm::Admission::default())),
        );
        (live, desk)
    }

    /// O-6, as decided: all three lines, automatically, the moment somebody is at the door — and again if the tunnel
    /// address turns up while they are still there, because the three lines name the address.
    #[test]
    fn the_door_hands_over_the_address_the_code_and_the_session_in_one_go() {
        let (mut live, _desk) = a_window("door");
        assert_eq!(live.door_lines(), None, "there are three lines to copy with nobody at the door");

        live.address = Some("https://some-tunnel.trycloudflare.com".to_string());
        live.code = Some("187Y0E8SCZMK".to_string());
        let text = live.door_lines().expect("three lines");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "not the heading and three lines: {:?}", lines);
        assert!(lines[0].contains("hand this to the agent"), "{:?}", lines);
        assert!(lines[1].contains("https://some-tunnel.trycloudflare.com"), "{:?}", lines);
        assert!(lines[2].contains("187Y0E8SCZMK"), "the code was left out: {:?}", lines);
        assert!(lines[3].contains("ses_test"), "the session id was left out: {:?}", lines);
    }

    /// Every prompt on the Policy tab ends with "escape to cancel", and until 1.8.8 Escape was not handled at all:
    /// the one key the screen named did nothing, and the only way out was Control-C, which nobody had been told.
    #[test]
    fn escape_cancels_a_prompt_that_promised_it_would() {
        let (mut live, _desk) = a_window("escape_cancel");
        // Set directly rather than through a key: which keys open which prompt depends on whether this platform has a
        // file picker, and this test is about the way out, not the way in.
        live.typing = Some(Typing::KeptOut(String::new()));
        live.key(Key::Escape);
        assert!(live.typing.is_none(), "escape did not close the prompt");
        // O-20: cancelling is not news. The prompt goes, the line stays quiet, and the keys are still there.
        assert!(live.hint.text().is_empty(), "a cancellation was narrated: {}", live.hint.text());

        // Control-C still works, because it always did and somebody's fingers know it.
        live.typing = Some(Typing::Grant { text: "docs".to_string(), read: true, write: true });
        live.key(Key::Interrupt);
        assert!(live.typing.is_none(), "control-c stopped cancelling");
    }

    /// A window opened now reads the whole record for this folder, including sessions from before it. Those lines are
    /// not timed from this window, and the header says how many there are so the dashes mean something.
    #[test]
    fn the_header_says_how_many_lines_came_from_before_this_window() {
        let (mut live, _desk) = a_window("earlier");
        let log = live.app_dir.parent().unwrap().join("audit.log");
        let record = |seq: u64, at: u64, kind: &str, detail: &str| {
            format!(
                "{{\"seq\":{},\"at_ms\":{},\"kind\":\"{}\",\"detail\":\"{}\",\"prev\":\"\",\"rec\":\"\"}}\n",
                seq, at, kind, detail
            )
        };
        // The window's own start is fixed when the tail is made, so the test makes a tail that started after the two
        // lines it is about to read — which is exactly the shape of "this folder has a record from last night".
        std::fs::write(&log, format!("{}{}", record(0, 1, "read.done", "old.txt"), record(1, 2, "write.done", "old.md"))).unwrap();
        live.tail = crate::feed::Tail::new(log.clone(), 1_000);
        live.pump_record();
        assert_eq!(live.earlier, 2, "the old lines were not counted");
        let view = live.view();
        assert!(view.session_note.contains("2 lines from before this window"), "{}", view.session_note);
        assert_eq!(live.feed[0].at, "\u{2014}");
    }

    /// A line opens on Enter and closes on Enter, and what it says about itself is true either way.
    #[test]
    fn a_session_line_opens_and_closes_on_the_same_key() {
        let (mut live, _desk) = a_window("openline");
        live.feed.push(FeedLine {
            at: "0:01".to_string(),
            kind: "write.done".to_string(),
            detail: "notes.md".to_string(),
            facts: vec![("Path".to_string(), "notes.md".to_string()), ("Size".to_string(), "18 bytes".to_string())],
        });
        live.selected = 0;

        assert!(!live.session_open, "the pane started open");
        live.key(Key::Enter);
        assert!(live.session_open, "enter did not open the line");
        assert!(live.view().session_open);
        // O-9 items 3 and 4: opening and closing say nothing here. The detail arriving under the line and leaving
        // again is the message, and the hint box is for things the frame cannot show.
        assert!(live.hint.is_empty(), "opening the line narrated itself: {}", live.hint.text());

        live.key(Key::Enter);
        assert!(!live.session_open, "the same key did not close it");
        assert!(live.hint.is_empty(), "closing the line narrated itself: {}", live.hint.text());

        // Escape closes it too, for somebody who reached for the way out.
        live.key(Key::Enter);
        assert!(live.session_open);
        live.key(Key::Escape);
        assert!(!live.session_open, "escape did not close it");
    }

    /// The facts arrive down a channel and the line arrives by reading a file, so they are matched by kind. A fact that
    /// finds no line is dropped rather than handed to whatever happened to be next.
    #[test]
    fn the_facts_find_their_own_line_and_no_other() {
        let (mut live, _desk) = a_window("facts");
        let log = live.app_dir.parent().unwrap().join("audit.log");
        let record = |seq: u64, kind: &str, detail: &str| {
            format!(
                "{{\"seq\":{},\"at_ms\":{},\"kind\":\"{}\",\"detail\":\"{}\",\"prev\":\"\",\"rec\":\"\"}}\n",
                seq, seq * 1000, kind, detail
            )
        };
        std::fs::write(&log, format!("{}{}", record(0, "read.done", "a.txt"), record(1, "write.done", "b.md"))).unwrap();

        live.said.push_back(("write.done".to_string(), vec![("Path".to_string(), "b.md".to_string())]));
        live.said.push_back(("nothing.done".to_string(), vec![("Path".to_string(), "c.txt".to_string())]));
        live.pump_record();

        assert_eq!(live.feed.len(), 2);
        assert!(live.feed[0].facts.is_empty(), "a read was handed a write's facts: {:?}", live.feed[0].facts);
        assert_eq!(live.feed[1].facts.len(), 1, "the write did not get its facts: {:?}", live.feed[1].facts);
        assert_eq!(live.feed[1].facts[0].1, "b.md");
        // The one that matched nothing is still waiting, and will be dropped rather than guessed at.
        assert_eq!(live.said.len(), 1);
    }

    /// O-10 items 4 and 5. Enter used to open a row into its hash, path and capability notes; the two keys that act on
    /// a row then had a target that a person had to find first, on a list where every name was lit the same. The row
    /// no longer opens, the cursor is what names the target, and the hash lives on the command line.
    #[test]
    fn a_tool_row_is_a_target_for_a_and_x_and_enter_does_not_open_it() {
        let (mut live, _desk) = a_window("notools-open");
        live.tab = Tab::Tools;
        live.tool_rows = vec![proxtrace_screen::ToolRow {
            name: "fs.write".to_string(),
            caps: "write".to_string(),
            note: "replace a file whole".to_string(),
            state: proxtrace_screen::ToolState::Builtin,
        }];
        live.selected = 0;

        live.key(Key::Enter);
        assert!(live.hint.is_empty(), "enter still narrated itself: {}", live.hint.text());
        // Nothing opened, because there is nothing to open: the row is the whole story now.
        assert_eq!(live.tool_rows.len(), 1);
    }

    /// O-14. One row covers a file and a folder now, and the ceremony moved with it: the row can be allowed, and the
    /// mode can never be `auto`, because a folder delete always asks whoever is at the window.
    #[test]
    fn a_delete_row_can_be_allowed_and_its_mode_can_never_be_made_silent() {
        let (mut live, _desk) = a_window("delete-row");
        live.tab = Tab::Policy;
        // The row exists, and it starts denied like every row that nobody has said anything about.
        let rows = live.view().policy;
        assert!(rows.iter().any(|row| row.cap == "delete"), "no row for delete: {:?}", rows);
        let at = rows.iter().position(|row| row.cap == "delete").expect("no row for delete");
        assert!(rows[at].restrictive, "delete started allowed");

        // The capability itself flips, because allowing it is the person's decision to make.
        live.selected = at;
        live.key(Key::Enter);
        assert!(!live.view().policy[at].restrictive, "Enter did not allow it");
        live.key(Key::Enter);
        assert!(live.view().policy[at].restrictive, "Enter did not deny it again");

        // `A` on its mode row refuses rather than making a folder delete silent.
        let view = live.view();
        let modes = view.modes.clone();
        let which = modes.iter().position(|row| row.name == "fs.delete").expect("no mode row for fs.delete");
        live.selected = view.policy.len() + view.grants.len() + view.ignores.len() + which;
        live.key(Key::Character('A'));
        assert!(live.hint.text().contains("always asks"), "{}", live.hint.text());
        let tool = live.view().modes.iter().find(|row| row.name == "fs.delete").cloned().unwrap();
        assert_eq!(tool.mode, "ask", "A made the folder delete silent");
        // Denying it is still allowed: a mode that could not be tightened would be worse than one that cannot be
        // loosened.
        live.key(Key::Character('D'));
        let tool = live.view().modes.iter().find(|row| row.name == "fs.delete").cloned().unwrap();
        assert_eq!(tool.mode, "deny", "D did not deny it");
    }

    /// And the rows on that tab are the four capabilities this build has, with no `delete_tree` left behind: a row that
    /// nothing enforces is worse than no row, because it looks like a decision.
    #[test]
    fn the_capability_rows_are_the_ones_the_kernel_enforces() {
        let (live, _desk) = a_window("caps");
        let names: Vec<String> = live.view().policy.iter().map(|row| row.cap.clone()).collect();
        assert_eq!(names, vec!["read", "write", "delete", "env"], "{:?}", names);
        let tools: Vec<String> = live.view().modes.iter().map(|row| row.name.clone()).collect();
        assert!(!tools.iter().any(|name| name == "fs.delete_tree" || name == "fs.rmdir"), "{:?}", tools);
    }

    /// O-10 item 2. `[` and `]` used to step over a section with no rows, so on a fresh policy the two keys could not
    /// reach `Paths` or `Kept out` at all — the tab said they were empty without letting anybody go and look. Now the
    /// cursor parks on the section's own line, and the keys walk all four whatever is in them.
    #[test]
    fn the_sections_of_a_tab_are_one_key_apart_including_the_empty_ones() {
        let (mut live, _desk) = a_window("sections");
        live.tab = Tab::Policy;
        live.selected = 0;
        assert_eq!(live.view().active_section(), Some(0), "the cursor did not start in the first section");
        let sections = live.view().sections();
        assert_eq!(sections[1].count, 0, "this window was supposed to have no paths in it");
        assert_eq!(sections[2].count, 0, "this window was supposed to have nothing kept out");

        // One press, one section: onto the empty `Paths`, which is a place now.
        live.key(Key::Character(']'));
        assert_eq!(live.view().active_section(), Some(1), "the empty section was stepped over again");
        assert_eq!(live.section_cursor, Some(1));
        assert!(live.hint.text().is_empty(), "a page turn said something: {}", live.hint.text());
        // And nothing is under the cursor, so a key that acts on "the row" has no row to act on.
        assert_eq!(live.policy_row(), None);

        live.key(Key::Character(']'));
        assert_eq!(live.view().active_section(), Some(2), "kept out was stepped over");
        live.key(Key::Character(']'));
        assert_eq!(live.view().active_section(), Some(3));
        assert_eq!(live.section_cursor, None, "a section with rows should leave the cursor on a row");
        assert_eq!(live.selected, sections[3].first);
        // At the last section the same key does nothing, and says nothing: the rail shows where the end is.
        live.key(Key::Character(']'));
        assert!(live.hint.text().is_empty(), "the end of the sections was narrated: {}", live.hint.text());

        // `[` comes back through the empty ones and stops at the first section rather than wrapping to the last.
        for _ in 0..3 {
            live.key(Key::Character('['));
        }
        assert_eq!(live.view().active_section(), Some(0));
        assert_eq!(live.section_cursor, None);
        assert_eq!(live.selected, 0);
        live.key(Key::Character('['));
        assert!(live.hint.text().is_empty(), "the first section was announced: {}", live.hint.text());

        // O-13 (1.10.0): one section per page, so the arrows stay on the page. A parked cursor has no rows and the
        // arrows leave it parked; the cursor stops at the last row of its own section rather than crossing into one
        // that is not drawn.
        live.key(Key::Character(']'));
        assert_eq!(live.section_cursor, Some(1));
        live.key(Key::Down);
        assert_eq!(live.section_cursor, Some(1), "an arrow unparked a cursor on a page with no rows");
        live.key(Key::Character('['));
        assert_eq!(live.view().active_section(), Some(0));
        let first_rows = sections[0].count;
        for _ in 0..first_rows + 2 {
            live.key(Key::Down);
        }
        assert_eq!(live.selected, first_rows - 1, "the arrow walked off the end of its own page");
        assert_eq!(live.view().active_section(), Some(0));
        // And the page it comes back to is the row it was left on, not the top of it.
        live.key(Key::Character(']'));
        live.key(Key::Character(']'));
        live.key(Key::Character(']'));
        live.key(Key::Character('['));
        live.key(Key::Character('['));
        live.key(Key::Character('['));
        assert_eq!(live.selected, first_rows - 1, "coming back to a section lost the row it was left on");
    }

    /// O-17 (1.10.0). `Enter` is the key that changes the row under the cursor, on every tab. On Settings that means a
    /// switch cycles and a fact row says where the thing is acted on, because a fact row that swallowed the key would
    /// leave a person unable to tell a broken key from a row with nothing to change.
    #[test]
    fn enter_on_a_settings_row_changes_a_switch_and_explains_a_fact() {
        let (mut live, _desk) = a_window("settings-enter");
        live.tab = Tab::Settings;
        live.section_cursor = None;

        let at = live.view().settings.iter().position(|row| row.name == "Motion").expect("no motion row");
        live.selected = at;
        let before = live.settings.motion;
        live.key(Key::Enter);
        assert_eq!(live.settings.motion, !before, "Enter did not flip the switch");

        // A fact row: the session id is not a switch, and the answer names the key that does carry it.
        let at = live.view().settings.iter().position(|row| row.name == "Session").expect("no session row");
        live.selected = at;
        live.hint.set("");
        live.key(Key::Enter);
        assert!(live.hint.text().contains("c copies it"), "{}", live.hint.text());
    }

    /// O-20. The line at the bottom is not a narrator. A switch that flipped, a folder that was read again and a page
    /// that turned are all on the screen already; saying so takes the keys away for six seconds to repeat them.
    #[test]
    fn what_happened_in_front_of_you_is_not_announced() {
        let (mut live, _desk) = a_window("quiet");
        live.tab = Tab::Settings;
        live.section_cursor = None;
        let at = live.view().settings.iter().position(|row| row.name == "Motion").expect("no motion row");
        live.selected = at;
        live.key(Key::Enter);
        assert!(live.hint.text().is_empty(), "a switch that flipped was narrated: {}", live.hint.text());

        // Reading the tools folder again repaints the rows it read; the line has nothing to add.
        live.tab = Tab::Tools;
        live.key(Key::Character('r'));
        assert!(live.hint.text().is_empty(), "reading the folder again was narrated: {}", live.hint.text());

        // A page turn puts a heading and a sentence at the top of the page. Not at the bottom as well.
        live.tab = Tab::Policy;
        live.section_cursor = Some(0);
        live.key(Key::Character(']'));
        assert!(live.hint.text().is_empty(), "a page turn said something: {}", live.hint.text());
    }

    /// O-16 (1.10.0). The program registers itself in installed apps before anything else on every run, so the key that
    /// did it by hand is gone — and with it the guide line that had been promising to open the program's folder.
    #[test]
    fn the_register_key_and_its_guide_line_are_gone() {
        let (mut live, _desk) = a_window("no-register");
        live.tab = Tab::Settings;
        live.hint.set("");
        live.key(Key::Character('r'));
        assert!(live.hint.text().is_empty(), "r still does something: {}", live.hint.text());
        let view = live.view();
        let frame = proxtrace_screen::render::render(&view, proxtrace_screen::Size::new(110, 30), 0);
        let all: String =
            (0..30).map(|row| proxtrace_screen::cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(!all.contains("open the folder this program is in"), "the false guide line is still drawn:\n{}", all);
    }

    /// O-19 (1.11.0). The arrows are a plain list on the two tabs that have no sections. 1.10.0 made them page-clamped
    /// and `active_page()` answers `None` when a tab has no sections — so on Session and Tools both arrows did nothing,
    /// which on Tools meant `a` and `x` had no reachable target at all.
    #[test]
    fn the_arrows_move_on_the_two_tabs_that_have_no_sections() {
        let (mut live, _desk) = a_window("arrows");
        // Session: a feed of two lines.
        for (at, kind) in [("0:01", "write.done"), ("0:02", "read.done")] {
            live.feed.push(FeedLine {
                at: at.to_string(),
                kind: kind.to_string(),
                detail: "notes.md".to_string(),
                facts: Vec::new(),
            });
        }
        live.tab = Tab::Session;
        live.selected = 0;
        live.key(Key::Down);
        assert_eq!(live.selected, 1, "Down did nothing on the Session tab");
        live.key(Key::Up);
        assert_eq!(live.selected, 0, "Up did nothing on the Session tab");
        // And it stops at the ends rather than wrapping.
        for _ in 0..5 {
            live.key(Key::Down);
        }
        assert!(live.selected < live.view().row_count().max(1), "the Session cursor ran off the list");
        let end = live.selected;
        live.key(Key::Down);
        assert_eq!(live.selected, end, "the Session cursor went past the last line");

        // Tools: built-in tools are rows, so the cursor has somewhere to go and `a`/`x` have a target.
        live.tab = Tab::Tools;
        live.selected = 0;
        live.key(Key::Down);
        assert_eq!(live.selected, 1, "Down did nothing on the Tools tab");
        live.key(Key::Up);
        assert_eq!(live.selected, 0, "Up did nothing on the Tools tab");
    }

    /// O-13 (1.10.0). The Policy tab draws one section per page, so the last page is the tools and nothing else: its
    /// name, its sentence, and its rows — proved here because a frame is a frame, and the pty harness cannot be relied
    /// on to show the page a key just reached.
    #[test]
    fn the_last_section_draws_the_tools_and_nothing_else() {
        let (mut live, _desk) = a_window("pages");
        live.tab = Tab::Policy;
        live.selected = 0;
        for _ in 0..3 {
            live.key(Key::Character(']'));
        }
        assert_eq!(live.view().active_section(), Some(3), "three jumps did not reach the last section");
        let view = live.view();
        let frame = proxtrace_screen::render::render(&view, proxtrace_screen::Size::new(100, 40), 0);
        let all: String =
            (0..40).map(|row| proxtrace_screen::cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(all.contains("what each tool does without asking"), "no heading for the page:\n{}", all);
        assert!(all.contains("fs.write"), "the page does not show the tools:\n{}", all);
        // And the three sections that are not on this page are not on this page.
        assert!(!all.contains("no path has its own permission"), "another page was drawn:\n{}", all);
        assert!(!all.contains("nothing is kept out"), "another page was drawn:\n{}", all);
        assert!(!all.contains("reads a file it was given"), "a capability page was drawn:\n{}", all);
    }

    /// O-17 on a path row: `Enter` cycles the two flags rather than doing nothing, and the order is the one the note
    /// says — both, read only, write only, shut.
    #[test]
    fn enter_on_a_path_row_cycles_read_and_write() {
        let (mut live, _desk) = a_window("path-enter");
        live.tab = Tab::Policy;
        // A grant on a path that is not there describes nothing, and the app refuses to make one.
        std::fs::create_dir_all(Path::new(&live.workspace).join("docs")).unwrap();
        live.grant("docs", true, true);
        let at = live.view().policy.len();
        live.selected = at;
        live.section_cursor = None;

        // Three states: "neither" would be a row that should not exist, and `x` is the key that removes one.
        for expected in [(true, false), (false, true), (true, true)] {
            live.key(Key::Enter);
            let grant = live.policy.grants.iter().find(|grant| grant.path == "docs").cloned().expect("the grant went");
            assert_eq!((grant.read, grant.write), expected, "the cycle went somewhere else: {}", live.hint.text());
        }
        // A pattern has no value to change, and the key says where the removing key is rather than doing nothing.
        live.ignore("secrets", true);
        let at = live.view().policy.len() + live.policy.grants.len();
        live.selected = at;
        live.key(Key::Enter);
        assert!(live.hint.text().contains("takes it away") || live.hint.text().contains("x takes"), "{}", live.hint.text());
    }

    #[test]
    fn a_question_is_answered_from_the_window_with_y_and_n_and_t() {
        let (mut live, desk) = a_window("keys");

        // An agent is stopped, waiting. The person presses y.
        let yes = Answer::Accept;
        let holding = {
            let desk = desk.clone();
            std::thread::spawn(move || desk.raise("fs.write", "write notes.md", 1_000))
        };
        for _ in 0..300 {
            if desk.head().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        live.pump();
        assert_eq!(live.view().ask.map(|ask| ask.line()), Some("fs.write wants to write notes.md".to_string()));
        live.key(Key::Character('y'));
        assert_eq!(holding.join().unwrap(), yes);
        assert!(desk.head().is_none(), "an answered question must not stay on the screen");
        assert_eq!(live.view().ask, None);
    }

    #[test]
    fn t_types_a_sentence_the_agent_reads_and_escape_refuses_without_one() {
        let (mut live, desk) = a_window("note");
        let holding = {
            let desk = desk.clone();
            std::thread::spawn(move || desk.raise("fs.write", "write generated.json", 1_000))
        };
        for _ in 0..300 {
            if desk.head().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        live.key(Key::Character('t'));
        for letter in "keep it".chars() {
            live.key(Key::Character(letter));
        }
        assert_eq!(
            live.typing.as_ref().map(|typing| typing.line()),
            Some("why not, for the agent: keep it_   (enter refuses with this sentence, escape refuses with none)".to_string())
        );
        live.key(Key::Enter);
        assert_eq!(holding.join().unwrap(), Answer::DenyNote("keep it".to_string()));

        // The same key with nothing typed is a plain refusal, which is a different thing and says so.
        let holding = {
            let desk = desk.clone();
            std::thread::spawn(move || desk.raise("fs.delete", "delete notes.md", 1_200))
        };
        for _ in 0..300 {
            if desk.head().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        live.key(Key::Character('t'));
        live.key(Key::Enter);
        assert_eq!(holding.join().unwrap(), Answer::Deny);
    }

    #[test]
    fn the_keys_that_are_letters_elsewhere_are_the_answers_while_a_question_is_up() {
        let (mut live, desk) = a_window("letters");
        let holding = {
            let desk = desk.clone();
            std::thread::spawn(move || desk.raise("fs.write", "write a file", 1_000))
        };
        for _ in 0..300 {
            if desk.head().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(live.tab, Tab::Session);
        // `t` opens the note rather than switching tabs, and `y` answers rather than doing nothing.
        live.key(Key::Character('t'));
        assert!(live.typing.is_some());
        live.key(Key::Interrupt);
        assert!(live.typing.is_none(), "escape should abandon the note");
        live.key(Key::Character('n'));
        assert_eq!(holding.join().unwrap(), Answer::Deny);
    }


    /// Until 1.8.5 only `read` and `write` had keys on the Policy tab, so `delete` and `env` were drawn and
    /// could not be changed without dropping to a terminal. The row under the cursor is the thing Enter acts on, which
    /// is what the cursor is for.
    #[test]
    fn enter_flips_the_capability_row_the_cursor_is_on_and_says_what_the_others_need() {
        let (mut live, _desk) = a_window("flip");
        live.tab = Tab::Policy;
        // The rows are read, write, delete, env in that order, and delete is the third.
        let delete = live.view().policy.iter().position(|row| row.cap.eq_ignore_ascii_case("delete")).unwrap();
        live.selected = delete;
        let before = live.policy.allows("delete");
        live.key(Key::Enter);
        assert_eq!(live.policy.allows("delete"), !before, "Enter did not flip the delete row");
        // O-20: the row's value is the answer, drawn on the row. The bottom line is not asked to repeat it.
        assert!(live.hint.text().is_empty(), "a switch that flipped itself was narrated: {}", live.hint.text());
        // And back again, so the test leaves nothing behind in the policy it just wrote.
        live.key(Key::Enter);
        assert_eq!(live.policy.allows("delete"), before);

        // O-17 (1.10.0): on a tool row Enter changes the mode itself, stricter first — ask, then deny, then auto — so
        // one press can never make a tool run unasked.
        live.selected = live.view().row_count() - 1;
        let name = match live.policy_row() {
            Some(PolicyRowRef::Tool(name)) => name,
            other => panic!("the last row is not a tool: {:?}", other),
        };
        let mode = live.view().modes.iter().find(|row| row.name == name).cloned().unwrap().mode;
        assert_eq!(mode, "ask", "this test expects the default");
        live.key(Key::Enter);
        let after = live.view().modes.iter().find(|row| row.name == name).cloned().unwrap().mode;
        assert_eq!(after, "deny", "Enter did not tighten the mode first: {}", live.hint.text());
        live.key(Key::Enter);
        let after = live.view().modes.iter().find(|row| row.name == name).cloned().unwrap().mode;
        assert_eq!(after, "run", "Enter did not go on to auto: {}", live.hint.text());
        live.key(Key::Character('S'));
    }

    #[test]
    fn the_window_still_draws_while_a_request_is_holding_the_server() {
        // Found by being the agent on the far end: a held write took the server's lock, a frame needed the same lock
        // to read the record, and the window stopped drawing *and* stopped reading keys — so the question it was
        // showing could not be answered and the person was locked out until the timeout ran out. The window draws
        // from its own handle on the kernel now; this test holds the server and checks that drawing does not care.
        let (mut live, desk) = a_window("drawing");
        let held = {
            let desk = desk.clone();
            std::thread::spawn(move || desk.raise("fs.write", "write notes.md", 1_000))
        };
        for _ in 0..300 {
            if desk.head().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let holding = {
            let server = live.server.clone();
            std::thread::spawn(move || {
                let guard = server.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                std::thread::sleep(Duration::from_millis(700));
                drop(guard);
            })
        };
        // Let the guard be taken before the frame is drawn.
        std::thread::sleep(Duration::from_millis(150));
        let started = std::time::Instant::now();
        let view = live.view();
        let drawn = started.elapsed();
        assert!(
            drawn < Duration::from_millis(200),
            "drawing waited {:?} for a lock a held request is holding",
            drawn
        );
        assert_eq!(view.ask.map(|ask| ask.line()), Some("fs.write wants to write notes.md".to_string()));
        // The keys work too, while the server is still held: answering a question is the desk's business, and the
        // desk is not the server.
        live.key(Key::Character('n'));
        assert_eq!(held.join().unwrap(), Answer::Deny);
        holding.join().unwrap();
    }

    #[test]
    fn a_tool_can_be_set_to_run_ask_or_deny_from_the_policy_tab_and_it_is_saved() {
        let (mut live, _desk) = a_window("modes");
        live.tab = Tab::Policy;
        // The tool rows come after the capabilities, the paths and the patterns, so the cursor is moved to the first
        // tool by counting what comes before it, which is what a person does visually.
        let caps = crate::settings::ENFORCED.len();
        live.selected = caps + live.policy.grants.len() + live.ignoring.len();
        assert_eq!(live.policy_row(), Some(PolicyRowRef::Tool("fs.read".to_string())));
        live.key(Key::Character('S'));
        assert_eq!(live.tool_modes()[0].mode, Mode::Ask);
        // The file the next run reads says the same thing, and it says only what changed.
        let saved = crate::settings::load_policy(&live.app_dir, &live.workspace).unwrap().unwrap();
        assert_eq!(saved.tools.get("fs.read"), Some(&Mode::Ask));
        assert_eq!(saved.tools.len(), 1, "a folder should keep the changes, not eleven agreements");
        live.key(Key::Character('D'));
        assert_eq!(live.tool_modes()[0].mode, Mode::Deny);
        // Back to the default and the row is forgotten rather than stored as a decision.
        live.key(Key::Character('A'));
        assert_eq!(live.tool_modes()[0].mode, Mode::Auto);
        let saved = crate::settings::load_policy(&live.app_dir, &live.workspace).unwrap().unwrap();
        assert!(saved.tools.is_empty(), "{:?}", saved.tools);
    }

    /// 2.1.1. The seven tools that shipped in 2.1.0 had no rows on the Policy tab, because a row only existed once
    /// somebody had changed a mode — which nobody could do, because there was no row. This is the fix, seen from
    /// where a person sees it: a tool that is running is a row, before anyone has touched it.
    #[test]
    fn a_tool_that_is_running_is_a_row_on_the_policy_tab_without_being_touched_first() {
        let (mut live, _desk) = a_window("registered");
        live.tab = Tab::Policy;
        {
            let mut perms = live.perms.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            perms.register("find", "search a folder", Mode::Auto);
            perms.register("pwsh", "run PowerShell", Mode::Ask);
        }
        let rows = live.tool_modes();
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert!(names.contains(&"find") && names.contains(&"pwsh"), "{:?}", names);
        let pwsh = rows.iter().position(|row| row.name == "pwsh").expect("pwsh has no row to point at");
        assert_eq!(rows[pwsh].what, "run PowerShell", "the row should say what the tool is for");

        // Walking down to it and refusing it works, and it is written down for the next run.
        let caps = crate::settings::ENFORCED.len();
        live.selected = caps + live.policy.grants.len() + live.ignoring.len() + pwsh;
        assert_eq!(live.policy_row(), Some(PolicyRowRef::Tool("pwsh".to_string())));
        live.key(Key::Character('D'));
        let saved = crate::settings::load_policy(&live.app_dir, &live.workspace).unwrap().unwrap();
        assert_eq!(saved.tools.get("pwsh"), Some(&Mode::Deny), "{:?}", saved.tools);
        assert_eq!(saved.tools.len(), 1, "only the tool that was refused should be stored");
    }
    #[test]
    fn conversation_commands_preserve_audit_and_close_cleanly() {
        use proxtrace_screen::Panel;
        let (mut live, _desk) = a_window("chat-ui");
        let count = live.feed.len();
        {
            let mut chat = crate::conversation::Conversation::new(&mut live);
            for command in ["/help", "/status", "/folder", "/clear", "/unknown"] {
                for c in command.chars() { chat.key(Key::Character(c)); }
                chat.key(Key::Enter);
            }
            let frame = chat.frame(proxtrace_screen::Size::new(100, 24), 0);
            assert!(frame.text().contains("Commande inconnue"));
            let tiny = chat.frame(proxtrace_screen::Size::new(20, 5), 0);
            assert_eq!(tiny.height(), 5);
            for c in "/quit".chars() { chat.key(Key::Character(c)); }
            chat.key(Key::Enter);
            assert!(chat.done());
        }
        assert_eq!(live.feed.len(), count, "/clear must not erase the audit feed");
    }

    #[test]
    fn conversation_routes_real_messages_and_opens_existing_panels() {
        use proxtrace_screen::Panel;
        let (mut live, _desk) = a_window("chat-routing");
        live.kernel.lock().unwrap().set_state(proxtrace_core::session::State::Admitted);
        let transport = live.server.lock().unwrap().chat();
        let mut ui = crate::conversation::Conversation::new(&mut live);
        for c in "Bonjour à l’agent".chars() { ui.key(Key::Character(c)); }
        ui.key(Key::Enter);
        assert_eq!(transport.lock().unwrap().poll(0).unwrap(), vec![(1, "Bonjour à l’agent".into())]);
        transport.lock().unwrap().receive("Réponse vraiment distante".into()).unwrap();
        ui.tick();
        assert!(ui.frame(proxtrace_screen::Size::new(120, 30), 0).text().contains("Agent · Réponse vraiment distante"));
        for command in ["/permissions", "/journal", "/pair"] {
            for c in command.chars() { ui.key(Key::Character(c)); }
            ui.key(Key::Enter);
            let frame = ui.frame(proxtrace_screen::Size::new(120, 30), 0);
            assert!(frame.text().contains("Policy"));
            ui.key(Key::Escape);
            assert!(ui.frame(proxtrace_screen::Size::new(120, 30), 0).text().contains("chat-v1 requis"));
        }
    }

    #[test]
    fn conversation_emergency_outranks_text_and_revokes_authority() {
        use proxtrace_screen::Panel;
        let (mut live, desk) = a_window("host-stop");
        let host = live.host.clone();
        host.lock().unwrap().grant().unwrap();
        live.typing = Some(Typing::KeptOut("draft".into()));
        {
            let mut ui = crate::conversation::Conversation::new(&mut live);
            ui.key(Key::Emergency);
            assert!(ui.done());
        }
        assert!(desk.is_closed());
        assert!(host.lock().unwrap().ticket().is_none());
        assert!(host.lock().unwrap().grant().is_err());
        assert_eq!(live.kernel.lock().unwrap().state(), proxtrace_core::session::State::Revoked);
    }

    #[test]
    fn conversation_access_requires_warning_confirmation_and_is_revocable() {
        use proxtrace_screen::Panel;
        let (mut live, _desk) = a_window("host-confirm");
        live.kernel.lock().unwrap().set_state(proxtrace_core::session::State::Admitted);
        let host = live.host.clone();
        let mut ui = crate::conversation::Conversation::new(&mut live);
        let send = |ui: &mut crate::conversation::Conversation<'_>, text: &str| {
            for c in text.chars() { ui.key(Key::Character(c)); }
            ui.key(Key::Enter);
        };
        send(&mut ui, "/access confirm-execution");
        assert!(host.lock().unwrap().ticket().is_none());
        send(&mut ui, "/access request-execution");
        assert!(host.lock().unwrap().ticket().is_none());
        send(&mut ui, "/access confirm-execution");
        assert_eq!(host.lock().unwrap().ticket().is_some(), !proxtrace_platform::controlled::elevated().unwrap());
        ui.key(Key::RevokeHost);
        assert!(host.lock().unwrap().ticket().is_none());
    }

    #[test]
    fn conversation_full_profile_requires_explicit_confirmation_and_revoke_clears_pending() {
        use proxtrace_screen::Panel;
        let (mut live, _desk) = a_window("host-full-confirm");
        live.kernel.lock().unwrap().set_state(proxtrace_core::session::State::Admitted);
        let host = live.host.clone();
        let mut ui = crate::conversation::Conversation::new(&mut live);
        let send = |ui: &mut crate::conversation::Conversation<'_>, text: &str| {
            for c in text.chars() { ui.key(Key::Character(c)); }
            ui.key(Key::Enter);
        };
        send(&mut ui, "/access confirm-profile");
        assert!(host.lock().unwrap().ticket().is_none());
        send(&mut ui, "/access full 60");
        assert!(host.lock().unwrap().ticket().is_none());
        ui.key(Key::RevokeHost);
        send(&mut ui, "/access confirm-profile");
        assert!(host.lock().unwrap().ticket().is_none());
        send(&mut ui, "/access full 60");
        send(&mut ui, "/access confirm-profile");
        let elevated = proxtrace_platform::controlled::elevated().unwrap();
        assert_eq!(host.lock().unwrap().ticket().is_some(), !elevated);
        if !elevated { assert_eq!(host.lock().unwrap().rule(), proxtrace_core::access::Rule::Auto); }
        ui.key(Key::Emergency);
        assert!(host.lock().unwrap().ticket().is_none());
    }

    #[test]
    fn conversation_setup_and_dashboard_are_real_local_controls_not_remote_consent() {
        use proxtrace_screen::{Panel, Size};
        let (mut live, _desk) = a_window("product-dashboard");
        live.kernel.lock().unwrap().set_state(proxtrace_core::session::State::Admitted);
        let host = live.host.clone();
        let mut ui = crate::conversation::Conversation::new(&mut live);
        let send = |ui: &mut crate::conversation::Conversation<'_>, text: &str| {
            for c in text.chars() { ui.key(Key::Character(c)); } ui.key(Key::Enter);
        };
        send(&mut ui, "/setup"); send(&mut ui, "3"); send(&mut ui, "60");
        assert!(host.lock().unwrap().ticket().is_none(), "wizard must not silently activate");
        send(&mut ui, "/access confirm-profile");
        assert_eq!(host.lock().unwrap().ticket().is_some(), !proxtrace_platform::controlled::elevated().unwrap());
        send(&mut ui, "/dashboard");
        let frame = ui.frame(Size { columns: 100, rows: 30 }, 0);
        assert!(frame.line(0).contains("POSTE DE CONTRÔLE"));
        assert!(frame.line(1).contains("token="));
        ui.key(Key::RevokeHost);
        assert!(host.lock().unwrap().ticket().is_none());
        ui.key(Key::Escape);
        send(&mut ui, "/recap");
        send(&mut ui, "/setup");
        send(&mut ui, "/stop"); // Typed emergency must bypass the wizard too.
        assert!(host.lock().unwrap().grant().is_err());
        assert!(host.lock().unwrap().mission()["total_events"].as_u64().unwrap() > 0);
    }

}
