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
    /// The tool whose detail is open on the Tools tab, by name.
    pub expanded: Option<String>,
    /// Whether the Session tab is showing the line under the cursor in full. The same idea as `expanded`, for an act
    /// rather than a program, and separate because the two tabs can be open at once and closing one is not closing
    /// the other.
    pub session_open: bool,
    /// Where the last problem report went, if one has been written this session.
    pub reported: Option<PathBuf>,
    /// The contents of the tools folder, as last read. Refreshed by `r` and once when the session starts.
    pub tool_rows: Vec<proxtrace_screen::ToolRow>,
    /// Whether there is a tunnel helper, and a fetch of one while it is running.
    pub helper: Helper,
    /// What the jail keeps out: the person's policy list with the folder's own `.harnessignore` merged into it. This
    /// is the list the kernel is given, so the two can never drift apart.
    pub ignoring: Vec<String>,
    /// One line about the folders lent to this session, in the words the policy tab uses.
    pub lent_note: String,
    /// The note last handed over: on the clipboard, in the record, and available again on `c`.
    pub handoff_note: String,
    /// What the server said each act was, waiting for the line in the record it belongs to.
    ///
    /// The two arrive by different roads — the record is a file read from a byte offset, the facts come down a channel
    /// — so they are matched by kind, oldest first, and a fact that never finds its line is dropped rather than
    /// attached to whatever happens to be next. Nothing here is written down: the record is the record.
    pub said: std::collections::VecDeque<(String, Vec<(String, String)>)>,
    /// A line being typed on the Policy tab: which list it will go into, and what has been typed so far. `None` when
    /// nothing is being typed, which is most of the time.
    pub typing: Option<Typing>,
    /// The lent folders as read, so the kernel can be given exactly what the line above describes.
    pub lent: crate::lend::Parsed,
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
    /// Lines for the printed mode. The screen ignores them: it has the same facts, arranged.
    pub output: Vec<String>,
    pub done: bool,
    /// A newer release, if there is one: found once at startup by a thread, so a slow or refused connection
    /// cannot hold up the window or the session.
    pub update_available: Option<crate::release::Latest>,
    /// One sentence about the last check, shown on the Settings tab whether or not there is anything to do.
    pub update_note: String,
    /// The version a person has been asked about and not yet answered.
    update_asking: Option<String>,
    /// Started, so the check happens once rather than on every frame.
    update_check_started: bool,
    /// Where the background check answers. `None` until it starts, and taken the first time there is news.
    update_news: Option<Receiver<Result<crate::release::Latest, String>>>,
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
            expanded: None,
            session_open: false,
            helper: Helper::None,
            ignoring: Vec::new(),
            lent_note: String::new(),
            handoff_note: String::new(),
            said: std::collections::VecDeque::new(),
            typing: None,
            lent: crate::lend::Parsed { lent: Vec::new(), refused: Vec::new() },
            kernel,
            agent_name,
            admission,
            desk,
            perms,
            announced_ask: 0,
            fetching: None,
            output: Vec::new(),
            done: false,
            update_available: None,
            update_note: "not checked yet".to_string(),
            update_asking: None,
            update_check_started: false,
            update_news: None,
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
        self.pump_update();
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
        let returning = crate::paths::load_paired(&self.app_dir, &self.workspace).map(|(name, _)| name);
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
                    self.copy_door();
                    self.hint.set(format!("{} is asking. the three lines are on the clipboard.", name));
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
                    self.hint.set(format!("{} is in", name));
                    self.output.push(format!("paired: {}", name));
                    self.output.push("session: admitted".to_string());
                    match crate::paths::save_paired(&self.app_dir, &self.workspace, &name, &public) {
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
        self.hint.set(format!("{} — y lets it run, n refuses, t refuses with a note", ask.line()));
        // The tab is not changed. The question is drawn above the keys on every tab, and moving somebody away from the
        // policy row they were editing would be a bigger interruption than the question itself.
    }

    /// Answer the question that is on the screen. A question that has already gone is said out loud rather than
    /// silently dropped, because the two ways it can go — timed out, or answered twice — matter to the person.
    pub fn answer_ask(&mut self, answer: Answer) {
        let Some(ask) = self.desk.head() else {
            self.hint.set("there is no question waiting");
            return;
        };
        if self.desk.answer(ask.id, answer.clone()) {
            let said = answer.said(&ask.tool);
            self.output.push(format!("ask: {}", said));
            self.hint.set(said);
        } else {
            self.hint.set(format!("{} was already answered or has gone", ask.tool));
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
        {
            let mut perms = self.perms.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            perms.set(tool, mode);
            // The policy file keeps only what somebody changed, so the file says what a person decided rather than
            // repeating the eleven defaults back at them.
            self.policy.tools = perms.to_map();
        }
        self.save_and_apply_policy();
        self.hint.set(format!("{}: {}. {}", tool, mode.as_str(), mode.means()));
        self.output.push(format!("permission: {} is {}", tool, mode.as_str()));
    }

    /// Take the answer from the background check the first time it is there.
    fn pump_update(&mut self) {
        let Some(receiver) = &self.update_news else { return };
        match receiver.try_recv() {
            Ok(found) => {
                self.update_news = None;
                self.took_news(found);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.update_news = None;
                self.update_note = "not checked: the check stopped before it answered".to_string();
            }
        }
    }

    fn pump_record(&mut self) {
        for RecordLine { at_ms, kind, detail } in self.tail.read() {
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

    /// Ask the repository, once and in the background, whether there is a newer release.
    ///
    /// Not in a debug build: a test that starts the program a hundred times must not ask GitHub a hundred times an
    /// hour, and the release a person runs is the one built without `debug_assertions`. Everything the answer does to
    /// the window is in [`Live::took_news`], which is where the tests point instead.
    pub fn start_update_check(&mut self) {
        if self.update_check_started {
            return;
        }
        self.update_check_started = true;
        if cfg!(debug_assertions) {
            self.update_note = "not checked in a debug build".to_string();
            return;
        }
        self.update_note = "checking".to_string();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(crate::release::latest());
        });
        self.update_news = Some(receiver);
    }

    /// What the window does with the answer. A newer release is said once, quietly, in the hint and in the record;
    /// nothing is downloaded and nothing is replaced until a person presses a key. A failure is a line on the
    /// Settings tab and nothing else, because a machine that is offline is not an emergency.
    pub fn took_news(&mut self, found: Result<crate::release::Latest, String>) {
        match found {
            Ok(latest) if crate::update::newer(latest.version(), crate::VERSION) => {
                self.update_note = format!("{} is out, and this is {}", latest.version(), crate::VERSION);
                self.hint.set(format!("{} is out. press u in Settings to install it", latest.version()));
                self.output.push(format!(
                    "update: {} is newer than {}. nothing has been downloaded. u in Settings installs it.",
                    latest.version(),
                    crate::VERSION
                ));
                self.update_available = Some(latest);
            }
            Ok(latest) => {
                self.update_note = format!("{} is the newest release", latest.version());
                self.output.push(format!("update: {} is the newest release, so there is nothing to do", latest.version()));
                self.update_available = None;
            }
            Err(reason) => {
                self.update_note = format!("not checked: {}", reason);
                self.output.push(format!("update: the newest release could not be checked: {}", reason));
                self.update_available = None;
            }
        }
    }

    /// `u` on Settings, and `y` afterwards. The download and the swap happen on this thread, which stops the window
    /// for a few seconds — the same thing the helper fetch does, and cheaper than a second thread that could replace
    /// the program out from under a frame being drawn.
    pub fn ask_to_update(&mut self) {
        let Some(latest) = self.update_available.clone() else {
            self.hint.set("there is nothing to install: no newer release has been found");
            return;
        };
        self.update_asking = Some(latest.version().to_string());
        self.hint.set(format!("install {}? y replaces this program, any other key leaves it", latest.version()));
    }

    fn install_update(&mut self) {
        self.update_asking = None;
        let Some(latest) = self.update_available.clone() else { return };
        if !cfg!(windows) {
            // Every release this project makes is a Windows program; taking one here would replace the build with
            // something that cannot run.
            self.hint.set(format!("{} is a windows program and this build is for {}", latest.version(), std::env::consts::OS));
            return;
        }
        self.hint.set(format!("fetching {} …", latest.version()));
        let outcome = (|| -> Result<String, String> {
            let fetched = crate::release::fetch_latest(None)?;
            if !crate::update::newer(&fetched.version, crate::VERSION) {
                return Err(format!("{} is not newer than {}", fetched.version, crate::VERSION));
            }
            let exe = std::env::current_exe().map_err(|e| format!("this program cannot find itself: {}", e))?;
            let previous = crate::update::swap(&exe, &fetched.bytes)?;
            crate::ledger(
                &self.app_dir,
                "update.done",
                &format!("{} replaced {} from the window, old one at {}", fetched.version, crate::VERSION, previous.display()),
            )?;
            Ok(format!("{} is installed. close this window and open it again; the old program is at {}", fetched.version, previous.display()))
        })();
        match outcome {
            Ok(line) => {
                self.update_note = format!("{} is installed, waiting to be opened", latest.version());
                self.update_available = None;
                self.hint.set("installed. close and open the window to run it");
                self.output.push(format!("update: {}", line));
            }
            Err(reason) => {
                self.hint.set(format!("nothing was replaced: {}", reason));
                self.output.push(format!("update: nothing was replaced: {}", reason));
            }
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
                    self.hint.set("that is the folder itself, so it is already the whole policy")
                }
                Some(relative) => self.grant(&relative, true, true),
                None => self.hint.set("that folder is outside this workspace, so it cannot be granted here"),
            },
            None => self.hint.set("nothing was chosen"),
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
                Some(_) => self.hint.set("that is the folder itself; keeping the whole folder out would close the session"),
                None => self.hint.set("that file is outside this workspace, so there is nothing here to keep out"),
            },
            None => self.hint.set("nothing was chosen"),
        }
    }

    /// Enter on the row under the cursor: a capability turns on or off, and anything else says what its own key is.
    fn flip_row(&mut self) {
        match self.policy_row() {
            Some(PolicyRowRef::Capability(name)) => {
                let on = !self.policy.allows(name);
                self.set_capability(name, on);
            }
            Some(PolicyRowRef::Grant(_)) => self.hint.set("a path is read or write: R and W set it, X removes it"),
            Some(PolicyRowRef::KeptOut(_)) => self.hint.set("Enter does not change a pattern; X removes it"),
            Some(PolicyRowRef::Tool(_)) => self.hint.set("a tool is auto, ask or deny: A, S and D set it"),
            None => {}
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
                    Typing::DenyNote(text) => {
                        if text.trim().is_empty() {
                            // An empty note is a plain refusal, which is a different thing and has its own key. Saying
                            // so beats storing a note that says nothing.
                            self.hint.set("nothing was typed, so it was refused without a note");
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
            "admission" => {
                let now = {
                    let mut held = self.admission.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    *held = match *held {
                        proxtrace_core::perm::Admission::Auto => proxtrace_core::perm::Admission::Manual,
                        proxtrace_core::perm::Admission::Manual => proxtrace_core::perm::Admission::Auto,
                    };
                    self.settings.pairing = *held;
                    *held
                };
                self.hint.set(format!("admission is {}. {}", now.as_str(), now.means()));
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
                detail: vec![
                    ("Where".to_string(), "inside this program, not a file to approve".to_string()),
                    (
                        "What it may use".to_string(),
                        tool.caps
                            .iter()
                            .map(|cap| format!("{} ({})", cap.as_str(), cap.means()))
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ),
                    ("Changes the disk".to_string(), if tool.changes { "yes".to_string() } else { "no".to_string() }),
                ],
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
                detail: crate::toolbox_folder::detail(&each),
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
        let here = self.view().active_section().unwrap_or(0);
        // A section with no rows starts at the same place as the one after it, so stepping onto it would look like
        // nothing happened. Those are stepped over, and the rail says "(empty)" beside them so nothing is hidden.
        let target = if direction < 0 {
            (0..here).rev().find(|at| sections[*at].first < sections[here].first && sections[*at].count > 0)
        } else {
            (here + 1..sections.len())
                .find(|at| sections[*at].first > sections[here].first && sections[*at].count > 0)
        };
        let Some(target) = target else {
            self.hint.set("there is no section that way");
            return;
        };
        self.selected = sections[target].first;
        self.hint.set(format!("{}: {}", sections[target].name.to_lowercase(), sections[target].hint));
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
            self.hint.set("nothing has happened in this session yet, so there is nothing to open.");
            return;
        }
        self.session_open = !self.session_open;
        let remembered = self.feed.get(self.selected).map(|line| line.facts.len()).unwrap_or(0);
        if !self.session_open {
            self.hint.set("closed. Enter opens it again.");
        } else if remembered == 0 {
            self.hint.set("open. this act is not remembered: the parameters are held only while the window is open.");
        } else {
            self.hint.set(format!("open: {} things to say about it. Enter closes it.", remembered));
        }
    }

    /// Open the detail under a tool, or close it if it is the one already open.
    pub fn toggle_expanded_tool(&mut self) {
        let Some(row) = self.tool_rows.get(self.selected) else { return };
        let name = row.name.clone();
        if self.expanded.as_deref() == Some(name.as_str()) {
            self.expanded = None;
            self.hint.set(format!("{} is closed again.", name));
            return;
        }
        let extra = row.detail.len();
        self.expanded = Some(name.clone());
        self.hint.set(match extra {
            0 => format!("{} has nothing more to say.", name),
            _ => format!("{} is open: {} more lines. Enter closes it.", name, extra),
        });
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
        self.agent_name = None;
        self.code = None;
        self.hint.set("forgotten. the next agent has to pair from the beginning.");
    }

    /// Start the app with a policy read from disk. Called once, before anything is served.
    pub fn apply_policy(&self) {
        let mut kernel = self.kernel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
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
                name: "Update".to_string(),
                value: match &self.update_available {
                    Some(latest) => format!("{} is out", latest.version()),
                    None => self.update_note.clone(),
                },
                note: if self.update_available.is_some() {
                    "u installs it, and nothing is downloaded until you do".to_string()
                } else {
                    String::new()
                },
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
                note: "the key an update has to be signed by".to_string(),
            },
            SettingRow {
                group: 3,
                name: "Accepted key".to_string(),
                value: crate::keys::load(&self.app_dir)
                    .fingerprint
                    .unwrap_or_else(|| "nothing yet".to_string()),
                note: "k types another fingerprint, and a key change is the one act worth typing out".to_string(),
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
            ask: self.desk.head().map(|ask| proxtrace_screen::AskRow { tool: ask.tool.clone(), summary: ask.summary.clone() }),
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
            lent_note: self.lent_note.clone(),
            settings: settings_rows,
            tool_rows: self.tool_rows.clone(),
            expanded: self.expanded.clone(),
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
            session_open: self.session_open,
        }
    }

    fn key(&mut self, key: Key) {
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
            }
            Key::Character('1') => {
                self.tab = Tab::Session;
                self.selected = 0;
            }
            Key::Character('2') => {
                self.tab = Tab::Policy;
                self.selected = 0;
            }
            Key::Character('3') => {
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
            Key::Character('4') => {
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
            // `delete`, `lend` and `env` were drawn on that tab and could not be turned on from the window at all.
            Key::Enter | Key::Character(' ') if self.tab == Tab::Session => self.open_line(),
            Key::Escape if self.tab == Tab::Session && self.session_open => self.open_line(),
            Key::Enter | Key::Character(' ') if self.tab == Tab::Policy => self.flip_row(),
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
                _ => self.hint.set("that row is not a path or a pattern, so there is nothing to take away"),
            },
            Key::Character('f') => self.forget_agent(),
            Key::Character('a') if self.tab == Tab::Settings => self.toggle_setting("admission"),
            Key::Character('m') if self.tab == Tab::Settings => self.toggle_setting("motion"),
            Key::Character('s') if self.tab == Tab::Settings => self.toggle_setting("sound"),
            Key::Character('p') if self.tab == Tab::Settings => self.toggle_setting("privacy"),
            // The update check's answer, and the one key that acts on it. `y` first, because an update that is
            // waiting for a confirmation must not swallow the `y` that answers an agent's question.
            Key::Character('y') if self.update_asking.is_some() && self.desk.head().is_none() => self.install_update(),
            Key::Character('u') if self.tab == Tab::Settings => self.ask_to_update(),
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
            // Opens and closes the rows underneath a tool: the hash it is, the hash that was approved, and what each
            // capability lets it do. Enter on a row that is already open closes it, so the same key is both.
            Key::Enter | Key::Character(' ') if self.tab == Tab::Tools => self.toggle_expanded_tool(),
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
        assert!(live.hint.text().contains("open: 2 things"), "{}", live.hint.text());

        live.key(Key::Enter);
        assert!(!live.session_open, "the same key did not close it");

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

    #[test]
    fn a_tool_row_opens_to_the_hash_it_is_and_closes_again_on_the_same_key() {
        let (mut live, _desk) = a_window("expand");
        live.tab = Tab::Tools;
        live.tool_rows = vec![proxtrace_screen::ToolRow {
            name: "fs.write".to_string(),
            caps: "write".to_string(),
            note: "replace a file whole".to_string(),
            state: proxtrace_screen::ToolState::Builtin,
            detail: vec![
                ("Where".to_string(), "inside this program, not a file to approve".to_string()),
                ("What it may use".to_string(), "write (making and changing files in the folder)".to_string()),
            ],
        }];
        live.selected = 0;

        assert_eq!(live.expanded, None, "a row started open");
        live.key(Key::Enter);
        assert_eq!(live.expanded.as_deref(), Some("fs.write"), "enter did not open the row");
        // What it says it did, and what the view carries to the screen: the detail rows are on the view or they are
        // not drawn at all.
        assert!(live.hint.text().contains("is open"), "{}", live.hint.text());
        let view = live.view();
        assert_eq!(view.expanded.as_deref(), Some("fs.write"));
        assert_eq!(view.tool_rows[0].detail.len(), 2);

        // The same key closes it, so there is no second key to remember.
        live.key(Key::Enter);
        assert_eq!(live.expanded, None, "enter did not close the row again");
        assert!(live.hint.text().contains("closed"), "{}", live.hint.text());
    }

    #[test]
    fn the_sections_of_a_tab_are_one_key_apart_and_the_arrows_cross_them() {
        let (mut live, _desk) = a_window("sections");
        live.tab = Tab::Policy;
        live.selected = 0;
        assert_eq!(live.view().active_section(), Some(0), "the cursor did not start in the first section");

        // `]` puts the cursor at the top of the next section that has rows in it, without walking a path or a pattern.
        // In this window there are no paths and nothing kept out, so the first `]` lands on the tools: the two empty
        // sections are stepped over rather than landed on, and the rail says they are empty.
        for _ in 0..8 {
            if live.view().active_section() == Some(3) {
                break;
            }
            live.key(Key::Character(']'));
        }
        let sections = live.view().sections();
        assert_eq!(live.view().active_section(), Some(3));
        assert_eq!(live.selected, sections[3].first);
        assert!(live.hint.text().contains("unasked"), "{}", live.hint.text());
        // And at the last section, the same key says so rather than doing nothing.
        live.key(Key::Character(']'));
        assert!(live.hint.text().contains("no section that way"), "{}", live.hint.text());

        // `[` comes back, and stops at the first section rather than wrapping to the last.
        for _ in 0..3 {
            live.key(Key::Character('['));
        }
        assert_eq!(live.view().active_section(), Some(0));
        assert_eq!(live.selected, 0);

        // The arrows are still one list, so the cursor leaves the first section on its own and the body switches to
        // whichever section it lands in — which is the next one that has rows in it.
        let first_rows = live.view().sections()[0].count;
        for _ in 0..first_rows {
            live.key(Key::Down);
        }
        assert_eq!(live.selected, first_rows);
        assert_ne!(live.view().active_section(), Some(0), "the arrows did not cross out of the first section");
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


    fn a_release(tag: &str) -> crate::release::Latest {
        crate::release::Latest {
            tag: tag.to_string(),
            exe_url: None,
            hash_url: None,
            page: format!("https://github.com/goldggs/Proxtrace/releases/tag/{}", tag),
        }
    }

    /// Until 1.8.5 only `read` and `write` had keys on the Policy tab, so `delete`, `lend` and `env` were drawn and
    /// could not be changed without dropping to a terminal. The row under the cursor is the thing Enter acts on, which
    /// is what the cursor is for.
    #[test]
    fn enter_flips_the_capability_row_the_cursor_is_on_and_says_what_the_others_need() {
        let (mut live, _desk) = a_window("flip");
        live.tab = Tab::Policy;
        // The rows are read, write, delete, lend, env in that order, and delete is the third.
        let delete = live.view().policy.iter().position(|row| row.cap.eq_ignore_ascii_case("delete")).unwrap();
        live.selected = delete;
        let before = live.policy.allows("delete");
        live.key(Key::Enter);
        assert_eq!(live.policy.allows("delete"), !before, "Enter did not flip the delete row");
        assert!(live.hint.text().contains("delete"), "{}", live.hint.text());
        // And back again, so the test leaves nothing behind in the policy it just wrote.
        live.key(Key::Enter);
        assert_eq!(live.policy.allows("delete"), before);

        // On a tool row, Enter says which keys do work rather than pretending to be one of them.
        live.selected = live.view().row_count() - 1;
        live.key(Key::Enter);
        assert!(live.hint.text().contains("A, S and D"), "{}", live.hint.text());
    }

    #[test]
    fn a_newer_release_is_one_line_and_a_key_and_never_a_download() {
        let (mut live, _desk) = a_window("news");
        live.took_news(Ok(a_release("v99.0.0")));
        assert_eq!(live.update_available.as_ref().map(|latest| latest.version().to_string()), Some("99.0.0".to_string()));
        // Said once, in two places a person might be looking, and nowhere else: no download happens on the news.
        assert!(live.hint.text().contains("press u in Settings"), "{}", live.hint.text());
        assert!(live.output.iter().any(|line| line.contains("nothing has been downloaded")), "{:?}", live.output);

        // The row on the Settings tab is the standing answer, for somebody who missed the moment.
        let row = live.view().settings.iter().find(|row| row.name == "Update").cloned().expect("no update row");
        assert_eq!(row.value, "99.0.0 is out");
        assert!(row.note.contains("u installs it"), "{}", row.note);
    }

    #[test]
    fn being_up_to_date_or_offline_is_a_line_on_one_tab_and_not_a_nag() {
        let (mut live, _desk) = a_window("news_flat");
        live.took_news(Ok(a_release(&format!("v{}", crate::VERSION))));
        assert!(live.update_available.is_none());
        assert!(!live.hint.text().contains("is out"), "{}", live.hint.text());
        let row = live.view().settings.iter().find(|row| row.name == "Update").cloned().unwrap();
        assert!(row.value.contains("newest release"), "{}", row.value);

        let (mut live, _desk) = a_window("news_offline");
        live.took_news(Err("the machine is offline".to_string()));
        assert!(live.update_available.is_none());
        assert!(!live.hint.text().contains("offline"), "an offline machine was made to look like an event: {}", live.hint.text());
        let row = live.view().settings.iter().find(|row| row.name == "Update").cloned().unwrap();
        assert!(row.value.contains("offline"), "{}", row.value);
    }

    #[test]
    fn the_key_that_installs_asks_first_and_a_different_key_leaves_it_alone() {
        let (mut live, _desk) = a_window("news_ask");
        live.took_news(Ok(a_release("v99.0.0")));
        live.tab = Tab::Settings;
        live.key(Key::Character('u'));
        assert!(live.update_asking.is_some(), "u did not ask");
        assert!(live.hint.text().contains("y replaces this program"), "{}", live.hint.text());
        // Anything but y leaves it: nothing was fetched, nothing was replaced, and the offer is still there.
        live.key(Key::Character('n'));
        assert!(live.update_available.is_some());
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
}
