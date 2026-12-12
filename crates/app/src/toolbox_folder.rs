//! The tools folder, and what is in it.
//!
//! A tool is a program that speaks one small protocol: it is started with the workspace as its argument, it describes
//! itself, and it answers calls. Nothing here changes that. What this adds is a place to put one.
//!
//! `%APPDATA%\Proxtrace\tools\` is that place. A program dropped there is *found* — the window lists it, says what it
//! calls itself and what it can do — and it is not started until a person approves that exact file by its hash. That
//! distinction is the whole safety story of custom tools: discovery is not permission, and the window shows both
//! states side by side so nobody has to guess which one a tool is in.
//!
//! A tool that was approved and has since been rebuilt has different bytes, so it is a different program, and it goes
//! back to "not approved". The window says "changed" rather than "not approved", because the two mean different
//! things to the person reading it.

use crate::approval::{self, Approved};
use crate::runner::ToolRunner;
use proxtrace_platform::limits::JobLimits;
use std::path::{Path, PathBuf};

/// Where tools live. Created when it is first needed, never before.
pub fn folder(app_dir: &Path) -> PathBuf {
    app_dir.join("tools")
}

/// What the window says about one program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Approved at this exact hash, and started with the session.
    Ready,
    /// In the folder, never approved, not running.
    NeedsApproval,
    /// Approved once, different bytes now. A rebuilt tool is a different program.
    Changed,
    /// Was approved, and the file is no longer there.
    Gone,
    /// The file is there and does not behave like a tool.
    NotATool,
}

/// One program in the folder, as found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: String,
    /// What the program calls itself, when it would say.
    pub name: String,
    pub summary: String,
    pub blake3: String,
    pub state: State,
    /// The hash that was approved, and when. Shown when the row is opened, because "changed" on its own does not say
    /// what it changed from, and the promise on record is the thing being compared.
    pub approved_blake3: Option<String>,
    pub approved_at_ms: Option<u64>,
}

/// Read the folder without starting anything. Fast enough to do on every rescan and cheap enough to do on a keypress.
fn entries(app_dir: &Path) -> Vec<PathBuf> {
    let dir = folder(app_dir);
    let Ok(listing) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> = listing
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            // A half-downloaded file, a note, and the app's own scratch files are not tools.
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            !name.starts_with('.') && !name.ends_with(".part") && !name.ends_with(".txt") && !name.ends_with(".md")
        })
        .collect();
    out.sort();
    out
}

/// Ask a program what it is. This starts it, so it is only done for a program a person can see on the screen, and the
/// process is stopped as soon as the manifest arrives.
pub fn describe(program: &Path, workspace: &Path, limits: JobLimits) -> Option<(String, String)> {
    let runner = ToolRunner::start(program, workspace, limits).ok()?;
    let manifest = runner.manifest().clone();
    // Dropped here: the runner's own guard kills the process. A description is not a session.
    drop(runner);
    Some((manifest.name, manifest.summary))
}

/// What is in the folder, with the state of each. `describe_each` is false for the cheap listing (the state and the
/// hash only) and true when the window is about to show it, because describing a program means starting it.
pub fn scan(app_dir: &Path, workspace: &Path, describe_each: bool, limits: JobLimits) -> Vec<Found> {
    let approved = approval::load(app_dir).unwrap_or_default();
    let mut found = Vec::new();
    for path in entries(app_dir) {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let blake3 = proxtrace_tunnel::verify::hash(&bytes);
        let text = path.display().to_string();
        let held = approved.iter().find(|entry| entry.path == text);
        let state = match held {
            Some(entry) if entry.blake3 == blake3 => State::Ready,
            Some(_) => State::Changed,
            None => State::NeedsApproval,
        };
        let (name, summary) = match describe_each && state != State::NotATool {
            true => describe(&path, workspace, limits.clone()).unwrap_or_else(|| {
                (path.file_name().unwrap_or_default().to_string_lossy().to_string(), String::new())
            }),
            false => (path.file_name().unwrap_or_default().to_string_lossy().to_string(), String::new()),
        };
        // A program that could be started and would not say what it is cannot be offered to an agent. But "changed
        // since approval" is a more useful fact than "not a tool": it is about a program that used to be one.
        let state = if describe_each && summary.is_empty() && state == State::NeedsApproval {
            State::NotATool
        } else {
            state
        };
        found.push(Found {
            path: text,
            name,
            summary,
            blake3,
            state,
            approved_blake3: held.map(|entry| entry.blake3.clone()),
            approved_at_ms: held.map(|entry| entry.at_ms),
        });
    }
    // Approved tools whose file has gone are still facts worth showing: the approval is a promise about a program
    // that is no longer there, and dropping it silently would leave a list that does not match the disk.
    for entry in &approved {
        if !found.iter().any(|each| each.path == entry.path) {
            found.push(Found {
                path: entry.path.clone(),
                name: entry.name.clone(),
                summary: String::new(),
                blake3: entry.blake3.clone(),
                state: State::Gone,
                approved_blake3: Some(entry.blake3.clone()),
                approved_at_ms: Some(entry.at_ms),
            });
        }
    }
    found
}

/// Approve one found program at the hash it has now. Only ever called because a person pressed a key on the row.
pub fn approve(found: &Found, app_dir: &Path, at_ms: u64) -> Result<(), String> {
    approval::approve(
        app_dir,
        Approved {
            name: found.name.clone(),
            path: found.path.clone(),
            blake3: found.blake3.clone(),
            at_ms,
        },
    )
}

/// Take an approval away. The program stays where it is; it simply stops being started.
pub fn forget(path: &str, app_dir: &Path) -> Result<(), String> {
    let mut list = approval::load(app_dir)?;
    let before = list.len();
    list.retain(|entry| entry.path != path);
    if list.len() == before {
        return Ok(());
    }
    approval::save(app_dir, &list)
}

/// The programs a session should start: everything in the folder that is approved at its current hash. This is what
/// makes a double-click session have tools without a command line: the folder is the list.
pub fn programs_to_start(app_dir: &Path) -> Vec<String> {
    let approved = approval::load(app_dir).unwrap_or_default();
    let mut out = Vec::new();
    for path in entries(app_dir) {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let text = path.display().to_string();
        let digest = proxtrace_tunnel::verify::hash(&bytes);
        if approval::is_approved(&approved, None, &text, &digest) {
            out.push(text);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_dir(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("proxtrace-toolbox-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("tools")).unwrap();
        std::fs::create_dir_all(base.join("ws")).unwrap();
        base
    }

    fn a_program(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = folder(dir).join(name);
        std::fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn a_folder_that_was_never_made_is_no_tools_and_no_complaint() {
        let base = std::env::temp_dir().join(format!("proxtrace-toolbox-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        assert!(scan(&base, &base, false, JobLimits::default()).is_empty());
        assert!(programs_to_start(&base).is_empty());
    }

    #[test]
    fn a_program_in_the_folder_is_found_and_is_not_started_until_a_person_says_so() {
        let dir = a_dir("found");
        let program = a_program(&dir, "my-tool", "not really a program");
        let found = scan(&dir, &dir, false, JobLimits::default());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].state, State::NeedsApproval);
        // Discovery is not permission: nothing here is started for a session.
        assert!(programs_to_start(&dir).is_empty(), "an unapproved tool would have been started");

        approve(&found[0], &dir, 1).unwrap();
        assert_eq!(programs_to_start(&dir), vec![program.display().to_string()]);
        assert_eq!(scan(&dir, &dir, false, JobLimits::default())[0].state, State::Ready);
    }

    #[test]
    fn a_tool_that_was_rebuilt_is_a_different_program_and_says_changed() {
        let dir = a_dir("changed");
        let program = a_program(&dir, "my-tool", "version one");
        approve(&scan(&dir, &dir, false, JobLimits::default())[0], &dir, 1).unwrap();
        std::fs::write(&program, "version two").unwrap();
        let found = scan(&dir, &dir, false, JobLimits::default());
        assert_eq!(found[0].state, State::Changed);
        assert!(programs_to_start(&dir).is_empty(), "the rebuilt tool was started without anybody approving it");
    }

    #[test]
    fn an_approved_tool_whose_file_went_away_is_still_shown() {
        let dir = a_dir("gone");
        let program = a_program(&dir, "my-tool", "version one");
        approve(&scan(&dir, &dir, false, JobLimits::default())[0], &dir, 1).unwrap();
        std::fs::remove_file(&program).unwrap();
        let found = scan(&dir, &dir, false, JobLimits::default());
        assert_eq!(found.len(), 1, "{:?}", found);
        assert_eq!(found[0].state, State::Gone);
    }

    #[test]
    fn taking_the_approval_away_leaves_the_program_alone() {
        let dir = a_dir("forget");
        let program = a_program(&dir, "my-tool", "version one");
        approve(&scan(&dir, &dir, false, JobLimits::default())[0], &dir, 1).unwrap();
        forget(&program.display().to_string(), &dir).unwrap();
        assert!(program.exists(), "the program was deleted");
        assert_eq!(scan(&dir, &dir, false, JobLimits::default())[0].state, State::NeedsApproval);
        assert!(programs_to_start(&dir).is_empty());
    }

    #[test]
    fn notes_and_half_written_files_are_not_tools() {
        let dir = a_dir("notes");
        a_program(&dir, "readme.txt", "these are my tools");
        a_program(&dir, "download.part", "half a program");
        a_program(&dir, ".hidden", "x");
        assert!(scan(&dir, &dir, false, JobLimits::default()).is_empty(), "{:?}", scan(&dir, &dir, false, JobLimits::default()));
    }
}

/// The rows that open under a tool: what the one-line row cannot hold, in the order somebody deciding would want it.
///
/// The hash is the whole point of this screen. A person approving a program is approving those exact bytes, so the
/// value is shown in full — not shortened to twelve characters, which is enough to compare two programs on a screen
/// and not enough to compare one against a file somebody downloaded.
pub fn detail(found: &Found) -> Vec<(String, String)> {
    let mut rows = vec![
        ("File".to_string(), found.path.clone()),
        ("Its hash now".to_string(), found.blake3.clone()),
    ];
    match (&found.approved_blake3, found.approved_at_ms) {
        (Some(hash), Some(at)) => {
            rows.push(("Approved hash".to_string(), hash.clone()));
            rows.push(("Approved at".to_string(), when(at)));
            if hash != &found.blake3 {
                rows.push((
                    "What that means".to_string(),
                    "the bytes changed since somebody said yes, so this is a different program and starts as a stranger"
                        .to_string(),
                ));
            }
        }
        _ => rows.push((
            "Approved hash".to_string(),
            "nothing. it has never been approved, so nothing starts it".to_string(),
        )),
    }
    rows.push(("What it is".to_string(), match found.summary.is_empty() {
        true => "the program did not say. a tool that will not describe itself cannot be approved".to_string(),
        false => found.summary.clone(),
    }));
    rows
}

/// A time a person can read. The record keeps milliseconds since the epoch because a clock can be compared; a screen
/// needs a date.
fn when(at_ms: u64) -> String {
    let seconds = at_ms / 1000;
    let days = seconds / 86_400;
    let rest = seconds % 86_400;
    // Civil date from days since the epoch, good for any date this century and every one before it.
    let (year, month, day) = civil_from_days(days as i64);
    format!("{:04}-{:02}-{:02} {:02}:{:02} UTC", year, month, day, rest / 3600, (rest % 3600) / 60)
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}
