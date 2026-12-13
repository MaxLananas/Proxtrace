//! What the screen is looking at, and nothing about how it is drawn.
//!
//! Everything here is already formatted by the app: times as text, sizes as text, states as the words the rest of
//! the product uses. The reason is that a screen that formats is a screen that has opinions, and this one is
//! supposed to have none: it arranges. It also means every rendering test can be written with literal data and no
//! clock, which is the difference between a layout test and a flaky one.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Session,
    Policy,
    Tools,
    Settings,
}

impl Tab {
    pub fn all() -> [Tab; 4] {
        [Tab::Session, Tab::Policy, Tab::Tools, Tab::Settings]
    }

    pub fn title(&self) -> &'static str {
        match self {
            Tab::Session => "Session",
            Tab::Policy => "Policy",
            Tab::Tools => "Tools",
            Tab::Settings => "Settings",
        }
    }

    pub fn next(&self) -> Tab {
        match self {
            Tab::Session => Tab::Policy,
            Tab::Policy => Tab::Tools,
            Tab::Tools => Tab::Settings,
            Tab::Settings => Tab::Session,
        }
    }

    pub fn previous(&self) -> Tab {
        match self {
            Tab::Session => Tab::Settings,
            Tab::Policy => Tab::Session,
            Tab::Tools => Tab::Policy,
            Tab::Settings => Tab::Tools,
        }
    }

    pub fn index(&self) -> usize {
        match self {
            Tab::Session => 0,
            Tab::Policy => 1,
            Tab::Tools => 2,
            Tab::Settings => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedLine {
    pub at: String,
    pub kind: String,
    pub detail: String,
    /// What the act behind this line was, in label and value pairs, when the window still remembers it.
    ///
    /// Empty is the normal case and not an error: the record keeps a summary, the parameters are held only while the
    /// window is alive, and an act from an hour ago — or from before this window opened — has none. The pane that
    /// draws these says which of the two it is looking at.
    pub facts: Vec<(String, String)>,
}

/// One path in the policy, as the Policy tab draws it: the path, and what may be done inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantRow {
    pub path: String,
    pub read: bool,
    pub write: bool,
    /// Where the grant came from, in one word, for the row's right hand side: a path typed here, or one from a file.
    pub note: String,
}

impl GrantRow {
    /// `R W` with the ones that are on, and `-` for the ones that are not, so a column reads at a glance.
    pub fn flags(&self) -> String {
        format!("{} {}", if self.read { "R" } else { "-" }, if self.write { "W" } else { "-" })
    }
}

/// One tool and what it does unasked, as the Policy tab draws it: the name, the mode in one word, and what that word
/// means in plain English so the list can be read without a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModeRow {
    pub name: String,
    pub mode: String,
    pub what: String,
    /// False when this is the built-in default, so the window can draw somebody's decision differently from the
    /// starting point nobody chose.
    pub changed: bool,
}

impl ModeRow {
    pub fn from_row(row: &proxtrace_core::perm::Row) -> ModeRow {
        ModeRow {
            name: row.name.clone(),
            mode: row.mark().trim().to_string(),
            what: row.what.clone(),
            changed: row.changed,
        }
    }
}

/// A request that is waiting for a person. Drawn on every tab, because an agent that is stopped is stopped whatever
/// the person happens to be looking at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskRow {
    pub tool: String,
    pub summary: String,
    /// What the agent says the command does. `None` for tools that do not require an explanation, which is every tool
    /// but `pwsh`: a sentence about a file write is the path repeated in worse words.
    pub detail: Option<String>,
}

impl AskRow {
    pub fn line(&self) -> String {
        format!("{} wants to {}", self.tool, self.summary)
    }

    /// The agent's own sentence, marked as the agent's, so nobody reads it as the app's opinion of the command.
    pub fn detail_line(&self) -> Option<String> {
        self.detail.as_ref().map(|detail| format!("it says: {}", detail))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyRow {
    pub cap: String,
    pub decision: String,
    /// Whether this decision is the restrictive one, so the screen can say which way it leans without a second
    /// column of words.
    pub restrictive: bool,
}

/// One row of the tools tab: a built-in tool, or a program in the tools folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolRow {
    pub name: String,
    /// The capabilities it needs, as words.
    pub caps: String,
    /// What it does, or what is wrong with it.
    pub note: String,
    pub state: ToolState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolState {
    /// Compiled in, always available.
    Builtin,
    /// A program in the folder, approved at its current hash.
    Ready,
    /// A program in the folder that nobody has approved.
    NeedsApproval,
    /// Approved once; the bytes have changed since.
    Changed,
    /// The program is not there any more.
    Missing,
    /// The file is there and is not a tool.
    NotATool,
}

impl ToolState {
    pub fn as_str(&self) -> &'static str {
        match self {
            ToolState::Builtin => "built in",
            ToolState::Ready => "ready",
            ToolState::NeedsApproval => "needs approval",
            ToolState::Changed => "changed since approval",
            ToolState::Missing => "gone from the folder",
            ToolState::NotATool => "not a tool",
        }
    }

    /// Whether this row is a program a person has to decide about, which is what the cursor may land on.
    pub fn is_custom(&self) -> bool {
        !matches!(self, ToolState::Builtin)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingRow {
    pub name: String,
    pub value: String,
    pub note: String,
    /// Which vertical section this row belongs to. Settings that have nothing to do with each other sat in one list of
    /// twelve, which is why nobody could find the one they wanted.
    pub group: usize,
}

/// The names of the settings groups, in the order the rail draws them, each with one line saying what it is about.
pub const SETTING_GROUPS: &[(&str, &str)] = &[
    ("The window", "what this screen keeps, and whether it moves"),
    ("Who gets in", "admission, the session, and where the session is reachable"),
    ("This machine", "the folder, the helper, and a report"),
    ("Trust and tools", "the release key, the key an agent holds, and what runs"),
];

/// One vertical section: the name down the left, and the rows that belong to it.
///
/// Sections are contiguous, so a section is a name and the index of its first row; where it ends is wherever the next
/// one starts. That is one number to keep true instead of two.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    /// The line under the name that says what the section is about, shown at the top of the body.
    pub hint: String,
    pub first: usize,
    /// How many rows belong to it: up to where the next section starts.
    pub count: usize,
    /// Which group of settings this is, for the tab that groups its rows rather than counting them.
    pub group: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub workspace: String,
    /// The session id, which every request after pairing is signed with. A person has to be able to read it out,
    /// because an agent cannot work without it and cannot work out what it is.
    pub session: String,
    pub state: String,
    pub agent: Option<String>,
    pub address: Option<String>,
    pub tunnel: String,
    pub code: Option<String>,
    pub ops: String,
    pub budget: String,
    pub feed: Vec<FeedLine>,
    pub policy: Vec<PolicyRow>,
    /// Paths inside the folder with their own read and write. Drawn under the capability rows, and editable there.
    pub grants: Vec<GrantRow>,
    pub ignores: Vec<String>,
    /// Every tool and what it does unasked, drawn under the patterns kept out and edited from the same cursor.
    pub modes: Vec<ModeRow>,
    /// The request waiting for this person, if there is one.
    pub ask: Option<AskRow>,
    /// The note a refusal is being typed into, shown while it is being typed.
    pub ask_typing: bool,
    /// One line the policy file asked to have said when it was loaded — a migration, in practice, so the change to
    /// the file is not made in silence.
    pub notice: String,
    pub settings: Vec<SettingRow>,
    pub tool_rows: Vec<ToolRow>,
    pub tools: Vec<(String, String)>,
    /// What one tool may use on this machine, in one line, because a ceiling nobody can see is a ceiling nobody can
    /// argue with.
    pub limits: String,
    pub tab: Tab,
    pub selected: usize,
    /// Which group of a sectioned tab the cursor is standing on when that group has no rows of its own, if any.
    ///
    /// A section with nothing in it has no row to put a cursor on, and 1.8.5's answer was to have `[` and `]` step over
    /// it, so `Paths` and `Kept out` could not be reached with the keys that exist to reach them. The cursor now parks
    /// on the section's own empty line instead, and `None` means it is on an ordinary row as usual.
    pub section_cursor: Option<usize>,

    /// Something with a length to it that is happening right now: a download, in practice. Drawn on the line above
    /// the keys, where a held request is drawn, because both mean "this is not finished and the keys are not the
    /// point until it is". `None` is the ordinary case.
    pub busy: Option<String>,
    /// One line of last word: what just happened, or what a key would do here.
    pub hint: String,
    /// False when motion is turned off, which stops the marquee dead.
    pub motion: bool,
    /// Whether the Session tab is showing one line in full underneath the list.
    pub session_open: bool,
    /// How many of the lines in the feed happened before this window was opened. The record is per folder, so a window
    /// shows what previous sessions did as well; a dash in the time column says which, and this says why.
    pub session_note: String,
}

impl Default for View {
    fn default() -> Self {
        View {
            workspace: String::new(),
            session: String::new(),
            state: "unpaired".to_string(),
            agent: None,
            address: None,
            tunnel: "none".to_string(),
            code: None,
            ops: "0".to_string(),
            budget: String::new(),
            feed: Vec::new(),
            policy: Vec::new(),
            grants: Vec::new(),
            ignores: Vec::new(),
            modes: Vec::new(),
            ask: None,
            ask_typing: false,
            notice: String::new(),
            settings: Vec::new(),
            tool_rows: Vec::new(),
            tools: Vec::new(),
            limits: String::new(),
            tab: Tab::Session,
            selected: 0,
            section_cursor: None,
            busy: None,
            hint: String::new(),
            motion: true,
            session_open: false,
            session_note: String::new(),
        }
    }
}

impl View {
    /// How many rows the current tab has, so a caller can keep the selection inside it.
    pub fn row_count(&self) -> usize {
        match self.tab {
            Tab::Session => self.feed.len(),
            // The cursor walks the capability rows, then the path grants, then the patterns kept out, because all
            // three are edited from the same list with the same keys.
            Tab::Policy => self.policy.len() + self.grants.len() + self.ignores.len() + self.modes.len(),
            Tab::Tools => self.tool_rows.len(),
            Tab::Settings => self.settings.len(),
        }
    }

    /// The vertical sections of the tab being drawn, in the order the rail draws them.
    ///
    /// Empty for the tabs that are one list and should be: a session is a session, and chopping it up would hide the
    /// thing a person opened the tab to read. The two tabs that are chopped up are the
    /// two that are collections of unrelated switches — policy is capabilities, then paths, then patterns, then tools,
    /// and settings is the window, then admission, then the machine, then trust — and in both the flat list grew until
    /// nobody could find the row they wanted.
    pub fn sections(&self) -> Vec<Section> {
        match self.tab {
            Tab::Policy => [
                ("What may be done", "what an agent may do at all, whatever it goes on to ask"),
                ("Paths", "one path in the folder, with its own read and write"),
                ("Kept out", "patterns the agent is never shown"),
                ("Unasked", "what each tool does without asking"),
            ]
            .iter()
            .zip([self.policy.len(), self.grants.len(), self.ignores.len(), self.modes.len()])
            .enumerate()
            .scan(0usize, |first, (group, ((name, hint), count))| {
                let section = Section { name: name.to_string(), hint: hint.to_string(), first: *first, count, group };
                *first += count;
                Some(section)
            })
            .collect(),
            Tab::Settings => {
                let mut out: Vec<Section> = Vec::new();
                for (index, row) in self.settings.iter().enumerate() {
                    if out.last().map(|last: &Section| last.group) != Some(row.group) {
                        let (name, hint) = SETTING_GROUPS.get(row.group).copied().unwrap_or(("More", ""));
                        let first = index;
                        out.push(Section { name: name.to_string(), hint: hint.to_string(), first, count: 0, group: row.group });
                    }
                }
                // A section's count is where the next one starts, so nothing has to be counted twice.
                for at in 0..out.len() {
                    let next = out.get(at + 1).map(|section| section.first).unwrap_or(self.settings.len());
                    out[at].count = next.saturating_sub(out[at].first);
                }
                out
            }
            Tab::Session | Tab::Tools => Vec::new(),
        }
    }

    /// Which section the cursor is in. `None` when the tab is not chopped up, which is every tab but two.
    pub fn active_section(&self) -> Option<usize> {
        // A cursor parked on an empty section is in that section, whichever rows happen to sit next to it.
        if let Some(group) = self.section_cursor {
            return Some(group);
        }
        let sections = self.sections();
        if sections.is_empty() {
            return None;
        }
        let mut found = 0;
        for (index, section) in sections.iter().enumerate() {
            if self.selected >= section.first {
                found = index;
            }
        }
        Some(found)
    }

    /// Where the rows of one section start and how many there are, so a body can draw that section and nothing else.
    pub fn section_rows(&self, index: usize) -> (usize, usize) {
        match self.sections().get(index) {
            Some(section) => (section.first, section.count),
            None => (0, 0),
        }
    }
}
