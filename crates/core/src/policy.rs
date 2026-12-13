//! Boundary three: one pure function, allow, deny or ask.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cap {
    Read,
    Write,
    Delete,
    Exec,
    Spawn,
    Kill,
    Net,
    Lend,
    /// Reading this machine's own environment, from a fixed list of harmless names. Its own row because it is machine
    /// state rather than the workspace, and because a person who wants an agent to have the workspace has not thereby
    /// said it may look at the machine.
    Env,
    /// Removing a whole folder and everything in it. Its own row rather than riding on `delete`, because a person who
    /// allowed deleting one file has not thereby agreed to lose a folder, and the tab exists to make that difference
    /// visible. It is denied unless it is said otherwise, like every other row.
    DeleteTree,
}

impl Cap {
    /// What the word means, for a person reading a row rather than a wire.
    pub fn means(&self) -> &'static str {
        match self {
            Cap::Read => "reading files in the folder",
            Cap::Write => "making and changing files in the folder",
            Cap::Delete => "removing files from the folder",
            Cap::Exec => "starting a program in the folder, and waiting for it",
            Cap::Spawn => "starting a program that keeps going after the call returns",
            Cap::Kill => "stopping what it started",
            Cap::Net => "reaching out to the network",
            Cap::Lend => "using a folder somebody lent to this session",
            Cap::Env => "reading a few harmless names out of this machine's environment",
            Cap::DeleteTree => "removing a whole folder and everything inside it, with no undo",
        }
    }

    /// Every capability this build knows about, in the order the window lists them. One function rather than a copy of
    /// the same eight names in every module that needs them.
    pub fn all() -> Vec<Cap> {
        vec![
            Cap::Read,
            Cap::Write,
            Cap::Delete,
            Cap::Exec,
            Cap::Spawn,
            Cap::Kill,
            Cap::Net,
            Cap::Lend,
            Cap::Env,
            Cap::DeleteTree,
        ]
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Cap::Read => "read",
            Cap::Write => "write",
            Cap::Delete => "delete",
            Cap::Exec => "exec",
            Cap::Spawn => "spawn",
            Cap::Kill => "kill",
            Cap::Net => "net",
            Cap::Lend => "lend",
            Cap::Env => "env",
            Cap::DeleteTree => "delete_tree",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Ask(&'static str),
    Deny(&'static str),
}

impl Decision {
    pub fn is_allow(&self) -> bool {
        matches!(self, Decision::Allow)
    }
}

/// One path, and what may be done inside it.
///
/// A grant naming a folder covers everything under it, which is the only shape that is any use: a person who says "the
/// agent may write in `src`" means `src/main.rs` too. `path` is relative to the workspace, with forward slashes, and
/// a grant with no path at all is the whole workspace — the same thing the capability rows say, spelled per path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub path: String,
    pub read: bool,
    pub write: bool,
}

impl Grant {
    /// Does this grant cover the path? A prefix match on whole segments, so a grant on `src` does not cover `src2`.
    pub fn covers(&self, relative: &str) -> bool {
        if self.path.is_empty() || self.path == "." {
            return true;
        }
        relative == self.path || relative.starts_with(&format!("{}/", self.path))
    }

    /// How many segments, which is what decides between two grants that both cover a path.
    fn depth(&self) -> usize {
        self.path.split('/').filter(|part| !part.is_empty() && *part != ".").count()
    }
}

/// A path as the jail will see it: forward slashes, no `.` segments, and no `..` that would climb out of the folder.
/// `None` means the path tried to leave, which matches no grant at all — the jail will refuse it a moment later, and
/// the two answers should not disagree about what the path was.
pub fn normalise(relative: &str) -> Option<String> {
    let cleaned = relative.replace('\\', "/");
    let mut out: Vec<&str> = Vec::new();
    for part in cleaned.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if out.pop().is_none() {
                    return None;
                }
            }
            other => out.push(other),
        }
    }
    Some(out.join("/"))
}

/// An immutable snapshot. The decision function takes it by value so a caller cannot mutate it mid request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub allow: BTreeSet<Cap>,
    pub ask: BTreeSet<Cap>,
    pub deny: BTreeSet<Cap>,
    /// Paths inside the workspace with their own read and write, which is how a folder is made read only without
    /// turning writing off everywhere.
    #[serde(default)]
    pub grants: Vec<Grant>,
}

impl Policy {
    /// Deny everything. The starting point that fails closed.
    pub fn deny_all() -> Self {
        Policy { allow: BTreeSet::new(), ask: BTreeSet::new(), deny: BTreeSet::new(), grants: Vec::new() }
    }

    /// The first session: read only, until a human says otherwise.
    pub fn first_session() -> Self {
        let mut allow = BTreeSet::new();
        allow.insert(Cap::Read);
        Policy { allow, ask: BTreeSet::new(), deny: BTreeSet::new(), grants: Vec::new() }
    }

    pub fn allowing(mut self, cap: Cap) -> Self {
        self.allow.insert(cap);
        self
    }

    pub fn asking(mut self, cap: Cap) -> Self {
        self.ask.insert(cap);
        self
    }

    pub fn denying(mut self, cap: Cap) -> Self {
        self.deny.insert(cap);
        self
    }

    /// Precedence is deny, then ask, then allow, then the default. A cap absent from all three is denied.
    pub fn decide(&self, cap: Cap) -> Decision {
        if self.deny.contains(&cap) {
            return Decision::Deny("policy denies this");
        }
        if self.ask.contains(&cap) {
            return Decision::Ask("this needs approval");
        }
        if self.allow.contains(&cap) {
            return Decision::Allow;
        }
        Decision::Deny("policy does not allow this")
    }

    /// The same decision, for one path.
    ///
    /// Read, write and delete are path shaped, so a grant may speak about them. The rule is **the most specific grant
    /// wins**, and where no grant covers the path the workspace-wide rows decide exactly as before. That single rule
    /// is what makes both directions work: a folder whose writing is off can have `src` allowed, and a folder whose
    /// writing is on can have `docs` made read only — which is the thing people actually ask for.
    ///
    /// Deleting follows write. A path somebody may not write in is not a path they may erase, and a second flag for it
    /// would be a second way to say the same thing and get it wrong.
    pub fn decide_path(&self, cap: Cap, relative: &str) -> Decision {
        let path_bound = matches!(cap, Cap::Read | Cap::Write | Cap::Delete);
        if !path_bound {
            return self.decide(cap);
        }
        // Deny still wins over everything, because a rule that can be talked around is not a rule.
        if self.deny.contains(&cap) {
            return Decision::Deny("policy denies this");
        }
        let normalised = normalise(relative);
        if let Some(path) = normalised {
            // The deepest grant that covers this path is the one that decides. Two grants at the same depth cannot
            // both cover one path, because they would have to be the same prefix.
            if let Some(grant) = self.grants.iter().filter(|g| g.covers(&path)).max_by_key(|g| g.depth()) {
                let allowed = match cap {
                    Cap::Read => grant.read,
                    _ => grant.write,
                };
                return if allowed {
                    Decision::Allow
                } else {
                    Decision::Deny("the policy turns this off for that path")
                };
            }
        }
        self.decide(cap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_caps() -> Vec<Cap> {
        Cap::all()
    }

    #[test]
    fn deny_always_wins() {
        let p = Policy::deny_all().allowing(Cap::Read).asking(Cap::Read).denying(Cap::Read);
        assert!(matches!(p.decide(Cap::Read), Decision::Deny(_)));
    }

    #[test]
    fn absent_means_denied() {
        let p = Policy::deny_all();
        for cap in all_caps() {
            assert!(matches!(p.decide(cap), Decision::Deny(_)), "{:?} should be denied", cap);
        }
    }

    /// Adding a deny never widens. Formally: for every cap, the new decision is never more permissive than the
    /// old one, where allow beats ask beats deny.
    #[test]
    fn monotonic_under_new_denies() {
        fn rank(d: &Decision) -> u8 {
            match d {
                Decision::Deny(_) => 0,
                Decision::Ask(_) => 1,
                Decision::Allow => 2,
            }
        }
        let base = Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write).asking(Cap::Delete);
        for cap in all_caps() {
            let tighter = base.clone().denying(cap);
            for other in all_caps() {
                assert!(
                    rank(&tighter.decide(other)) <= rank(&base.decide(other)),
                    "adding a deny to {:?} widened {:?}",
                    cap,
                    other
                );
            }
            // And the cap the deny was added to is now refused, whatever it was before.
            assert!(matches!(tighter.decide(cap), Decision::Deny(_)));
        }
    }

    #[test]
    fn first_session_is_read_only() {
        let p = Policy::first_session();
        assert!(p.decide(Cap::Read).is_allow());
        assert!(!p.decide(Cap::Write).is_allow());
        assert!(!p.decide(Cap::Exec).is_allow());
    }
    fn granting(path: &str, read: bool, write: bool) -> Policy {
        let mut p = Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write);
        p.grants.push(Grant { path: path.to_string(), read, write });
        p
    }

    #[test]
    fn a_grant_covers_the_folder_and_everything_inside_it_but_not_a_name_that_starts_the_same() {
        let g = Grant { path: "src".to_string(), read: true, write: true };
        assert!(g.covers("src"));
        assert!(g.covers("src/main.rs"));
        assert!(g.covers("src/deep/er.rs"));
        // `src2` is a different folder that happens to start with the same letters.
        assert!(!g.covers("src2/main.rs"));
        assert!(!g.covers("docs/src/main.rs"));
    }

    #[test]
    fn a_folder_can_be_turned_read_only_while_the_rest_of_the_workspace_can_be_written() {
        let p = granting("docs", true, false);
        assert!(p.decide_path(Cap::Write, "notes.txt").is_allow());
        assert!(matches!(p.decide_path(Cap::Write, "docs/readme.md"), Decision::Deny(_)));
        // Read was never in question, and a grant that says nothing about reading does not take it away.
        assert!(p.decide_path(Cap::Read, "docs/readme.md").is_allow());
        // Deleting follows writing: a file somebody may not write is not one they may erase.
        assert!(matches!(p.decide_path(Cap::Delete, "docs/readme.md"), Decision::Deny(_)));
    }

    #[test]
    fn a_folder_can_be_opened_inside_a_workspace_whose_writing_is_off() {
        let mut p = Policy::deny_all().allowing(Cap::Read);
        p.grants.push(Grant { path: "out".to_string(), read: true, write: true });
        assert!(matches!(p.decide_path(Cap::Write, "notes.txt"), Decision::Deny(_)));
        assert!(p.decide_path(Cap::Write, "out/report.md").is_allow());
    }

    #[test]
    fn the_most_specific_grant_is_the_one_that_answers() {
        let mut p = Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write);
        p.grants.push(Grant { path: "docs".to_string(), read: true, write: false });
        p.grants.push(Grant { path: "docs/drafts".to_string(), read: true, write: true });
        assert!(matches!(p.decide_path(Cap::Write, "docs/readme.md"), Decision::Deny(_)));
        assert!(p.decide_path(Cap::Write, "docs/drafts/one.md").is_allow());
    }

    #[test]
    fn a_path_that_climbs_out_matches_no_grant_and_a_deny_still_wins() {
        let p = granting("docs", true, false);
        // `..` out of the workspace is not a path any grant covers; the jail refuses it a moment later either way.
        assert_eq!(normalise("../etc/passwd"), None);
        assert!(p.decide_path(Cap::Write, "../etc/passwd").is_allow(), "the workspace row is the fallback");

        let mut denied = granting("docs", true, true);
        denied = denied.denying(Cap::Write);
        assert!(matches!(denied.decide_path(Cap::Write, "docs/x"), Decision::Deny(_)));
    }

    #[test]
    fn paths_are_normalised_before_they_are_compared() {
        assert_eq!(normalise("a/./b/../c").as_deref(), Some("a/c"));
        assert_eq!(normalise(r"docs\notes.md").as_deref(), Some("docs/notes.md"));
        assert_eq!(normalise("").as_deref(), Some(""));
        let p = granting("docs", true, false);
        // The same folder, spelled three ways, is the same answer.
        for spelling in ["docs/x", "./docs/x", "docs/sub/../x"] {
            assert!(matches!(p.decide_path(Cap::Write, spelling), Decision::Deny(_)), "{}", spelling);
        }
    }

    #[test]
    fn a_capability_that_is_not_about_a_path_is_decided_by_its_row_alone() {
        let p = Policy::deny_all();
        assert!(matches!(p.decide_path(Cap::Env, "src/main.rs"), Decision::Deny(_)));
        let p = Policy::deny_all().allowing(Cap::Env);
        assert!(p.decide_path(Cap::Env, "src/main.rs").is_allow());
    }

}
