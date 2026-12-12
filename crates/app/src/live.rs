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

pub struct Live {
    pub server: Arc<Mutex<Server>>,
    pub notices: Receiver<Notice>,
    pub supervisor: Option<Supervisor<ProcessLauncher>>,
    pub feed: Vec<FeedLine>,
    pub tail: Tail,
    pub app_dir: PathBuf,
    pub workspace: String,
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
        // A hint is a moment, not a mode: after a few seconds the keys come back to the line.
        self.hint.age();
        self.poll_helper();
        self.pump_notices();
        self.pump_tunnel();
        self.pump_record();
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
                    // A new address is a new address, so the note is printed again rather than edited. The session
                    // itself survives: the pairing is the agent's key, not the address.
                    self.handoff_printed = true;
                    self.output
                        .push("handoff: everything below is for the agent. paste it as it is.".to_string());
                    for line in handoff::text(&url, &self.tools, false).lines() {
                        self.output.push(line.to_string());
                    }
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
        if self.handoff_printed || self.supervisor.is_some() {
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
        match settings::save_policy(&self.app_dir, &self.workspace, &self.policy) {
            Ok(()) => self.hint.set(format!("{} is now {}", capability, if on { "allowed" } else { "not allowed" })),
            Err(reason) => {
                self.hint.set(format!("{} was not saved: {}", capability, reason));
                return;
            }
        }
        let kernel_policy = self.policy.to_kernel();
        self.refresh_ignores();
        let ignores = self.ignoring.clone();
        let server = self.lock();
        let mut kernel = server.kernel();
        kernel.set_policy(kernel_policy);
        kernel.set_ignores(ignores);
        kernel.set_lent(self.lent.lent.clone());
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
            ignores: self.ignoring.clone(),
            folder_ignore_note: self.folder_ignores.summary(),
            lent_note: self.lent_note.clone(),
            settings: settings_rows,
            tool_rows: self.tool_rows.clone(),
            tools: self.tools.clone(),
            limits: self.settings.limits.sentence(),
            tab: self.tab,
            selected: self.selected,
            hint: self.hint.text().to_string(),
            motion: self.settings.motion,
        }
    }

    fn key(&mut self, key: Key) {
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
            Key::Character('u') => self.undo(),
            Key::Character('w') if self.tab == Tab::Policy => {
                let on = !self.policy.allows("write");
                self.set_capability("write", on);
            }
            Key::Character('r') if self.tab == Tab::Policy => {
                let on = !self.policy.allows("read");
                self.set_capability("read", on);
            }
            Key::Character('f') => self.forget_agent(),
            Key::Character('m') if self.tab == Tab::Settings => self.toggle_setting("motion"),
            Key::Character('s') if self.tab == Tab::Settings => self.toggle_setting("sound"),
            Key::Character('p') if self.tab == Tab::Settings => self.toggle_setting("privacy"),
            Key::Character('e') if self.tab == Tab::Settings => self.write_report(),
            Key::Character('h') if self.tab == Tab::Settings => self.fetch_helper(),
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
