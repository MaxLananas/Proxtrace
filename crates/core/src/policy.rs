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
}

impl Cap {
    /// Every capability this build knows about, in the order the window lists them. One function rather than a copy of
    /// the same eight names in every module that needs them.
    pub fn all() -> Vec<Cap> {
        vec![Cap::Read, Cap::Write, Cap::Delete, Cap::Exec, Cap::Spawn, Cap::Kill, Cap::Net, Cap::Lend, Cap::Env]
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

/// An immutable snapshot. The decision function takes it by value so a caller cannot mutate it mid request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub allow: BTreeSet<Cap>,
    pub ask: BTreeSet<Cap>,
    pub deny: BTreeSet<Cap>,
}

impl Policy {
    /// Deny everything. The starting point that fails closed.
    pub fn deny_all() -> Self {
        Policy { allow: BTreeSet::new(), ask: BTreeSet::new(), deny: BTreeSet::new() }
    }

    /// The first session: read only, until a human says otherwise.
    pub fn first_session() -> Self {
        let mut allow = BTreeSet::new();
        allow.insert(Cap::Read);
        Policy { allow, ask: BTreeSet::new(), deny: BTreeSet::new() }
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
}
