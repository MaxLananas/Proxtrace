//! A `.harnessignore` in the folder that was opened, handled so it can only ever hide more.
//!
//! The notes asked for this by name: our own ignore file, working the way `.gitignore` does, because a workspace may
//! hold a `.env` that an agent should never see. The reason it is not simply read and obeyed is that the agent can
//! write inside the workspace, so the agent can write this file. A guard the guarded thing can edit is not a guard —
//! unless its only power is to take things away.
//!
//! So the file is subtractive and nothing else:
//!
//! - every pattern in it hides something from the agent, exactly like a pattern the person set in the policy
//! - a negation (`!pattern`) is refused and reported, because re-including a path is exactly the escalation this file
//!   must not have
//! - the person's own list is merged with it and never replaced by it, so a file cannot un-hide what the policy hides
//! - it is applied in the jail, which is the layer every path-touching act goes through, so it holds for reads, lists,
//!   writes and tools alike rather than only for the search tool
//!
//! What it cannot do: give the agent anything. There is no `.harnessallow` here for that reason, and lending a folder
//! is a decision a person makes in the app, not a line in a file the agent can type into.

use std::path::Path;

pub const FILE: &str = ".harnessignore";

/// A pattern that will not be used, and the line it came from, so the window can say what was ignored rather than
/// silently doing less than the file asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub line: usize,
    pub text: String,
    pub why: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FromFile {
    pub patterns: Vec<String>,
    pub refused: Vec<Refused>,
    /// Whether the file was there at all, so the window can say "read" rather than "empty".
    pub present: bool,
}

impl FromFile {
    pub fn summary(&self) -> String {
        if !self.present {
            return format!("no {} in the folder", FILE);
        }
        let mut said = format!("{} from {}", self.patterns.len(), FILE);
        if !self.refused.is_empty() {
            said.push_str(&format!(", {} line(s) not used", self.refused.len()));
        }
        said
    }
}

/// Read the file beside the workspace root. A missing file is not a problem, an unreadable one is reported as empty
/// with a refusal, and nothing here ever fails the session: a guard that cannot be read must not stop the app from
/// starting, it must simply hide nothing extra and say so.
pub fn read(root: &Path) -> FromFile {
    read_named(&root.join(FILE))
}

pub fn read_named(path: &Path) -> FromFile {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return FromFile::default(),
        Err(_) => {
            return FromFile {
                present: true,
                patterns: Vec::new(),
                refused: vec![Refused { line: 0, text: FILE.to_string(), why: "the file could not be read" }],
            }
        }
    };
    let mut out = FromFile { patterns: Vec::new(), refused: Vec::new(), present: true };
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('!') {
            out.refused.push(Refused {
                line,
                text: trimmed.to_string(),
                why: "a file the agent can write must not be able to re-include anything",
            });
            continue;
        }
        if trimmed.chars().count() > 200 {
            out.refused.push(Refused { line, text: first_chars(trimmed, 40), why: "that line is too long to read" });
            continue;
        }
        // `**` and a bare `/` mean the same thing to a person and different things to a matcher, so the pattern is
        // normalised once here rather than left for three places to interpret.
        let mut pattern = trimmed.replace('\\', "/");
        while pattern.starts_with('/') {
            pattern.remove(0);
        }
        while pattern.ends_with('/') {
            pattern.pop();
        }
        if pattern.is_empty() {
            continue;
        }
        if out.patterns.len() >= 200 {
            out.refused.push(Refused { line, text: pattern, why: "the file lists more than 200 patterns" });
            break;
        }
        out.patterns.push(pattern);
    }
    out
}

/// The person's patterns and the file's, as one list. Duplicates are dropped so the policy tab does not show the same
/// line twice, and the person's patterns come first because they are the ones a person typed.
pub fn merge(policy: &[String], from_file: &FromFile) -> Vec<String> {
    let mut out: Vec<String> = policy.to_vec();
    for pattern in &from_file.patterns {
        if !out.iter().any(|held| held.eq_ignore_ascii_case(pattern)) {
            out.push(pattern.clone());
        }
    }
    out
}

fn first_chars(text: &str, count: usize) -> String {
    text.chars().take(count).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_root(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("proxtrace-ignore-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_folder_without_the_file_hides_nothing_extra() {
        let root = a_root("none");
        let from_file = read(&root);
        assert!(!from_file.present);
        assert!(from_file.patterns.is_empty());
        assert_eq!(merge(&["node_modules".to_string()], &from_file), vec!["node_modules".to_string()]);
        assert!(from_file.summary().contains("no .harnessignore"), "{}", from_file.summary());
    }

    #[test]
    fn patterns_comments_and_blank_lines_are_read_the_way_a_person_writes_them() {
        let root = a_root("plain");
        std::fs::write(root.join(FILE), "# things the agent must not see\r\n\r\n.env\r\nsecrets/\r\n*.key\r\n").unwrap();
        let from_file = read(&root);
        assert_eq!(from_file.patterns, vec![".env", "secrets", "*.key"]);
        assert!(from_file.refused.is_empty());
        assert!(from_file.summary().contains("3 from .harnessignore"), "{}", from_file.summary());
    }

    #[test]
    fn a_negation_is_refused_because_the_file_can_only_take_things_away() {
        let root = a_root("negation");
        std::fs::write(root.join(FILE), ".env\n!src/main.rs\n").unwrap();
        let from_file = read(&root);
        assert_eq!(from_file.patterns, vec![".env"]);
        assert_eq!(from_file.refused.len(), 1);
        assert_eq!(from_file.refused[0].line, 2);
        assert!(from_file.refused[0].why.contains("re-include"), "{}", from_file.refused[0].why);
    }

    #[test]
    fn the_persons_own_list_is_never_replaced_by_the_file() {
        let root = a_root("merge");
        std::fs::write(root.join(FILE), "from-the-file\nnode_modules\n").unwrap();
        let from_file = read(&root);
        let merged = merge(&["node_modules".to_string(), "keys/".to_string()], &from_file);
        // The person's entries are all still there, and the file added one without duplicating the other.
        assert_eq!(merged, vec!["node_modules", "keys/", "from-the-file"]);
    }

    #[test]
    fn a_line_in_the_file_actually_keeps_the_agent_out_of_the_file() {
        let root = a_root("jail");
        std::fs::write(root.join(".env"), "SECRET=1\n").unwrap();
        std::fs::write(root.join(FILE), ".env\n").unwrap();
        let root_text = root.to_string_lossy().to_string();
        let with_file = proxtrace_core::jail::Jail::new(&root_text, cfg!(windows))
            .with_ignores(merge(&[], &read(&root)));
        assert!(with_file.admit(".env").is_err(), "the .harnessignore did not keep the path out");

        // And when the file is deleted the path comes back: the only thing that was doing the keeping was the file.
        std::fs::remove_file(root.join(FILE)).unwrap();
        let without_file = proxtrace_core::jail::Jail::new(&root_text, cfg!(windows))
            .with_ignores(merge(&[], &read(&root)));
        assert!(without_file.admit(".env").is_ok());
    }

    #[test]
    fn a_file_that_is_a_folder_or_unreadable_hides_nothing_and_says_so() {
        let root = a_root("folder");
        std::fs::create_dir_all(root.join(FILE)).unwrap();
        let from_file = read(&root);
        assert!(from_file.present);
        assert!(from_file.patterns.is_empty());
        assert_eq!(from_file.refused.len(), 1);
    }
}
