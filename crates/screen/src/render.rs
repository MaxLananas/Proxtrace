//! Turning a [`View`] into a [`Frame`], for a given size and a given tick.
//!
//! One accent, hairlines for structure, and fewer competing claims as the screen gets narrower. Nothing here
//! measures a terminal, waits for a key, or knows what time it is: given the same view, size and tick it produces
//! the same bytes, which is what makes the layout testable at all.

use crate::cells::{fit, width};
use crate::frame::Frame;
use crate::layout::{breakpoint, can_draw, Breakpoint, Size};
use crate::marquee;
use crate::view::{RowState, Tab, ToolState, View};

const RESET: &str = "\u{1b}[0m";
const ACCENT: &str = "\u{1b}[36m";
const DIM: &str = "\u{1b}[2m";
const ACTIVE: &str = "\u{1b}[7m";
/// Bold, for the one line in the window that is a question rather than a fact.
const BOLD: &str = "\u{1b}[1m";

/// Draw.
pub fn render(view: &View, size: Size, tick: u64) -> Frame {
    if !can_draw(size) {
        return too_small(size);
    }
    let columns = size.columns as usize;
    let rows = size.rows as usize;
    let mut frame = Frame::new(columns, rows);
    let shape = breakpoint(size.columns);

    header(&mut frame, view, shape);
    frame.rule(1);
    tabs(&mut frame, view.tab, shape);
    frame.rule(3);

    // Four rows of chrome: header, two rules, tabs, and the footer at the bottom.
    let body_top = 4;
    let body_height = rows.saturating_sub(body_top + 2);
    match view.tab {
        Tab::Session => session(&mut frame, view, shape, body_top, body_height, tick),
        Tab::Journal => journal(&mut frame, view, shape, body_top, body_height, tick),
        Tab::Policy => policy(&mut frame, view, shape, body_top, body_height, tick),
        Tab::Tools => tools(&mut frame, view, shape, body_top, body_height),
        Tab::Settings => settings(&mut frame, view, shape, body_top, body_height, tick),
    }

    frame.rule(rows - 2);
    if let Some(ask) = &view.ask {
        // A held request gets the line above the keys, on whatever tab is open, because an agent that is stopped is
        // stopped no matter what the person happens to be reading.
        let line = format!(
            "{}{}{}   {}\u{25b8} y let it run   n refuse   t refuse with a note{}",
            BOLD,
            fit(&ask.line(), columns.saturating_sub(28)),
            RESET,
            ACCENT,
            RESET
        );
        footer_line(&mut frame, rows - 2, &line);
    }
    footer(&mut frame, view, shape, rows - 1);
    frame
}

/// One line of chrome where a rule would be, for the ask, which outranks the rule it replaces.
fn footer_line(frame: &mut Frame, row: usize, text: &str) {
    frame.set(row, text);
}

fn too_small(size: Size) -> Frame {
    let columns = size.columns as usize;
    let rows = size.rows.max(1) as usize;
    let mut frame = Frame::new(columns, rows);
    let lines = [
        "this window is too small to show a session",
        "it needs 64 cells across and 14 rows",
    ];
    let measured = format!("it has {} across and {} rows", size.columns, size.rows);
    let start = rows.saturating_sub(4) / 2;
    for (offset, text) in lines.iter().enumerate() {
        if start + offset < rows {
            frame.set(start + offset, &format!("{}{}{}", ACCENT, text, RESET));
        }
    }
    if start + 2 < rows {
        frame.set(start + 2, &format!("{}{}{}", DIM, measured, RESET));
    }
    frame
}

fn header(frame: &mut Frame, view: &View, shape: Breakpoint) {
    let name = format!("{}proxtrace{} ", ACCENT, RESET);
    let state = format!(" {} ", capitalised(&view.state));
    let state_width = 12;
    let room = frame.width();
    let mut pieces: Vec<(String, usize)> = Vec::new();
    pieces.push((name, 10));
    match shape {
        Breakpoint::Narrow => {
            pieces.push((view.workspace.clone(), room.saturating_sub(10 + state_width)));
            pieces.push((format!("{}{}{}", DIM, state, RESET), state_width));
        }
        _ => {
            let address = view.address.clone().unwrap_or_else(|| view.tunnel.clone());
            let address_width = if shape == Breakpoint::Wide { 46 } else { 34 };
            pieces.push((view.workspace.clone(), room.saturating_sub(10 + address_width + state_width)));
            pieces.push((format!("{}{}{}", DIM, address, RESET), address_width));
            pieces.push((format!("{}{}{}", ACCENT, state, RESET), state_width));
        }
    }
    let borrowed: Vec<(&str, usize)> = pieces.iter().map(|(text, width)| (text.as_str(), *width)).collect();
    frame.compose(0, &borrowed);
}

fn tabs(frame: &mut Frame, active: Tab, shape: Breakpoint) {
    let mut line = String::new();
    for tab in Tab::all() {
        let label = if shape == Breakpoint::Narrow { short(tab) } else { tab.title() };
        if tab == active {
            line.push_str(&format!("{}{} {} {}{}", ACTIVE, ACCENT, label, RESET, " "));
        } else {
            line.push_str(&format!("{} {} {}{}", "", label, " ", ""));
        }
    }
    frame.set(2, &line);
}

fn short(tab: Tab) -> &'static str {
    match tab {
        Tab::Session => "Sess",
        Tab::Journal => "Jour",
        Tab::Policy => "Poli",
        Tab::Tools => "Tool",
        Tab::Settings => "Sett",
    }
}

fn session(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize, tick: u64) {
    if height == 0 {
        return;
    }
    // The three things an agent needs, together, and only while somebody is actually asking: an address, a code and a
    // session id that are not being used are just three more lines to read past. The session id is shown all the time,
    // because it is the one fact a person may need before anything is happening at all.
    let mut top = top;
    let mut height = height;
    if !view.session.is_empty() {
        if height == 0 {
            return;
        }
        frame.set(top, &format!("{}Session {}{}", DIM, view.session, RESET));
        top += 1;
        height -= 1;
    }
    if let Some(code) = &view.code {
        if height < 4 {
            return;
        }
        let address = view.address.clone().unwrap_or_else(|| view.tunnel.clone());
        frame.set(top, &format!("{}hand this to the agent, all of it:{}", DIM, RESET));
        frame.set(top + 1, &format!("{}  Address {}{}", ACCENT, address, RESET));
        frame.set(top + 2, &format!("{}  Code    {}{}", ACCENT, code, RESET));
        frame.set(top + 3, &format!("{}  Session {}{}", ACCENT, view.session, RESET));
        top += 4;
        height -= 4;
    }
    if height == 0 {
        return;
    }
    let columns = frame.width();
    let (time_width, kind_width) = match shape {
        Breakpoint::Wide => (9, 22),
        Breakpoint::Standard => (9, 20),
        _ => (0, 13),
    };
    let detail_width = columns.saturating_sub(time_width + kind_width + 2);

    let lines = view.feed.len();
    let shown = height.min(lines);
    let first = lines - shown;
    for row in 0..shown {
        let item = &view.feed[first + row];
        let focused = view.selected == first + row;
        let detail = marquee::slice(&item.detail, detail_width.saturating_sub(1), tick, view.motion && focused);
        let marker = if focused { "\u{25b8} " } else { "  " };
        let mut pieces: Vec<(String, usize)> = Vec::new();
        pieces.push((marker.to_string(), 2));
        if time_width > 0 {
            pieces.push((format!("{}{}{}", DIM, item.at, RESET), time_width));
        }
        pieces.push((format!("{}{}{}", if focused { ACCENT } else { "" }, item.kind, RESET), kind_width));
        pieces.push((detail, detail_width));
        let borrowed: Vec<(&str, usize)> = pieces.iter().map(|(text, width)| (text.as_str(), *width)).collect();
        frame.compose(top + row, &borrowed);
    }

    if shown == 0 {
        frame.set(top, &format!("{}nothing has happened yet{}", DIM, RESET));
    }
}

fn journal(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize, tick: u64) {
    if height == 0 {
        return;
    }
    let columns = frame.width();
    let room_line = if view.journal_room.is_empty() {
        String::new()
    } else {
        format!("{}{}{}", DIM, view.journal_room, RESET)
    };
    frame.set(top, &room_line);

    let available = height.saturating_sub(1);
    let age_width = if shape == Breakpoint::Narrow { 6 } else { 8 };
    let size_width = if shape == Breakpoint::Narrow { 0 } else { 10 };
    let state_width = 10;
    let path_width = columns.saturating_sub(2 + size_width + age_width + state_width);

    let lines = view.journal.len();
    let shown = available.min(lines);
    // Newest first, because the thing a person is reaching for is almost always the last one.
    for row in 0..shown {
        let index = lines - 1 - row;
        let item = &view.journal[index];
        let focused = view.selected == index;
        let marker = if focused { "\u{25b8} " } else { "  " };
        let path = marquee::slice(&item.path, path_width.saturating_sub(1), tick, view.motion && focused);
        let size = match item.state {
            RowState::Live => item.size.clone(),
            RowState::Undone => "-".to_string(),
        };
        let mut pieces: Vec<(String, usize)> = vec![(marker.to_string(), 2)];
        pieces.push((format!("{}{}{}", if focused { ACCENT } else { "" }, path, RESET), path_width));
        if size_width > 0 {
            pieces.push((format!("{}{}{}", DIM, size, RESET), size_width));
        }
        pieces.push((format!("{}{}{}", DIM, item.age, RESET), age_width));
        let state = match item.state {
            RowState::Live => format!("{}{}{}", ACCENT, item.state.as_str(), RESET),
            RowState::Undone => format!("{}{}{}", DIM, item.state.as_str(), RESET),
        };
        pieces.push((state, state_width));
        let borrowed: Vec<(&str, usize)> = pieces.iter().map(|(text, width)| (text.as_str(), *width)).collect();
        frame.compose(top + 1 + row, &borrowed);
    }

    if shown == 0 {
        frame.set(top + 1, &format!("{}no writes yet, so there is nothing to take back{}", DIM, RESET));
    }
}

/// The first letter only. Labels and states read better capitalised — `Read` rather than `read`, `Ready` rather than
/// `ready` — and doing it here rather than at every place a label is built means the strings the command line prints,
/// the state names the wire uses and the words in the audit record all stay exactly as they are.
fn capitalised(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}

fn policy(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize, _tick: u64) {
    if height == 0 {
        return;
    }
    let columns = frame.width();
    let cap_width = if shape == Breakpoint::Narrow { 8 } else { 12 };
    let mut row = top;
    for (index, item) in view.policy.iter().enumerate() {
        if row >= top + height {
            return;
        }
        let focused = view.selected == index;
        let marker = if focused { "\u{25b8} " } else { "  " };
        let decision = if item.restrictive {
            format!("{}{}{}", DIM, capitalised(&item.decision), RESET)
        } else {
            format!("{}{}{}", ACCENT, capitalised(&item.decision), RESET)
        };
        frame.compose(
            row,
            &[(marker, 2), (&capitalised(&item.cap), cap_width), (&decision, columns.saturating_sub(2 + cap_width))],
        );
        row += 1;
    }

    // Paths inside the folder, each with its own read and write. This is the part of the policy that a person
    // actually changes while an agent is working, so it is a list you can put the cursor on rather than a sentence.
    let flags_width = if shape == Breakpoint::Narrow { 0 } else { 5 };
    let caps = view.policy.len();
    if !view.grants.is_empty() && row < top + height {
        frame.set(row, &format!("{}paths inside the folder{}", DIM, RESET));
        row += 1;
    }
    for (index, grant) in view.grants.iter().enumerate() {
        if row >= top + height {
            return;
        }
        let focused = view.selected == caps + index;
        let marker = if focused { "\u{25b8} " } else { "  " };
        let path_width = columns.saturating_sub(2 + flags_width);
        let path = format!("{}{}{}", if focused { ACCENT } else { "" }, fit(&grant.path, path_width), RESET);
        let flags = format!("{}{}{}", ACCENT, grant.flags(), RESET);
        let pieces: Vec<(&str, usize)> = vec![(marker, 2), (&path, path_width), (&flags, flags_width)];
        frame.compose(row, &pieces);
        row += 1;
    }

    let ignore_start = caps + view.grants.len();
    if !view.ignores.is_empty() && row < top + height {
        frame.set(row, &format!("{}kept out{}", DIM, RESET));
        row += 1;
    }
    for (index, pattern) in view.ignores.iter().enumerate() {
        if row >= top + height {
            return;
        }
        let focused = view.selected == ignore_start + index;
        let marker = if focused { "\u{25b8} " } else { "  " };
        frame.set(
            row,
            &format!(
                "{}{}{}{}",
                marker,
                if focused { ACCENT } else { "" },
                fit(pattern, columns.saturating_sub(3)),
                RESET
            ),
        );
        row += 1;
    }
    if view.ignores.is_empty() && row < top + height {
        frame.set(row, &format!("{}nothing is kept out{}", DIM, RESET));
        row += 1;
    }

    // What each tool does without being asked. The whole point of this list is that a person can see, in one place,
    // everything that could happen while they are not looking.
    let mode_start = ignore_start + view.ignores.len();
    if !view.modes.is_empty() && row < top + height {
        frame.set(row, &format!("{}what each tool does unasked{}", DIM, RESET));
        row += 1;
    }
    let mode_width = if shape == Breakpoint::Narrow { 5 } else { 6 };
    let name_width = if shape == Breakpoint::Narrow { 14 } else { 18 };
    for (index, item) in view.modes.iter().enumerate() {
        if row >= top + height {
            return;
        }
        let focused = view.selected == mode_start + index;
        let marker = if focused { "\u{25b8} " } else { "  " };
        // Not capitalised: this is a name an agent types, not a label. `Fs.write` would be a different tool.
        let name = item.name.clone();
        let coloured = match item.mode.as_str() {
            "deny" => format!("{}{}{}", ACCENT, item.mode, RESET),
            "ask" => format!("{}{}{}", BOLD, item.mode, RESET),
            _ => format!("{}{}{}", DIM, item.mode, RESET),
        };
        let name_cell = format!("{}{}{}", if focused { ACCENT } else { "" }, fit(&name, name_width), RESET);
        let rest_width = columns.saturating_sub(2 + name_width + mode_width);
        let rest = format!("{}{}{}", DIM, fit(&item.what, rest_width), RESET);
        let pieces: Vec<(&str, usize)> =
            vec![(marker, 2), (&name_cell, name_width), (&coloured, mode_width), (&rest, rest_width)];
        frame.compose(row, &pieces);
        row += 1;
    }

    if !view.folder_ignore_note.is_empty() && row < top + height {
        frame.set(row, &format!("{}{}{}", DIM, view.folder_ignore_note, RESET));
        row += 1;
    }
    if !view.lent_note.is_empty() && row < top + height {
        frame.set(row, &format!("{}{}{}", DIM, view.lent_note, RESET));
    }
}

/// The tools tab: what an agent can call, and what in the folder is waiting for a decision. Built-in tools first,
/// because they always work; then the programs, each with the state that decides whether it runs at all.
fn tools(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize) {
    if height == 0 {
        return;
    }
    let columns = frame.width();
    let name_width = if shape == Breakpoint::Narrow { 14 } else { 18 };
    let caps_width = if shape == Breakpoint::Narrow { 0 } else { 8 };
    // The ceiling every one of these runs under, at the bottom of the tab where it belongs to all of them rather than
    // to any one row. It is the machine's setting, so it says so.
    let limits_row = top + height.saturating_sub(1);
    let body_end = if view.limits.is_empty() { top + height } else { limits_row };
    let mut row = top;
    for (index, item) in view.tool_rows.iter().enumerate() {
        if row >= body_end {
            break;
        }
        let focused = view.selected == index && item.state.is_custom();
        let marker = if focused { "\u{25b8} " } else { "  " };
        // A row that is a decision to make is drawn in the warning colour; a row that works is not.
        let waiting = matches!(item.state, ToolState::NeedsApproval | ToolState::Changed | ToolState::NotATool);
        let state_width = name_width;
        let rest = columns.saturating_sub(2 + name_width + caps_width + state_width);
        let note = if item.note.is_empty() { item.state.as_str().to_string() } else { item.note.clone() };
        let mut pieces: Vec<(String, usize)> = vec![
            (marker.to_string(), 2),
            (format!("{}{}{}", if waiting { ACCENT } else { ACCENT }, item.name, RESET), name_width),
            (format!("{}{}{}", DIM, capitalised(&item.caps), RESET), caps_width),
            (format!("{}{}{}", if waiting { DIM } else { DIM }, fit(&note, rest), RESET), rest),
            (
                format!(
                    "{}{}{}",
                    if waiting { ACCENT } else { DIM },
                    fit(&capitalised(item.state.as_str()), state_width),
                    RESET
                ),
                state_width,
            ),
        ];
        pieces.retain(|(_, width)| *width > 0);
        let borrowed: Vec<(&str, usize)> = pieces.iter().map(|(text, width)| (text.as_str(), *width)).collect();
        frame.compose(row, &borrowed);
        row += 1;
    }
    if view.tool_rows.is_empty() && row < body_end {
        frame.set(row, &format!("{}No tools yet{}", DIM, RESET));
    }
    if !view.limits.is_empty() && limits_row > row {
        frame.set(limits_row, &format!("{}Limits: {}{}", DIM, view.limits, RESET));
    }
}

fn settings(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize, _tick: u64) {
    if height == 0 {
        return;
    }
    let columns = frame.width();
    let name_width = if shape == Breakpoint::Narrow { 12 } else { 20 };
    let note_width = if shape == Breakpoint::Wide { 30 } else { 0 };
    let mut row = top;
    for (index, item) in view.settings.iter().enumerate() {
        if row >= top + height {
            return;
        }
        let focused = view.selected == index;
        let marker = if focused { "\u{25b8} " } else { "  " };
        let value_width = columns.saturating_sub(2 + name_width + note_width);
        let mut pieces: Vec<(String, usize)> = vec![
            (marker.to_string(), 2),
            (format!("{}{}{}", DIM, item.name, RESET), name_width),
            (item.value.clone(), value_width),
        ];
        if note_width > 0 {
            pieces.push((format!("{}{}{}", DIM, item.note, RESET), note_width));
        }
        let borrowed: Vec<(&str, usize)> = pieces.iter().map(|(text, width)| (text.as_str(), *width)).collect();
        frame.compose(row, &borrowed);
        row += 1;
    }
}

fn footer(frame: &mut Frame, view: &View, shape: Breakpoint, row: usize) {
    // The keys that do something *here*, because a guide that lists every key on every tab is a guide nobody reads.
    let hint = if !view.hint.is_empty() {
        view.hint.clone()
    } else if shape == Breakpoint::Narrow {
        "1-5 Tabs   Up Down   U undo   Q quit".to_string()
    } else {
        match view.tab {
            Tab::Session => "C copy the note   1-5 Tabs   Up Down move   U take back the last write   Q quit",
            Tab::Journal => "Up Down move   U take back the last write   Q quit",
            Tab::Policy => "A S D run, ask or deny a tool   R W read and write of a path   G add path   I keep out   X remove   Q quit",
            Tab::Tools => "A approve   X take off the list   R read the folder again   Q quit",
            Tab::Settings => "P privacy   M motion   S sound   E report   H fetch a helper   K keys   Q quit",
        }
        .to_string()
    };
    frame.set(row, &format!("{}{}{}", DIM, hint, RESET));
}

/// How many body rows a tab gets at this size. Exposed for tests and for the app, which uses it to page.
pub fn body_height(size: Size) -> usize {
    (size.rows as usize).saturating_sub(6)
}

/// The width the current tab leaves for one row's text, so the app can tell whether something will be cut.
pub fn visible(text: &str, room: usize) -> String {
    fit(text, room)
}

#[allow(dead_code)]
fn cell_width(text: &str) -> usize {
    width(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cells;
    use crate::view::{FeedLine, JournalRow, PolicyRow, SettingRow};

    fn sample() -> View {
        let mut view = View::default();
        view.workspace = "C:\\Users\\owner\\proxtrace-workspace".to_string();
        view.state = "admitted".to_string();
        view.address = Some("https://quiet-marble-otter.trycloudflare.com".to_string());
        view.feed = vec![
            FeedLine { at: "14:22:07".into(), kind: "fs.write".into(), detail: "src/main.rs 18 bytes".into() },
            FeedLine { at: "14:22:09".into(), kind: "tool.call".into(), detail: "find TODO".into() },
        ];
        view.journal = vec![
            JournalRow { path: "src/main.rs".into(), state: RowState::Live, size: "18 B".into(), age: "2m".into() },
            JournalRow { path: "src/lib.rs".into(), state: RowState::Undone, size: "0 B".into(), age: "9m".into() },
        ];
        view.journal_room = "2 of 200 writes can be taken back".to_string();
        view.policy = vec![
            PolicyRow { cap: "read".into(), decision: "allow".into(), restrictive: false },
            PolicyRow { cap: "write".into(), decision: "allow".into(), restrictive: false },
            PolicyRow { cap: "delete".into(), decision: "deny".into(), restrictive: true },
        ];
        view.ignores = vec![".git".to_string(), "node_modules".to_string()];
        view.settings = vec![SettingRow {
            name: "privacy".into(),
            value: "redacted".into(),
            note: "secrets are replaced in the log".into(),
        }];
        view
    }

    fn assert_sound(frame: &Frame, size: Size) {
        assert_eq!(frame.height(), size.rows as usize);
        for row in 0..frame.height() {
            assert_eq!(
                cells::width(frame.line(row)),
                size.columns as usize,
                "row {} was {:?} ({} cells)",
                row,
                frame.line(row),
                cells::width(frame.line(row))
            );
        }
        // Nothing that can be seen is allowed to look like a newline, because one is a wrap by another name.
        for row in 0..frame.height() {
            assert!(!cells::plain(frame.line(row)).contains('\n'), "row {} contains a newline", row);
        }
    }

    #[test]
    fn the_policy_tab_shows_paths_with_their_own_read_and_write() {
        let mut view = sample();
        view.tab = Tab::Policy;
        view.grants = vec![
            crate::view::GrantRow { path: "docs".into(), read: true, write: false, note: String::new() },
            crate::view::GrantRow { path: "src".into(), read: true, write: true, note: String::new() },
        ];
        view.ignores = vec!["secrets".to_string()];
        // The cursor is on the second path, which is where `R` and `W` act.
        view.selected = view.policy.len() + 1;
        let frame = render(&view, Size::new(100, 30), 0);
        let rows: Vec<String> = (0..30).map(|row| cells::plain(frame.line(row))).collect();
        let all = rows.join("\n");
        assert!(all.contains("paths inside the folder"), "{}", all);
        assert!(all.contains("docs") && all.contains("src"), "{}", all);
        // The flags column says which of the two a path has, and the cursor is on the row it acts on.
        let docs_row = rows.iter().find(|row| row.contains("docs")).unwrap();
        assert!(docs_row.contains("R -"), "the read and write flags were not drawn: {:?}", docs_row);
        let src_row = rows.iter().find(|row| row.contains(" src")).unwrap();
        assert!(src_row.contains("\u{25b8}"), "the cursor was not on the selected path: {:?}", src_row);
        assert!(all.contains("kept out") && all.contains("secrets"), "{}", all);
    }

    #[test]
    fn the_tools_tab_says_what_a_tool_may_use() {
        let mut view = sample();
        view.tab = Tab::Tools;
        view.limits = "1 GiB a process, 2 GiB altogether, 50% of the processor, 32 processes, 30 s".to_string();
        let frame = render(&view, Size::new(120, 30), 0);
        let all = (0..30).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(all.contains("Limits: 1 GiB a process"), "the ceiling was not on the tools tab:\n{}", all);
        // And the row itself is never drawn on top of it: the line belongs to all of them.
        let rows: Vec<String> = (0..30).map(|row| cells::plain(frame.line(row))).collect();
        let limits_row = rows.iter().position(|row| row.contains("Limits:")).unwrap();
        assert!(rows[limits_row].trim_start().starts_with("Limits:"));
        assert_eq!(rows[limits_row].matches("fs.").count(), 0);
    }

    #[test]
    fn every_size_from_too_small_to_very_wide_produces_sound_frames_on_every_tab() {
        let sizes = [
            Size::new(20, 8),
            Size::new(63, 20),
            Size::new(64, 14),
            Size::new(87, 30),
            Size::new(88, 30),
            Size::new(109, 40),
            Size::new(110, 40),
            Size::new(200, 60),
        ];
        for size in sizes {
            for tab in Tab::all() {
                let mut view = sample();
                view.tab = tab;
                let frame = render(&view, size, 0);
                assert_sound(&frame, size);
            }
        }
    }

    #[test]
    fn the_policy_tab_shows_what_each_tool_does_unasked() {
        let mut view = sample();
        view.tab = Tab::Policy;
        view.modes = vec![
            crate::view::ModeRow { name: "fs.read".into(), mode: "run".into(), what: "read a file".into(), changed: false },
            crate::view::ModeRow { name: "fs.write".into(), mode: "ask".into(), what: "write a file".into(), changed: false },
            crate::view::ModeRow { name: "fs.delete".into(), mode: "deny".into(), what: "delete a file".into(), changed: true },
        ];
        let frame = render(&view, Size::new(100, 30), 0);
        let all: String = (0..30).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(all.contains("what each tool does unasked"), "{}", all);
        // The names are the names an agent types, so they are not capitalised.
        assert!(all.contains("fs.write"), "{}", all);
        assert!(!all.contains("Fs.write"), "{}", all);
        assert!(all.contains("write a file"), "{}", all);
        // The cursor is one list, so the mode rows are reachable from the same keys as everything else on this tab.
        assert_eq!(view.row_count(), view.policy.len() + view.grants.len() + view.ignores.len() + 3);
    }

    #[test]
    fn a_held_request_is_on_the_line_above_the_keys_on_every_tab() {
        let mut view = sample();
        view.ask = Some(crate::view::AskRow { tool: "fs.write".into(), summary: "write docs/readme.md".into() });
        for tab in [Tab::Session, Tab::Journal, Tab::Policy, Tab::Tools, Tab::Settings] {
            view.tab = tab;
            let frame = render(&view, Size::new(100, 30), 0);
            let all: String = (0..30).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
            assert!(all.contains("fs.write wants to write docs/readme.md"), "tab {:?}:\n{}", tab, all);
            assert!(all.contains("y let it run"), "tab {:?}:\n{}", tab, all);
            assert!(all.contains("t refuse with a note"), "tab {:?}:\n{}", tab, all);
            assert_sound(&frame, Size::new(100, 30));
        }
    }

    #[test]
    fn the_keys_under_the_policy_tab_name_the_ones_that_change_a_tool() {
        let mut view = sample();
        view.tab = Tab::Policy;
        view.hint = String::new();
        let frame = render(&view, Size::new(120, 30), 0);
        let footer = cells::plain(frame.line(29));
        assert!(footer.contains("A S D"), "{}", footer);
        assert!(footer.contains("Q quit"), "{}", footer);
    }

    #[test]
    fn a_screen_too_small_to_draw_says_what_it_needs_and_what_it_has() {
        let size = Size::new(40, 10);
        let frame = render(&sample(), size, 0);
        let all: String = (0..frame.height()).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(all.contains("too small"), "{}", all);
        assert!(all.contains("64"), "{}", all);
        assert!(all.contains("40 across"), "{}", all);
        assert_sound(&frame, size);
    }

    #[test]
    fn the_header_drops_facts_as_it_narrows_rather_than_squeezing_them() {
        let view = sample();
        let wide = cells::plain(render(&view, Size::new(120, 30), 0).line(0));
        let narrow = cells::plain(render(&view, Size::new(64, 30), 0).line(0));
        assert!(wide.contains("https://quiet-marble-otter"), "{}", wide);
        // The address is the first thing to go: a person who has a tunnel knows they have one.
        assert!(!narrow.contains("trycloudflare"), "{}", narrow);
        assert!(narrow.contains("proxtrace"), "{}", narrow);
        // Capitalised, because a state is a label and labels are read by people.
        assert!(narrow.contains("Admitted"), "{}", narrow);
    }

    #[test]
    fn the_focused_row_is_the_only_row_that_scrolls() {
        let mut view = sample();
        view.tab = Tab::Journal;
        view.journal[0].path = "a/very/long/path/that/cannot/fit/inside/the/column/at/this/size/main.rs".to_string();
        view.selected = 0;
        let early = render(&view, Size::new(80, 24), 0);
        let later = render(&view, Size::new(80, 24), 400);
        // Rows are drawn newest first, so the focused entry is the last one drawn.
        let row = 4 + 1 + 1;
        assert_ne!(early.line(row), later.line(row), "the focused row did not move");

        // With motion off, the same tick gives the same frame as tick zero.
        let mut still = view.clone();
        still.motion = false;
        assert_eq!(render(&still, Size::new(80, 24), 0).text(), render(&still, Size::new(80, 24), 400).text());
    }

    #[test]
    fn the_tab_bar_marks_exactly_one_tab() {
        let mut view = sample();
        view.tab = Tab::Policy;
        let frame = render(&view, Size::new(90, 24), 0);
        let line = frame.line(2).to_string();
        assert_eq!(line.matches(ACTIVE).count(), 1, "{:?}", line);
        assert!(cells::plain(&line).contains("Policy"));
    }

    #[test]
    fn an_empty_session_and_an_empty_journal_say_so_instead_of_drawing_nothing() {
        let mut view = View::default();
        view.tab = Tab::Journal;
        let frame = render(&view, Size::new(80, 24), 0);
        let all: String = (0..frame.height()).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(all.contains("nothing to take back"), "{}", all);
        view.tab = Tab::Session;
        let frame = render(&view, Size::new(80, 24), 0);
        let all: String = (0..frame.height()).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(all.contains("nothing has happened yet"), "{}", all);
    }

    #[test]
    fn a_hint_replaces_the_key_bar_when_there_is_something_to_say() {
        let mut view = sample();
        view.hint = "took back src/main.rs".to_string();
        let frame = render(&view, Size::new(80, 24), 0);
        let last = cells::plain(frame.line(frame.height() - 1));
        assert!(last.contains("took back src/main.rs"), "{}", last);
    }
}
