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
pub const BUILTINS: [Builtin; 12] = [
    Builtin { name: "fs.read", what: "read a file", default: Mode::Auto },
    Builtin { name: "fs.list", what: "list a folder", default: Mode::Auto },
    Builtin { name: "fs.stat", what: "size and times of a file", default: Mode::Auto },
    Builtin { name: "fs.search", what: "search inside files", default: Mode::Auto },
    Builtin { name: "fs.write", what: "write a file", default: Mode::Ask },
    Builtin { name: "fs.edit", what: "replace a piece of a file", default: Mode::Ask },
    Builtin { name: "fs.mkdir", what: "make a folder", default: Mode::Ask },
    Builtin { name: "fs.move", what: "move or rename a file", default: Mode::Ask },
    Builtin { name: "fs.delete", what: "delete a file", default: Mode::Ask },
    // O-8. Two rows rather than one, because an empty folder and a folder with things in it are different risks: the
    // first cannot take anything with it, and the second is the largest irreversible act in the program.
    Builtin { name: "fs.rmdir", what: "delete an empty folder", default: Mode::Ask },
    Builtin { name: "fs.delete_tree", what: "delete a folder and everything in it", default: Mode::Ask },
    Builtin { name: "tools.call", what: "run one of the approved programs", default: Mode::Ask },
];

/// What the permission list says, and where a person changed their mind.
///
/// Rows only exist for tools somebody has an opinion about: an empty map is the defaults, so a folder that has never
/// been edited does not carry eleven lines of agreement with the app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolPerms {
    changed: BTreeMap<String, Mode>,
}

impl ToolPerms {
    pub fn new() -> ToolPerms {
        ToolPerms { changed: BTreeMap::new() }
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
    pub fn mode(&self, tool: &str) -> Mode {
        match self.changed.get(tool) {
            Some(mode) => *mode,
            None => ToolPerms::default_for(tool),
        }
    }

    /// Change one tool. Setting it back to the default forgets the row rather than storing an agreement, so an edited
    /// folder that was edited back to sensible looks exactly like one nobody touched.
    pub fn set(&mut self, tool: &str, mode: Mode) {
        if mode == ToolPerms::default_for(tool) {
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
        for (name, mode) in &self.changed {
            if BUILTINS.iter().any(|builtin| builtin.name == name) {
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
