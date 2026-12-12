//! Lending a folder: turning the lines in a workspace policy into things the jail can address.
//!
//! The policy file holds one line per lent folder, written `name=path`, because an agent has to be given a name it can
//! type and a path is a terrible name. A bare path is accepted too and the folder's own name is used, since that is
//! what somebody would write if a person only thought of the path.
//!
//! Everything here is checks, and the checks fail closed: a line that cannot be read as a folder (relative, missing,
//! a file, a name with a separator in it, a duplicate name) lends nothing and says why. A lent folder is the one thing
//! in this app that reaches outside the workspace, so a half understood line is the last thing that should be guessed
//! at.

use proxtrace_core::jail::Lent;
use std::path::Path;

/// How many folders may be lent at once. The number is arbitrary and small on purpose: a list of twenty is a list
/// nobody checked.
pub const LIMIT: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    /// What the jail will be given. Only entries here are reachable.
    pub lent: Vec<Lent>,
    /// One line per entry that lends nothing, so the window and the command line can say so.
    pub refused: Vec<String>,
}

impl Parsed {
    pub fn summary(&self) -> String {
        if self.lent.is_empty() {
            let mut said = "nothing is lent".to_string();
            if !self.refused.is_empty() {
                said.push_str(&format!(", {} line(s) not used", self.refused.len()));
            }
            return said;
        }
        let names: Vec<String> = self.lent.iter().map(|lent| format!("@{}", lent.name)).collect();
        let mut said = format!("lent to the agent: {}", names.join(", "));
        if !self.refused.is_empty() {
            said.push_str(&format!(", {} line(s) not used", self.refused.len()));
        }
        said
    }
}

/// Read a policy's lend lines. `root` is the workspace, needed only so a relative path can be refused with the right
/// words rather than silently resolved against wherever the app was started.
pub fn parse(entries: &[String], root: &str) -> Parsed {
    let mut lent: Vec<Lent> = Vec::new();
    let mut refused = Vec::new();
    for entry in entries {
        let text = entry.trim();
        if text.is_empty() {
            continue;
        }
        if lent.len() >= LIMIT {
            refused.push(format!("{}: more than {} folders is more than this build lends", text, LIMIT));
            break;
        }
        let (name, path) = match text.split_once('=') {
            Some((name, path)) => (name.trim().to_string(), path.trim().to_string()),
            None => (String::new(), text.to_string()),
        };
        let path = match absolute(&path, root) {
            Ok(path) => path,
            Err(why) => {
                refused.push(format!("{}: {}", text, why));
                continue;
            }
        };
        let name = if name.is_empty() { folder_name(&path) } else { name };
        if let Err(why) = check_name(&name) {
            refused.push(format!("{}: {}", text, why));
            continue;
        }
        if lent.iter().any(|held| held.name.eq_ignore_ascii_case(&name)) {
            refused.push(format!("{}: {} is already lent to something else", text, name));
            continue;
        }
        if !Path::new(&path).is_dir() {
            refused.push(format!("{}: that is not a folder, so there is nothing to lend", text));
            continue;
        }
        lent.push(Lent { name, root: path });
    }
    Parsed { lent, refused }
}

/// Add one line to a policy's lend list, refusing a name that is already taken. Returns the list to save, so the caller
/// writes the file rather than this module.
pub fn add(entries: &[String], name: &str, path: &str, root: &str) -> Result<Vec<String>, String> {
    let path = absolute(path, root)?;
    let name = if name.trim().is_empty() { folder_name(&path) } else { name.trim().to_string() };
    check_name(&name)?;
    if !Path::new(&path).is_dir() {
        return Err(format!("{} is not a folder, so there is nothing to lend", path));
    }
    if entries.iter().any(|entry| entry_a_name(entry).eq_ignore_ascii_case(&name)) {
        return Err(format!("{} is already lent. take it back first with unlend", name));
    }
    let mut out = entries.to_vec();
    out.push(format!("{}={}", name, path));
    Ok(out)
}

/// Take one back by name. The folder is not touched: only the line goes away.
pub fn remove(entries: &[String], name: &str) -> Result<Vec<String>, String> {
    let wanted = name.trim().trim_start_matches('@');
    let before = entries.len();
    let kept: Vec<String> = entries
        .iter()
        .filter(|entry| !entry_a_name(entry).eq_ignore_ascii_case(wanted))
        .cloned()
        .collect();
    if kept.len() == before {
        return Err(format!("nothing is lent as {}", wanted));
    }
    Ok(kept)
}

fn entry_a_name(entry: &str) -> String {
    let text = entry.trim();
    match text.split_once('=') {
        Some((name, _)) if !name.trim().is_empty() => name.trim().to_string(),
        _ => folder_name(text),
    }
}

/// The name a person would call this folder: the last component of its path, with any trailing separator dropped.
fn folder_name(path: &str) -> String {
    let trimmed = path.trim_end_matches(|c| c == '\\' || c == '/');
    match trimmed.rsplit(|c| c == '\\' || c == '/').next() {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => String::new(),
    }
}

fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("the folder's name is empty, so there is nothing to type".to_string());
    }
    if name.contains(|c| c == '\\' || c == '/' || c == '=') {
        return Err(format!("{} cannot be a name, because a name is one word", name));
    }
    if name.contains(':') || name == "." || name == ".." {
        return Err(format!("{} cannot be a name", name));
    }
    if name.chars().count() > 48 {
        return Err(format!("{} is too long to type; lend it under a shorter name", name));
    }
    if name.chars().any(|c| (c as u32) < 0x20) {
        return Err("a name with a control character in it cannot be typed".to_string());
    }
    Ok(())
}

/// A lent folder has to be absolute, because it is by definition outside the workspace and there is nothing to be
/// relative to.
fn absolute(path: &str, root: &str) -> Result<String, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("no folder was named".to_string());
    }
    let rooted = trimmed.starts_with('\\')
        || trimmed.starts_with('/')
        || trimmed.get(1..2).map(|second| second == ":").unwrap_or(false);
    if !rooted {
        let where_it_would_be = if root.is_empty() { "the workspace".to_string() } else { root.to_string() };
        return Err(format!(
            "a lent folder has to be a full path; {} is inside {}",
            trimmed, where_it_would_be
        ));
    }
    // One separator on the way in, the one this machine uses, because everything after this point asks the file
    // system whether the folder is there. Both separators mean the same thing on Windows, and only the slash does
    // on the other platforms, which is why this is not simply "replace the slash".
    let mut clean = if cfg!(windows) { trimmed.replace('/', "\\") } else { trimmed.replace('\\', "/") };
    let floor = if cfg!(windows) { 3 } else { 1 };
    while clean.len() > floor && clean.ends_with(if cfg!(windows) { '\\' } else { '/' }) {
        clean.pop();
    }
    // A folder inside the workspace is already open, at a shorter name and with the person's own ignore list on it.
    // Lending it would make a second way in that is read-only but not ignored, which is one way in too many.
    let root = root.trim_end_matches(|c| c == '\\' || c == '/');
    if !root.is_empty() {
        let inside = if cfg!(windows) {
            let clean_lower = clean.to_lowercase();
            let root_lower = root.to_lowercase();
            clean_lower == root_lower || clean_lower.starts_with(&format!("{}\\", root_lower))
        } else {
            clean == root || clean.starts_with(&format!("{}/", root))
        };
        if inside {
            return Err(format!("{} is already open: it is inside the workspace", clean));
        }
    }
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_folder(name: &str) -> String {
        let dir = std::env::temp_dir().join(format!("proxtrace-lend-{}-{}", name, std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().to_string()
    }

    #[test]
    fn a_line_with_a_name_and_a_path_becomes_a_folder_the_agent_can_type() {
        let path = a_folder("named");
        let parsed = parse(&[format!("paperwork={}", path)], "C:\\work");
        assert!(parsed.refused.is_empty(), "{:?}", parsed.refused);
        assert_eq!(parsed.lent.len(), 1);
        assert_eq!(parsed.lent[0].name, "paperwork");
        assert!(std::path::Path::new(&parsed.lent[0].root).is_dir(), "root was {}", parsed.lent[0].root);
        assert!(parsed.summary().contains("@paperwork"), "{}", parsed.summary());
    }

    #[test]
    fn a_bare_path_is_lent_under_the_folders_own_name() {
        let path = a_folder("bare");
        let parsed = parse(&[path.clone()], "C:\\work");
        assert!(parsed.refused.is_empty(), "{:?}", parsed.refused);
        let own = path.rsplit(['\\', '/']).next().unwrap().to_string();
        assert_eq!(parsed.lent[0].name, own);
    }

    #[test]
    fn a_folder_inside_the_workspace_is_refused_because_the_workspace_is_already_open() {
        let parsed = parse(&["paperwork=sub\\papers".to_string()], "C:\\work");
        assert!(parsed.lent.is_empty());
        assert_eq!(parsed.refused.len(), 1);
        assert!(parsed.refused[0].contains("has to be a full path"), "{:?}", parsed.refused);
        assert!(parsed.refused[0].contains("C:\\work"), "{:?}", parsed.refused);
    }

    #[test]
    fn a_path_that_is_not_there_or_is_a_file_lends_nothing() {
        let parsed = parse(&["ghost=C:\\no\\such\\folder".to_string()], "C:\\work");
        assert!(parsed.lent.is_empty());
        assert!(parsed.refused[0].contains("not a folder"), "{:?}", parsed.refused);

        let path = a_folder("afile");
        let file = format!("{}\\a.txt", path);
        std::fs::write(&file, b"x").unwrap();
        let parsed = parse(&[file], "C:\\work");
        assert!(parsed.lent.is_empty());
    }

    #[test]
    fn a_folder_inside_the_workspace_is_refused_even_when_it_is_named_in_full() {
        let root = a_folder("self-lend");
        let inside = format!("{}{}inner", root, if cfg!(windows) { "\\" } else { "/" });
        std::fs::create_dir_all(&inside).unwrap();
        let err = add(&[], "inner", &inside, &root).unwrap_err();
        assert!(err.contains("already open"), "{}", err);
        // The workspace itself cannot be lent either.
        assert!(add(&[], "root", &root, &root).unwrap_err().contains("already open"));
    }

    #[test]
    fn one_name_cannot_point_at_two_folders() {
        let first = a_folder("one");
        let second = a_folder("two");
        let parsed = parse(&[format!("papers={}", first), format!("PAPERS={}", second)], "C:\\work");
        assert_eq!(parsed.lent.len(), 1);
        assert_eq!(parsed.refused.len(), 1);
        assert!(parsed.refused[0].contains("already lent"), "{:?}", parsed.refused);
    }

    #[test]
    fn a_name_with_a_separator_in_it_is_refused() {
        let path = a_folder("sep");
        let parsed = parse(&[format!("a/b={}", path)], "C:\\work");
        assert!(parsed.lent.is_empty());
        assert!(parsed.refused[0].contains("one word"), "{:?}", parsed.refused);
    }

    #[test]
    fn adding_and_taking_back_are_one_line_each_and_say_what_they_did() {
        let path = a_folder("roundtrip");
        let entries = add(&[], "papers", &path, "C:\\work").unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].starts_with("papers="), "{:?}", entries);
        // Twice is refused rather than doubled, under any capitalisation.
        assert!(add(&entries, "PAPERS", &path, "C:\\work").unwrap_err().contains("already lent"));
        let empty = remove(&entries, "@papers").unwrap();
        assert!(empty.is_empty());
        assert!(remove(&empty, "papers").unwrap_err().contains("nothing is lent"));
    }

    #[test]
    fn more_than_the_limit_is_refused_rather_than_listed_forever() {
        let dir = a_folder("limit");
        let mut many = Vec::new();
        for index in 0..(LIMIT + 1) {
            let sub = if cfg!(windows) { format!("{}\\{}", dir, index) } else { format!("{}/{}", dir, index) };
            std::fs::create_dir_all(&sub).unwrap();
            many.push(format!("f{}={}", index, sub));
        }
        let parsed = parse(&many, "C:\\work");
        assert_eq!(parsed.lent.len(), LIMIT);
        assert_eq!(parsed.refused.len(), 1);
    }
}
