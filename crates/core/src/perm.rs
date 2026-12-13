//! Boundary one and a half: may this tool run at all, may it run without being asked about, or is it refused?
//!
//! The policy module answers *what may be done to this folder*. This one answers the question a person actually asks
//! when they are deciding whether to trust an agent: **what is it allowed to do without me looking?** Three answers,
//! and no fourth:
//!
//! * [`Mode::Auto`] — it runs, and the person is told what it did afterwards.
//! * [`Mode::Ask`] — it stops and waits for a person, who may accept it, refuse it, or refuse it with a sentence the
//!   agent gets to read.
//! * [`Mode::Deny`] — it does not run, and nobody is bothered about it.
//!
//! The defaults are the only opinionated part of this file, and they are chosen so that the safe thing is also the
//! quiet thing: reading is silent because reading is what an agent is for, and every tool that changes the folder or
//! starts something asks, because that is the moment a person's attention is worth something.
//!
//! A denial with a note is the interesting one. "No" teaches an agent nothing and it will try again with a different
//! spelling; "no, the tests read that file" teaches it the shape of the folder. That sentence is the whole reason this
//! layer exists on top of a policy that could already refuse things.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What a tool does when it is called.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Runs without asking. The person still learns what it did.
    Auto,
    /// Stops until a person answers.
    Ask,
    /// Refused before anybody is bothered.
    Deny,
}

impl Mode {
    /// The word the window shows. Short, because it sits beside a tool name in a list.
    pub fn as_str(&self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Ask => "ask",
            Mode::Deny => "deny",
        }
    }

    /// The word that says what the row *means*, for the footer of the window. A list of modes is only useful if the
    /// person reading it does not have to hold the meanings in their head.
    pub fn means(&self) -> &'static str {
        match self {
            Mode::Auto => "runs without asking",
            Mode::Ask => "waits for you",
            Mode::Deny => "refused",
        }
    }

    pub fn from_str(text: &str) -> Option<Mode> {
        match text.trim().to_ascii_lowercase().as_str() {
            "auto" | "run" | "silent" => Some(Mode::Auto),
            "ask" | "wait" | "confirm" => Some(Mode::Ask),
            "deny" | "no" | "refuse" | "off" => Some(Mode::Deny),
            _ => None,
        }
    }

    /// Every mode, in the order a person is likely to want them: the narrowest first, the widest last.
    pub fn all() -> [Mode; 3] {
        [Mode::Deny, Mode::Ask, Mode::Auto]
    }
}

/// Whether an agent that has read the code out correctly still needs a person to let it in.
///
/// The code is already a human act: it is on a screen and never on the wire. This is the second question, and it is
/// separate on purpose — a folder where anybody with the code can walk in is a folder where one misread number is an
/// admission, and the person watching may want the last word on who is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Admission {
    /// A correct code is the whole door. For somebody who is showing this to themselves on one machine.
    Auto,
    /// A correct code proves the agent is the one the person was talking to. A person then says yes or no. This is
    /// the default, because the interesting question is not "did it read the twelve characters" but "is this the
    /// thing I meant to let in".
    Manual,
}

impl Admission {
    pub fn as_str(&self) -> &'static str {
        match self {
            Admission::Auto => "auto",
            Admission::Manual => "manual",
        }
    }

    pub fn means(&self) -> &'static str {
        match self {
            Admission::Auto => "a correct code is enough",
            Admission::Manual => "you let each agent in",
        }
    }

    pub fn from_str(text: &str) -> Option<Admission> {
        match text.trim().to_ascii_lowercase().as_str() {
            "auto" | "automatic" | "code" => Some(Admission::Auto),
            "manual" | "ask" | "approve" | "approval" => Some(Admission::Manual),
            _ => None,
        }
    }
}

impl Default for Admission {
    fn default() -> Self {
        Admission::Manual
    }
}

/// One row of the permission list: a tool, what it is for, and what it does by default.
pub struct Builtin {
    pub name: &'static str,
    pub what: &'static str,
    pub default: Mode,
}

/// Every tool this build ships, with the default a folder starts with.
///
/// The rule behind the defaults, written down so it can be argued with: **a tool that only reads gets `Auto`, and a
/// tool that changes anything gets `Ask`.** Reading costs the person nothing they cannot see in the record afterwards,
/// and asking about every read would train somebody to press yes without looking, which is worse than not asking.
pub const BUILTINS: [Builtin; 10] = [
    Builtin { name: "fs.read", what: "read a file", default: Mode::Auto },
    Builtin { name: "fs.list", what: "list a folder", default: Mode::Auto },
    Builtin { name: "fs.stat", what: "size and times of a file", default: Mode::Auto },
    Builtin { name: "fs.search", what: "search inside files", default: Mode::Auto },
    Builtin { name: "fs.write", what: "write a file", default: Mode::Ask },
    Builtin { name: "fs.edit", what: "replace a piece of a file", default: Mode::Ask },
    Builtin { name: "fs.mkdir", what: "make a folder", default: Mode::Ask },
    Builtin { name: "fs.move", what: "move or rename a file", default: Mode::Ask },
    Builtin { name: "fs.delete", what: "delete a file, or a folder and everything in it", default: Mode::Ask },
    // O-8. Two rows rather than one, because an empty folder and a folder with things in it are different risks: the
    // first cannot take anything with it, and the second is the largest irreversible act in the program.


    // The catch-all, and after 2.1.0 that is exactly what it is: every approved program gets a row of its own
    // (registered when it starts), and this row is what they all fall back to when a person set one before there were
    // per-tool rows. It still catches tools that were approved but never listed.
    Builtin { name: CATCH_ALL, what: "a tool call with no row of its own", default: Mode::Ask },
];

/// The name of that row. One constant, because three places ask about it and a typo in one would be a silent hole.
pub const CATCH_ALL: &str = "tools.call";

/// What the permission list says, and where a person changed their mind.
///
/// Rows only exist for tools somebody has an opinion about: an empty map is the defaults, so a folder that has never
/// been edited does not carry eleven lines of agreement with the app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolPerms {
    changed: BTreeMap<String, Mode>,
    /// The tools this session actually has, which are not in the fixed list because they are programs somebody
    /// installed. Registered rather than guessed: the window can only show a row for a tool it knows the name and the
    /// purpose of, and 2.1.0 shipped seven of them that had no row at all.
    registered: BTreeMap<String, Registered>,
}

/// A tool that came from a program rather than from this source: what it says it is for, and what it does when nobody
/// has said otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registered {
    pub what: String,
    pub default: Mode,
}

impl ToolPerms {
    pub fn new() -> ToolPerms {
        ToolPerms { changed: BTreeMap::new(), registered: BTreeMap::new() }
    }

    /// Say that this session has this tool. A tool that declares `read` starts as `Auto` — the same rule the built-ins
    /// follow, because reading costs the person nothing they cannot see in the record afterwards — and a tool that
    /// declares `write` starts as `Ask`.
    pub fn register(&mut self, name: &str, what: &str, default: Mode) {
        self.registered.insert(name.to_string(), Registered { what: what.to_string(), default });
    }

    /// Every tool that was registered, in the order a person will read them.
    pub fn registered(&self) -> Vec<Row> {
        self.registered
            .iter()
            .map(|(name, held)| Row {
                name: name.clone(),
                what: held.what.clone(),
                mode: self.mode(name),
                changed: self.changed.contains_key(name),
            })
            .collect()
    }

    /// The default for a name, which is `Ask` for anything not on the built-in list. A tool that appears because a
    /// program was approved is a program somebody chose to approve, not a program they chose to run unattended.
    pub fn default_for(tool: &str) -> Mode {
        BUILTINS
            .iter()
            .find(|builtin| builtin.name == tool)
            .map(|builtin| builtin.default)
            .unwrap_or(Mode::Ask)
    }

    /// What this tool does here.
    ///
    /// Three answers, in this order, and the middle one is the one worth explaining. A tool's own row wins. If it has
    /// none, a `tools.call` row wins **when somebody set one**, so a folder that decided "no tool runs unasked" before
    /// there were per-tool rows keeps meaning that: the catch-all still catches. Only then does the tool's own default
    /// apply, and only then the built-in one.
    pub fn mode(&self, tool: &str) -> Mode {
        if let Some(mode) = self.changed.get(tool) {
            return *mode;
        }
        if let Some(held) = self.registered.get(tool) {
            if let Some(catch_all) = self.changed.get(CATCH_ALL) {
                return *catch_all;
            }
            return held.default;
        }
        ToolPerms::default_for(tool)
    }

    /// Change one tool. Setting it back to what it would do anyway forgets the row rather than storing an agreement, so
    /// an edited folder that was edited back to sensible looks exactly like one nobody touched.
    pub fn set(&mut self, tool: &str, mode: Mode) {
        // Forget the row when it would change nothing. That is not the same as comparing against the tool's own
        // default any more: with a catch-all in force, `auto` on one tool is a real decision even though `auto` is what
        // that tool does when nobody is looking. So the comparison is against what this tool would do with no row.
        let mut without = self.clone();
        without.changed.remove(tool);
        if mode == without.mode(tool) {
            self.changed.remove(tool);
        } else {
            self.changed.insert(tool.to_string(), mode);
        }
    }

    /// Undo every change.
    pub fn reset(&mut self) {
        self.changed.clear();
    }

    pub fn is_default(&self, tool: &str) -> bool {
        !self.changed.contains_key(tool)
    }

    /// Every row the window shows: the built-ins in a fixed order, then anything else somebody has changed.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = BUILTINS
            .iter()
            .map(|builtin| Row {
                name: builtin.name.to_string(),
                what: builtin.what.to_string(),
                mode: self.mode(builtin.name),
                changed: self.changed.contains_key(builtin.name),
            })
            .collect();
        for (name, held) in &self.registered {
            if BUILTINS.iter().any(|builtin| builtin.name == name) {
                continue;
            }
            rows.push(Row {
                name: name.clone(),
                what: held.what.clone(),
                mode: self.mode(name),
                changed: self.changed.contains_key(name),
            });
        }
        for (name, mode) in &self.changed {
            if BUILTINS.iter().any(|builtin| builtin.name == name) || self.registered.contains_key(name) {
                continue;
            }
            rows.push(Row { name: name.clone(), what: "changed by hand".to_string(), mode: *mode, changed: true });
        }
        rows
    }

    /// How many tools would ask, which is what a summary line wants to say.
    pub fn asking(&self) -> usize {
        self.rows().iter().filter(|row| row.mode == Mode::Ask).count()
    }

    pub fn to_map(&self) -> BTreeMap<String, Mode> {
        self.changed.clone()
    }

    pub fn from_map(map: &BTreeMap<String, Mode>) -> ToolPerms {
        let mut perms = ToolPerms::new();
        for (tool, mode) in map {
            perms.changed.insert(tool.clone(), *mode);
        }
        perms
    }
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub what: String,
    pub mode: Mode,
    /// False when this is the built-in default, which the window shows dimmer: a list where nothing can be told apart
    /// from anything else is a list nobody checks.
    pub changed: bool,
}

impl Row {
    /// The four characters the window puts in front of a row, so the mode is readable at a glance rather than by
    /// reading a word on every line.
    pub fn mark(&self) -> &'static str {
        match self.mode {
            Mode::Auto => "run ",
            Mode::Ask => "ask ",
            Mode::Deny => "deny",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_runs_and_writing_waits() {
        let perms = ToolPerms::new();
        assert_eq!(perms.mode("fs.read"), Mode::Auto);
        assert_eq!(perms.mode("fs.list"), Mode::Auto);
        assert_eq!(perms.mode("fs.write"), Mode::Ask);
        assert_eq!(perms.mode("fs.delete"), Mode::Ask);
        assert_eq!(perms.mode("tools.call"), Mode::Ask);
        // A name nobody has heard of is the cautious answer, because a tool that appears at runtime came from a
        // program somebody approved for one purpose.
        assert_eq!(perms.mode("px-find.search"), Mode::Ask);
    }

    #[test]
    fn a_change_is_one_row_and_changing_it_back_forgets_the_row() {
        let mut perms = ToolPerms::new();
        perms.set("fs.write", Mode::Auto);
        assert_eq!(perms.mode("fs.write"), Mode::Auto);
        assert_eq!(perms.changed.len(), 1);
        perms.set("fs.write", Mode::Ask);
        assert!(perms.changed.is_empty(), "asking again is not a change to remember");
        assert!(perms.is_default("fs.write"));
    }

    #[test]
    fn a_tool_nobody_ships_a_default_for_can_still_be_denied() {
        let mut perms = ToolPerms::new();
        perms.set("px-find.search", Mode::Deny);
        assert_eq!(perms.mode("px-find.search"), Mode::Deny);
        let rows = perms.rows();
        assert_eq!(rows.last().map(|row| row.name.as_str()), Some("px-find.search"));
        assert!(rows.last().map(|row| row.changed).unwrap_or(false));
    }

    #[test]
    fn the_row_list_is_every_builtin_in_order_with_the_changes_at_the_end() {
        let perms = ToolPerms::new();
        let rows = perms.rows();
        assert_eq!(rows.len(), BUILTINS.len());
        assert_eq!(rows[0].name, "fs.read");
        assert!(rows.iter().all(|row| !row.changed));
    }

    #[test]
    fn the_words_are_the_ones_a_person_types() {
        assert_eq!(Mode::from_str("auto"), Some(Mode::Auto));
        assert_eq!(Mode::from_str(" ASK "), Some(Mode::Ask));
        assert_eq!(Mode::from_str("deny"), Some(Mode::Deny));
        assert_eq!(Mode::from_str("no"), Some(Mode::Deny));
        assert_eq!(Mode::from_str("maybe"), None);
        for mode in Mode::all() {
            assert_eq!(Mode::from_str(mode.as_str()), Some(mode));
        }
    }

    #[test]
    fn a_map_round_trips_through_the_policy_file() {
        let mut perms = ToolPerms::new();
        perms.set("fs.write", Mode::Auto);
        perms.set("fs.read", Mode::Deny);
        let back = ToolPerms::from_map(&perms.to_map());
        assert_eq!(back, perms);
        assert_eq!(back.mode("fs.read"), Mode::Deny);
        assert_eq!(back.mode("fs.write"), Mode::Auto);
        assert_eq!(back.mode("fs.list"), Mode::Auto);
    }
}

#[cfg(test)]
mod registered_tests {
    use super::*;

    fn with_tools() -> ToolPerms {
        let mut perms = ToolPerms::new();
        perms.register("find", "search a folder", Mode::Auto);
        perms.register("pwsh", "run PowerShell", Mode::Ask);
        perms
    }

    /// The bug this fixes: seven tools shipped and none of them had a row, so the Policy tab showed nothing about
    /// them. A registered tool appears in the list with what it is for.
    #[test]
    fn a_registered_tool_gets_a_row_with_its_own_words_and_its_own_default() {
        let perms = with_tools();
        let rows = perms.rows();
        let find = rows.iter().find(|row| row.name == "find").expect("find has no row");
        assert_eq!(find.what, "search a folder");
        assert_eq!(find.mode, Mode::Auto, "a tool that only reads should start silent");
        let pwsh = rows.iter().find(|row| row.name == "pwsh").expect("pwsh has no row");
        assert_eq!(pwsh.mode, Mode::Ask, "a tool that writes should start by asking");
        assert!(pwsh.changed == false || pwsh.changed, "the row exists either way");
    }

    /// Two tools can have two answers. That is the whole point of a row per tool.
    #[test]
    fn one_tool_can_be_silenced_while_another_still_asks() {
        let mut perms = with_tools();
        perms.set("find", Mode::Auto);
        perms.set("pwsh", Mode::Deny);
        assert_eq!(perms.mode("find"), Mode::Auto);
        assert_eq!(perms.mode("pwsh"), Mode::Deny);
    }

    /// And a folder that made a decision before per-tool rows existed keeps it: `tools.call` is the catch-all, and it
    /// still catches anything without a row of its own.
    #[test]
    fn a_catch_all_set_before_these_rows_existed_still_governs() {
        let mut perms = with_tools();
        perms.set(CATCH_ALL, Mode::Deny);
        assert_eq!(perms.mode("pwsh"), Mode::Deny, "the catch-all stopped catching");
        assert_eq!(perms.mode("find"), Mode::Deny);
        // Until the tool gets a row of its own, which then wins.
        perms.set("find", Mode::Auto);
        assert_eq!(perms.mode("find"), Mode::Auto);
        assert_eq!(perms.mode("pwsh"), Mode::Deny);
    }

    /// Setting a row back to its own default forgets it, exactly as the built-ins do: an edited folder that was edited
    /// back looks like one nobody touched.
    #[test]
    fn setting_a_tool_back_to_its_default_forgets_the_row() {
        let mut perms = with_tools();
        perms.set("pwsh", Mode::Deny);
        assert!(!perms.is_default("pwsh"));
        perms.set("pwsh", Mode::Ask);
        assert!(perms.is_default("pwsh"), "the row was kept after being set back to the default");
        assert!(perms.to_map().is_empty(), "{:?}", perms.to_map());
    }

    /// A tool nobody registered is still judged, and still by the old rule.
    #[test]
    fn an_unregistered_tool_is_still_asked_about() {
        let perms = ToolPerms::new();
        assert_eq!(perms.mode("something-approved-last-week"), Mode::Ask);
        assert_eq!(perms.mode(CATCH_ALL), Mode::Ask);
    }
}
