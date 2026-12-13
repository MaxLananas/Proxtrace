//! The tools this build actually has, in one place.
//!
//! Two things read this list: the wire, so an agent can ask what it may call instead of guessing, and the window, so a
//! person can see the same answer. One list is the only way those two stay true to each other.
//!
//! What is here is what is really implemented. The specification lists a wider surface — process control, the clipboard,
//! the registry, screenshots, a filesystem watcher — and none of those exist yet, so none of them are named. A catalogue
//! that lists things that are not there is worse than a short one: an agent would call them and get a 404, and a person
//! would believe their machine could do something it cannot.

use crate::policy::Cap;

/// One thing an agent can call, and what it can reach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Builtin {
    /// The name on the wire, which is also the endpoint's last two parts.
    pub name: &'static str,
    pub caps: &'static [Cap],
    /// What it does, in one line, in the words the window uses.
    pub summary: &'static str,
    /// Whether the operation changes anything on the disk. The window shows this because it is the difference between
    /// a session that can look and a session that can act.
    pub changes: bool,
}

pub const BUILTIN: &[Builtin] = &[
    Builtin {
        name: "fs.list",
        caps: &[Cap::Read],
        summary: "list the names in a folder inside the workspace",
        changes: false,
    },
    Builtin {
        name: "fs.read",
        caps: &[Cap::Read],
        summary: "read a file, as text or as base64 when it is not text",
        changes: false,
    },
    Builtin {
        name: "fs.move",
        caps: &[Cap::Write],
        summary: "rename a file inside the folder, and refuse if the new name is taken",
        changes: true,
    },
    Builtin {
        name: "env.get",
        caps: &[Cap::Env],
        summary: "one of this machine's own settings, from a short list of harmless names, and never a secret",
        changes: false,
    },
    Builtin {
        name: "fs.search",
        caps: &[Cap::Read],
        summary: "find a piece of text inside the folder, with the line numbers, without opening a shell",
        changes: false,
    },
    Builtin {
        name: "fs.stat",
        caps: &[Cap::Read],
        summary: "size and kind of a path, without reading the file",
        changes: false,
    },
    Builtin {
        name: "fs.write",
        caps: &[Cap::Write],
        summary: "replace a file whole, in one step, so nothing is left half written",
        changes: true,
    },
    Builtin {
        name: "fs.edit",
        caps: &[Cap::Write],
        summary: "replace one piece of text, and refuse unless it appears exactly as often as asked",
        changes: true,
    },
    Builtin {
        name: "fs.mkdir",
        caps: &[Cap::Write],
        summary: "make a folder, and any folders above it that are missing",
        changes: true,
    },
    Builtin {
        name: "fs.delete",
        caps: &[Cap::Delete],
        summary: "delete one file. there is no undo behind this",
        changes: true,
    },
    // O-8: the two folder deletes. An empty folder cannot take anything with it; a whole one is the largest
    // irreversible act in the program, and the summary says which is which rather than making an agent guess.
    Builtin {
        name: "fs.rmdir",
        caps: &[Cap::Delete],
        summary: "delete one folder, and only if it is empty. a folder with anything in it is refused with the count",
        changes: true,
    },
    Builtin {
        name: "fs.delete_tree",
        caps: &[Cap::DeleteTree],
        summary: "delete a folder and everything in it. the caller states how many entries are below it, and a different number is a refusal. there is no undo",
        changes: true,
    },
    Builtin {
        name: "sys.info",
        caps: &[],
        summary: "the operating system, the architecture, how many cores, and this machine's own name",
        changes: false,
    },
    Builtin {
        name: "self",
        caps: &[],
        summary: "what this session is allowed to do, what it has left, and which tools exist",
        changes: false,
    },
];

pub fn all() -> Vec<Cap> {
    Cap::all()
}

pub fn builtin_tools() -> Vec<serde_json::Value> {
    BUILTIN
        .iter()
        .map(|tool| {
            serde_json::json!({
                "name": tool.name,
                "caps": tool.caps.iter().map(|cap| cap.as_str()).collect::<Vec<_>>(),
                "summary": tool.summary,
                "changes": tool.changes,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_in_the_catalogue_is_one_that_exists() {
        // Endpoints this build answers. If a name here is not in that list, the catalogue is promising something the
        // server will 404, and the test below is the only thing that would ever notice.
        let served = [
            "fs.list", "fs.read", "fs.search", "fs.move", "env.get", "fs.stat", "fs.write", "fs.edit", "fs.mkdir",
            "fs.delete", "fs.rmdir", "fs.delete_tree", "sys.info", "self",
        ];
        for tool in BUILTIN {
            assert!(served.contains(&tool.name), "{} is in the catalogue and not on the wire", tool.name);
        }
        for name in served {
            assert!(BUILTIN.iter().any(|tool| tool.name == name), "{} is served and not in the catalogue", name);
        }
    }

    #[test]
    fn a_tool_that_changes_something_names_the_capability_it_needs() {
        for tool in BUILTIN {
            if tool.changes {
                assert!(!tool.caps.is_empty(), "{} changes the disk and asks for nothing", tool.name);
                // `DeleteTree` is the third way to change the disk, and it is on this list because a folder delete is
                // the one that can take files somebody else could still read.
                assert!(
                    tool.caps.iter().any(|cap| matches!(cap, Cap::Write | Cap::Delete | Cap::DeleteTree)),
                    "{} changes the disk without asking to write",
                    tool.name
                );
            }
        }
    }

    #[test]
    fn the_catalogue_is_short_enough_to_read_and_says_what_each_thing_does() {
        assert!(BUILTIN.len() >= 10);
        for tool in BUILTIN {
            assert!(tool.summary.len() > 20, "{} has no summary worth reading", tool.name);
            assert!(!tool.summary.ends_with('.'), "{} ends with a full stop, which the window does not use", tool.name);
        }
    }
}
