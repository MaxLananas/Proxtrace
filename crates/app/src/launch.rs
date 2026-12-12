//! The screen you get when you double-click the program.
//!
//! Everything this app can do was reachable only by typing a command with a folder in it, which is a fine way to build
//! a tool and a poor way to hand one to somebody. So there is a window before the session: the folders this machine
//! has opened before, most recent first, with the one that was open last already selected; and one line at the top for
//! making a new folder to open.
//!
//! Nothing here is a second way of doing anything. Every choice ends in the same call the command line makes, with the
//! same folder, so the window and `proxtrace --workspace DIR` cannot drift apart: the window is just the part that
//! knows which folder you meant.
//!
//! What this does not do is guess. It never opens a folder you did not pick, never creates one without a name you
//! typed, and never touches a folder it only knows about because it is on a list.

use crate::fetch::{self, Helper, Progress};
use proxtrace_screen::cells;
use proxtrace_screen::hint::HintBox;
use proxtrace_screen::layout::{can_draw, Size};
use proxtrace_screen::{Frame, Key, Panel};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

/// The list of folders this machine has opened, and which was open last. Small enough to be read and repaired by hand,
/// which is the point of a file this app keeps about itself.
const LIST: &str = "opened.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub path: String,
    pub times: u64,
    pub at_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub last: Option<String>,
    pub opened: Vec<Opened>,
}

/// What the window was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Open(PathBuf),
    Quit,
}

/// What a row on the list is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    New,
    Folder { path: String, note: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Mode {
    Choose,
    /// Typing the name of a new folder. Escape goes back to the list without making anything.
    Name(String),
    /// The name was typed and a folder of that name is there. Enter makes another one, escape goes back.
    Taken(String),
}

pub struct Launcher {
    app_dir: PathBuf,
    helper: Helper,
    /// The fetch, while one is running. The window keeps drawing and polls this; it never waits on a socket.
    fetching: Option<Receiver<Progress>>,
    /// What the fetch has said so far, so the status line can name the step rather than a spinner and a shrug.
    progress: Option<Progress>,
    /// Where a new folder goes unless the person types a full path.
    home_for_new: PathBuf,
    history: History,
    selected: usize,
    mode: Mode,
    /// Where the last new folder was made, or the reason it was not: a moment, not a mode, so the keys come back.
    hint: HintBox,
    done: bool,
    choice: Option<Choice>,
}

impl Launcher {
    pub fn new(app_dir: &Path) -> Launcher {
        let history = read_history(app_dir);
        let home_for_new = default_parent();
        // The folder open last is the one the arrow keys start on, which is the whole convenience of this screen.
        let selected = match &history.last {
            Some(last) => history.opened.iter().position(|entry| &entry.path == last).map(|at| at + 1).unwrap_or(0),
            None => 0,
        };
        Launcher {
            app_dir: app_dir.to_path_buf(),
            helper: fetch::status(app_dir),
            fetching: None,
            progress: None,
            home_for_new,
            history,
            selected,
            mode: Mode::Choose,
            hint: HintBox::default(),
            done: false,
            choice: None,
        }
    }

    /// The choice, once the window is done with. `None` only if it stopped without one, which is not a state a person
    /// can reach: the loop exits on `q`, and `q` is a choice.
    pub fn choice(&self) -> Option<Choice> {
        self.choice.clone()
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![Row::New];
        for entry in &self.history.opened {
            rows.push(Row::Folder { path: entry.path.clone(), note: describe(entry) });
        }
        rows
    }

    /// Folders whose time has come: they are on the list, and they are gone. Marked rather than hidden, because a
    /// folder on a stick that is not plugged in has not been deleted, and a list that quietly drops it is a list that
    /// has to be rebuilt from memory next time.
    fn open_selected(&mut self) {
        let rows = self.rows();
        match rows.get(self.selected).cloned() {
            Some(Row::New) => self.mode = Mode::Name(String::new()),
            Some(Row::Folder { path, .. }) => {
                let path = PathBuf::from(path);
                if path.is_dir() {
                    self.choose(Choice::Open(path));
                } else {
                    self.hint
                        .set("that folder is not there any more. it stays on the list, and nothing was opened.");
                }
            }
            None => {}
        }
    }

    fn choose(&mut self, choice: Choice) {
        self.choice = Some(choice);
        self.done = true;
    }

    /// Make the folder the person named and open it. A name with a path separator in it is refused rather than
    /// quietly turning into somewhere else: a box that says "name" should not be able to write outside where it says.
    fn make_folder(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            self.hint.set("type a name for the folder first.");
            return;
        }
        if name.contains('/') || name.contains('\\') || name == "." || name == ".." {
            self.hint.set("a name, not a path. the folder is made inside the one named above.");
            return;
        }
        let folder = self.home_for_new.join(name);
        if let Err(reason) = std::fs::create_dir_all(&folder) {
            self.hint.set(format!("that folder could not be made: {}", reason));
            return;
        }
        self.mode = Mode::Choose;
        self.choose(Choice::Open(folder));
    }

    pub fn key(&mut self, key: Key) {
        match self.mode.clone() {
            Mode::Choose => match key {
                Key::Character('q') | Key::Interrupt | Key::Escape => self.choose(Choice::Quit),
                Key::Up => self.selected = self.selected.saturating_sub(1),
                Key::Down => {
                    let count = self.rows().len();
                    if self.selected + 1 < count {
                        self.selected += 1;
                    }
                }
                Key::Enter | Key::Right => self.open_selected(),
                Key::Character('n') => self.mode = Mode::Name(String::new()),
                Key::Character('h') => self.fetch_helper(),
                Key::Character('x') => self.forget_selected(),
                _ => {}
            },
            Mode::Name(text) => match key {
                Key::Escape | Key::Interrupt => {
                    self.mode = Mode::Choose;
                    self.hint.clear();
                }
                Key::Enter => {
                    let trimmed = text.trim().to_string();
                    if !trimmed.is_empty() && self.home_for_new.join(&trimmed).exists() {
                        self.mode = Mode::Taken(trimmed);
                    } else {
                        self.make_folder(&text);
                    }
                }
                Key::Backspace => {
                    let mut text = text;
                    text.pop();
                    self.mode = Mode::Name(text);
                }
                Key::Character(character) if !character.is_control() => {
                    let mut text = text;
                    if text.chars().count() < 60 {
                        text.push(character);
                    }
                    self.mode = Mode::Name(text);
                }
                _ => {}
            },
            Mode::Taken(name) => match key {
                Key::Enter => {
                    // Making it anyway is a real choice: a second folder of the same name is easy to do by accident
                    // and easy to mean, so it is asked about rather than done.
                    let folder = self.home_for_new.join(&name);
                    self.mode = Mode::Choose;
                    self.choose(Choice::Open(folder));
                }
                Key::Escape | Key::Interrupt => {
                    self.mode = Mode::Name(name);
                    self.hint.clear();
                }
                _ => {}
            },
        }
    }

    /// Fetch the tunnel helper, or say why there is no need to. This is the difference between a program that works
    /// when it is opened and one that works only after somebody reads the usage.
    pub fn fetch_helper(&mut self) {
        if let Some(_running) = &self.fetching {
            self.hint.set("the helper is already being fetched. it is about 55 MB.");
            return;
        }
        if self.helper.is_there() {
            let already = match &self.helper {
                Helper::Installed { version, path } => format!("the helper is already here: {} ({})", path, version),
                Helper::OnPath { path } => format!("the helper is already here: {} (found on your path)", path),
                Helper::None => String::new(),
            };
            self.hint.set(already);
            return;
        }
        self.fetching = Some(fetch::spawn(self.app_dir.clone()));
        self.progress = Some(Progress::Reading { source: crate::install::official_source() });
        self.hint.clear();
    }

    /// Take whatever the fetch has said. Called every tick, and the reason the fetch runs on its own thread.
    pub fn poll_helper(&mut self) {
        let Some(receiver) = &self.fetching else { return };
        let mut finished = false;
        while let Ok(progress) = receiver.try_recv() {
            match &progress {
                Progress::Reading { .. } => self.progress = Some(progress),
                Progress::Read { .. } => self.progress = Some(progress),
                Progress::Installed { version, blake3, bytes } => {
                    self.helper = fetch::status(&self.app_dir);
                    self.hint.set(format!(
                        "the tunnel helper is installed: {} ({} bytes, blake3 {}). the window can reach the outside now.",
                        version, bytes, blake3
                    ));
                    self.progress = None;
                    finished = true;
                }
                Progress::Failed(reason) => {
                    self.hint.set(format!("the helper was not fetched: {}", reason));
                    self.progress = None;
                    finished = true;
                }
            }
        }
        if finished {
            self.fetching = None;
        }
    }

    fn helper_line(&self) -> Option<(String, bool)> {
        // The bool is whether the line is a warning, which the caller draws differently. Nothing else on this screen
        // is allowed to be yellow: a warning that shares a colour with a normal row is not a warning.
        if let Some(progress) = &self.progress {
            let said = match progress {
                Progress::Reading { source } => format!("fetching Cloudflare's release for this platform from {} …", fit_text(source, 90)),
                Progress::Read { bytes, blake3 } => {
                    format!("read {} bytes, blake3 {}. placing it …", bytes, &blake3[..blake3.len().min(16)])
                }
                Progress::Installed { .. } | Progress::Failed(_) => String::new(),
            };
            if !said.is_empty() {
                return Some((said, false));
            }
        }
        match &self.helper {
            Helper::None => Some((
                "no tunnel helper: this machine cannot be reached from outside until one is installed. press h to fetch Cloudflare's release, about 55 MB.".to_string(),
                true,
            )),
            Helper::Installed { .. } | Helper::OnPath { .. } => None,
        }
    }

    fn forget_selected(&mut self) {
        let rows = self.rows();
        if let Some(Row::Folder { path, .. }) = rows.get(self.selected).cloned() {
            self.history.opened.retain(|entry| entry.path != path);
            if self.history.last.as_deref() == Some(path.as_str()) {
                self.history.last = None;
            }
            if self.selected >= self.rows().len() {
                self.selected = self.rows().len().saturating_sub(1);
            }
            if let Err(reason) = write_history(&self.app_dir, &self.history) {
                self.hint.set(format!("taken off the list, and the list could not be saved: {}", reason));
            } else {
                self.hint.set("taken off the list. the folder itself is untouched.");
            }
        }
    }

    fn draw_choose(&self, frame: &mut Frame, size: Size) {
        let columns = size.columns as usize;
        let rows = size.rows as usize;
        let body_top = 4;
        let body_height = rows.saturating_sub(body_top + 2);

        frame.set(2, &format!("{}Which folder should the agent work in?{}", DIM, RESET));
        frame.rule(3);

        let entries = self.rows();
        // One row of the space belongs to nothing in particular, so the last folder is never jammed against the rule.
        let visible_rows = body_height.saturating_sub(1).max(1);
        let first = if entries.len() > visible_rows && self.selected >= visible_rows {
            self.selected + 1 - visible_rows
        } else {
            0
        };
        for (offset, entry) in entries.iter().skip(first).take(visible_rows).enumerate() {
            let index = first + offset;
            let row = body_top + offset;
            let selected = index == self.selected;
            let marker = if selected { ">" } else { " " };
            match entry {
                Row::New => {
                    let left = format!(" {} Create a new folder", marker);
                    let right = format!("in {} ", fit_text(&self.home_for_new.display().to_string(), columns / 2));
                    let line = two_parts(&left, &right, columns);
                    frame.set(row, &decorate(&line, selected, false));
                }
                Row::Folder { path, note } => {
                    // The list is read, so the path is shown the way a person reads it rather than the way
                    // `canonicalize` answered; the entry itself keeps the exact path.
                    let left = format!(
                        " {} {}",
                        marker,
                        fit_text(&crate::paths::shown_text(path), columns.saturating_sub(28))
                    );
                    let right = format!("{} ", note);
                    let line = two_parts(&left, &right, columns);
                    let missing = !Path::new(path).is_dir();
                    frame.set(row, &decorate(&line, selected, missing));
                }
            }
        }

        if entries.len() == 1 {
            let row = body_top + 1;
            if row < rows.saturating_sub(2) {
                frame.set(
                    row,
                    &format!("{}No folder has been opened on this machine yet.{}", DIM, RESET),
                );
            }
        }
    }

    fn draw_name(&self, frame: &mut Frame, size: Size, text: &str, taken: bool) {
        let columns = size.columns as usize;
        let rows = size.rows as usize;
        frame.set(2, &format!("{}Make a folder to open to an agent{}", DIM, RESET));
        frame.rule(3);
        frame.set(5, &format!("Name{}", if taken { " (that one is already there)" } else { "" }));
        let room = columns.saturating_sub(4);
        frame.set(6, &format!("{}{}{}", ACCENT, cells::pad(&format!("{}_", text), room), RESET));
        frame.set(8, &format!("{}It will be made in{}", DIM, RESET));
        frame.set(9, &format!("{}{}{}", ACCENT, fit_text(&self.home_for_new.display().to_string(), room), RESET));
        if rows > 12 {
            let explanation = if taken {
                "Enter opens the folder that is already there. Escape goes back, and nothing is created."
            } else {
                "Enter makes the folder and opens it. Escape goes back, and nothing is created."
            };
            frame.set(11, &format!("{}{}{}", DIM, fit_text(explanation, columns), RESET));
        }
    }
}

const RESET: &str = "\u{1b}[0m";
const ACCENT: &str = "\u{1b}[36m";
const DIM: &str = "\u{1b}[2m";
const ACTIVE: &str = "\u{1b}[7m";
const WARN: &str = "\u{1b}[33m";

impl Panel for Launcher {
    fn frame(&self, size: Size, _tick: u64) -> Frame {
        if !can_draw(size) {
            let mut frame = Frame::new(size.columns as usize, size.rows.max(1) as usize);
            frame.set(0, &format!("{}this window is too small to show the folders{}", ACCENT, RESET));
            return frame;
        }
        let columns = size.columns as usize;
        let rows = size.rows as usize;
        let mut frame = Frame::new(columns, rows);
        frame.compose(
            0,
            &[
                (&format!("{}proxtrace{} {}", ACCENT, RESET, env!("CARGO_PKG_VERSION")), columns.saturating_sub(14)),
                ("no session ", 11),
            ],
        );
        frame.rule(1);

        match &self.mode {
            Mode::Choose => self.draw_choose(&mut frame, size),
            Mode::Name(text) => self.draw_name(&mut frame, size, text, false),
            Mode::Taken(name) => self.draw_name(&mut frame, size, name, true),
        }

        // The helper line sits directly above the rule, where a person's eye falls after the list.
        if let Some((line, warning)) = self.helper_line() {
            let depth = if warning { WARN } else { DIM };
            frame.set(rows - 3, &format!("{}{}{}", depth, fit_text(&line, columns), RESET));
        }

        frame.rule(rows - 2);
        let footer = if !self.hint.is_empty() {
            self.hint.text().to_string()
        } else {
            match self.mode {
                Mode::Choose if !self.helper.is_there() => {
                    "Up Down choose   Enter open   N new folder   H fetch the tunnel helper   Q quit".to_string()
                }
                Mode::Choose => "Up Down choose   Enter open   N new folder   X take off the list   Q quit".to_string(),
                Mode::Name(_) | Mode::Taken(_) => "Type a name   Enter go on   Escape back".to_string(),
            }
        };
        frame.set(rows - 1, &format!("{}{}{}", DIM, fit_text(&footer, columns), RESET));
        frame
    }

    fn key(&mut self, key: Key) {
        Launcher::key(self, key);
        // A typed name clears the last hint, because the hint was about the thing before it.
        if let Mode::Name(_) = self.mode {
            let said = self.hint.text();
            if said.starts_with("that folder") || said.starts_with("type a name") || said.starts_with("a name, not") {
                self.hint.clear();
            }
        }
    }

    fn tick(&mut self) {
        self.poll_helper();
        // The hint says what just happened and then gets out of the way, so the keys are back where a person looks.
        self.hint.age();
    }

    fn done(&self) -> bool {
        self.done
    }
}

/// The list of folders, read from the app's own folder. A file that cannot be read is not a reason to refuse to start:
/// the worst case is a list that starts empty.
pub fn read_history(app_dir: &Path) -> History {
    let Ok(text) = std::fs::read_to_string(app_dir.join(LIST)) else {
        return History::default();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return History::default();
    };
    let last = value.get("last").and_then(|v| v.as_str()).map(|s| s.to_string());
    let mut opened: Vec<Opened> = value
        .get("opened")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|entry| {
                    Some(Opened {
                        path: entry.get("path")?.as_str()?.to_string(),
                        times: entry.get("times").and_then(|v| v.as_u64()).unwrap_or(1),
                        at_ms: entry.get("at_ms").and_then(|v| v.as_u64()).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    // Newest first, and the same folder never twice — the newest record of a folder wins. A list that was edited by
    // hand, or written by an older version, should still come out in one piece.
    opened.sort_by(|a, b| b.at_ms.cmp(&a.at_ms));
    let mut seen = std::collections::HashSet::new();
    opened.retain(|entry| seen.insert(entry.path.clone()));
    History { last, opened }
}

pub fn write_history(app_dir: &Path, history: &History) -> Result<(), String> {
    std::fs::create_dir_all(app_dir).map_err(|e| format!("{}", e))?;
    let value = serde_json::json!({
        "schema": 1,
        "last": history.last,
        "opened": history.opened.iter().map(|entry| serde_json::json!({
            "path": entry.path,
            "times": entry.times,
            "at_ms": entry.at_ms,
        })).collect::<Vec<_>>(),
    });
    std::fs::write(app_dir.join(LIST), format!("{}\n", value)).map_err(|e| format!("{}", e))
}

/// Put a folder on the list and say it was opened just now, which is what makes it first next time. Called for every
/// session, whether the folder was chosen in the window or named on the command line, so the two roads feed one list.
pub fn remember(app_dir: &Path, folder: &Path, at_ms: u64) -> Result<(), String> {
    let mut history = read_history(app_dir);
    let path = folder.display().to_string();
    let times = history.opened.iter().find(|entry| entry.path == path).map(|entry| entry.times).unwrap_or(0) + 1;
    history.opened.retain(|entry| entry.path != path);
    history.opened.insert(0, Opened { path: path.clone(), times, at_ms });
    history.last = Some(path);
    write_history(app_dir, &history)
}

/// Where a new folder goes when nobody says otherwise: `Documents/Proxtrace` on the machine's own home folder, made on
/// demand. Somewhere a person would think to look, and never somewhere they did not name.
fn default_parent() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Documents").join("Proxtrace")
}

fn describe(entry: &Opened) -> String {
    if entry.times > 1 {
        format!("opened {} times", entry.times)
    } else {
        "opened once".to_string()
    }
}

fn fit_text(text: &str, room: usize) -> String {
    cells::fit(text, room)
}

/// One row made of a left part and a right part, with the right part against the edge. Widths are decided here so the
/// frame's padding never has to guess.
fn two_parts(left: &str, right: &str, columns: usize) -> String {
    let right_width = cells::width(right).min(columns);
    let left_room = columns.saturating_sub(right_width);
    let mut line = cells::pad(left, left_room);
    line.push_str(&cells::pad(right, right_width));
    line
}

fn decorate(line: &str, selected: bool, missing: bool) -> String {
    if selected {
        format!("{}{}{}", ACTIVE, line, RESET)
    } else if missing {
        format!("{}{}{}", WARN, line, RESET)
    } else {
        line.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proxtrace-launch-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn launcher_with(app_dir: &Path) -> Launcher {
        let mut launcher = Launcher::new(app_dir);
        // New folders are made in the test's own folder, so a test never writes into Documents.
        launcher.home_for_new = app_dir.join("made");
        std::fs::create_dir_all(&launcher.home_for_new).unwrap();
        launcher
    }

    #[test]
    fn the_first_thing_on_the_list_is_making_a_folder_and_there_is_nothing_else_on_it_yet() {
        let app = a_dir("empty");
        let launcher = launcher_with(&app);
        let rows = launcher.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0], Row::New);
        // And the screen says so rather than showing a blank space.
        let frame = launcher.frame(Size::new(90, 20), 0);
        let all = (0..20).map(|row| frame.line(row).to_string()).collect::<Vec<_>>().join("\n");
        assert!(all.contains("No folder has been opened"), "{}", all);
    }

    #[test]
    fn the_folder_opened_last_is_the_one_the_arrows_start_on() {
        let app = a_dir("last");
        for (name, at) in [("one", 100u64), ("two", 200), ("three", 300)] {
            let folder = app.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            remember(&app, &folder, at).unwrap();
        }
        let launcher = launcher_with(&app);
        // Newest first, and the selection is on the one that was open last, which is the newest.
        let rows = launcher.rows();
        assert!(matches!(&rows[1], Row::Folder { path, .. } if path.ends_with("three")));
        assert!(matches!(&rows[2], Row::Folder { path, .. } if path.ends_with("two")));
        assert_eq!(launcher.selected, 1);
    }

    #[test]
    fn opening_a_folder_again_counts_up_rather_than_starting_over() {
        let app = a_dir("counts");
        let folder = app.join("again");
        std::fs::create_dir_all(&folder).unwrap();
        remember(&app, &folder, 10).unwrap();
        remember(&app, &folder, 20).unwrap();
        remember(&app, &folder, 30).unwrap();
        let history = read_history(&app);
        assert_eq!(history.opened.len(), 1, "{:?}", history.opened);
        assert_eq!(history.opened[0].times, 3, "{:?}", history.opened);
        assert_eq!(history.opened[0].at_ms, 30);
    }

    #[test]
    fn a_folder_that_is_gone_is_not_opened_and_says_why() {
        let app = a_dir("gone");
        let folder = app.join("unplugged");
        std::fs::create_dir_all(&folder).unwrap();
        remember(&app, &folder, 10).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        let mut launcher = launcher_with(&app);
        launcher.key(Key::Enter);
        assert_eq!(launcher.choice(), None, "it opened something that is not there");
        assert!(launcher.hint.text().contains("not there any more"), "{}", launcher.hint.text());
    }

    #[test]
    fn choosing_a_folder_ends_the_window_with_that_folder_and_nothing_else() {
        let app = a_dir("choose");
        let folder = app.join("taxes");
        std::fs::create_dir_all(&folder).unwrap();
        remember(&app, &folder, 10).unwrap();
        let mut launcher = launcher_with(&app);
        launcher.key(Key::Enter);
        assert_eq!(launcher.choice(), Some(Choice::Open(folder)));
        assert!(launcher.done());
    }

    #[test]
    fn a_new_folder_is_made_from_a_typed_name_and_opened() {
        let app = a_dir("new");
        let mut launcher = launcher_with(&app);
        launcher.key(Key::Character('n'));
        for character in "notes".chars() {
            launcher.key(Key::Character(character));
        }
        launcher.key(Key::Enter);
        let made = launcher.home_for_new.join("notes");
        assert!(made.is_dir(), "the folder was not made");
        assert_eq!(launcher.choice(), Some(Choice::Open(made)));
    }

    #[test]
    fn a_name_is_a_name_and_cannot_be_a_path_to_somewhere_else() {
        let app = a_dir("path");
        let mut launcher = launcher_with(&app);
        launcher.key(Key::Character('n'));
        for character in "..\\..\\windows".chars() {
            launcher.key(Key::Character(character));
        }
        launcher.key(Key::Enter);
        assert_eq!(launcher.choice(), None, "it wrote outside the folder it named");
        assert!(launcher.hint.text().contains("a name, not a path"), "{}", launcher.hint.text());
        assert!(!app.join("made/..").join("windows").exists());
    }

    #[test]
    fn a_name_that_is_already_there_is_asked_about_and_enter_takes_the_folder_that_exists() {
        let app = a_dir("taken");
        let mut launcher = launcher_with(&app);
        std::fs::create_dir_all(launcher.home_for_new.join("notes")).unwrap();
        launcher.key(Key::Character('n'));
        for character in "notes".chars() {
            launcher.key(Key::Character(character));
        }
        launcher.key(Key::Enter);
        assert_eq!(launcher.mode, Mode::Taken("notes".to_string()));
        assert_eq!(launcher.choice(), None);
        launcher.key(Key::Enter);
        assert_eq!(launcher.choice(), Some(Choice::Open(launcher_home("taken").join("notes"))));
    }

    fn launcher_home(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("proxtrace-launch-{}-{}", name, std::process::id()))
            .join("made")
    }

    #[test]
    fn escape_and_q_leave_without_opening_anything() {
        let app = a_dir("quit");
        let mut launcher = launcher_with(&app);
        launcher.key(Key::Character('q'));
        assert_eq!(launcher.choice(), Some(Choice::Quit));
        assert!(launcher.done());

        let mut second = launcher_with(&app);
        second.key(Key::Character('n'));
        second.key(Key::Escape);
        assert_eq!(second.choice(), None, "escape from the name box closed the window");
        assert_eq!(second.mode, Mode::Choose);
    }

    #[test]
    fn taking_a_folder_off_the_list_keeps_the_folder() {
        let app = a_dir("forget");
        let folder = app.join("keep-me");
        std::fs::create_dir_all(&folder).unwrap();
        remember(&app, &folder, 10).unwrap();
        let mut launcher = launcher_with(&app);
        launcher.key(Key::Character('x'));
        assert!(read_history(&app).opened.is_empty(), "the list still has it");
        assert!(folder.is_dir(), "the folder itself was deleted");
        assert!(launcher.hint.text().contains("untouched"), "{}", launcher.hint.text());
    }

    #[test]
    fn with_no_helper_the_window_says_so_and_names_the_key() {
        let app = a_dir("helper");
        let mut launcher = launcher_with(&app);
        launcher.helper = Helper::None;
        let (line, warning) = launcher.helper_line().expect("there should be a warning");
        assert!(warning, "no helper is a warning and has to look like one");
        assert!(line.contains("press h"), "{}", line);
        assert!(line.contains("55 MB"), "the size belongs in the question: {}", line);

        // With one, there is nothing to say and no key to offer.
        launcher.helper = Helper::Installed { version: "2026.12.0".to_string(), path: "/x/cloudflared".to_string() };
        assert_eq!(launcher.helper_line(), None);
    }

    #[test]
    fn asking_for_the_helper_when_one_is_there_does_nothing_but_say_so() {
        let app = a_dir("helperthere");
        let mut launcher = launcher_with(&app);
        launcher.helper = Helper::OnPath { path: "/usr/bin/cloudflared".to_string() };
        launcher.fetch_helper();
        // Nothing was started: a fetch would have set this, and a test must never reach the network.
        assert!(launcher.fetching.is_none());
        assert!(launcher.hint.text().contains("already here"), "{}", launcher.hint.text());
        assert!(launcher.hint.text().contains("path"), "{}", launcher.hint.text());
    }

    #[test]
    fn a_list_that_was_edited_by_hand_still_comes_out_in_one_piece() {
        let app = a_dir("corrupt");
        std::fs::write(app.join(LIST), "this is not json").unwrap();
        let launcher = launcher_with(&app);
        assert_eq!(launcher.rows().len(), 1, "a broken file should leave an empty list, not a broken window");

        // Duplicates collapse, and the newest wins.
        std::fs::write(
            app.join(LIST),
            r#"{"last":"b","opened":[{"path":"a","times":1,"at_ms":1},{"path":"a","times":2,"at_ms":9},{"path":"b","times":1,"at_ms":5}]}"#,
        )
        .unwrap();
        let history = read_history(&app);
        assert_eq!(history.opened.len(), 2, "{:?}", history.opened);
        assert_eq!(history.opened[0].at_ms, 9);
    }

    #[test]
    fn the_screen_fits_every_size_it_is_given() {
        let app = a_dir("sizes");
        let folder = app.join("a-folder-with-a-long-name-that-goes-on-and-on-and-on");
        std::fs::create_dir_all(&folder).unwrap();
        remember(&app, &folder, 10).unwrap();
        let launcher = launcher_with(&app);
        for (columns, rows) in [(64u16, 14u16), (80, 24), (132, 43), (200, 60)] {
            let size = Size::new(columns, rows);
            let frame = launcher.frame(size, 0);
            assert_eq!(frame.height(), rows as usize, "{}x{}", columns, rows);
            for row in 0..rows as usize {
                assert_eq!(
                    cells::width(frame.line(row)),
                    columns as usize,
                    "row {} is not the width of the window at {}x{}",
                    row,
                    columns,
                    rows
                );
            }
        }
        // The name box too, since it is a different shape of screen.
        let mut naming = launcher_with(&app);
        naming.key(Key::Character('n'));
        for character in "a name that is long enough to be cut off somewhere near the end".chars() {
            naming.key(Key::Character(character));
        }
        for (columns, rows) in [(64u16, 14u16), (200, 60)] {
            let frame = naming.frame(Size::new(columns, rows), 0);
            for row in 0..rows as usize {
                assert_eq!(cells::width(frame.line(row)), columns as usize);
            }
        }
    }
}
