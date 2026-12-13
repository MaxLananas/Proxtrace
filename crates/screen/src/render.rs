//! Turning a [`View`] into a [`Frame`], for a given size and a given tick.
//!
//! One accent, hairlines for structure, and fewer competing claims as the screen gets narrower. Nothing here
//! measures a terminal, waits for a key, or knows what time it is: given the same view, size and tick it produces
//! the same bytes, which is what makes the layout testable at all.

use crate::cells::{self, fit, width};
use crate::frame::Frame;
use crate::layout::{breakpoint, can_draw, Breakpoint, Size};
use crate::marquee;
use crate::view::{Tab, ToolState, View};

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
    // An ask with an explanation takes a second line above the keys, and that line comes out of the body rather than
    // out of the rule: a body whose last row is overwritten is a body that silently loses a line on the one screen
    // where somebody is being asked to say yes to something.
    let explained = view.ask.as_ref().map(|ask| ask.detail.is_some()).unwrap_or(false);
    let body_height = rows.saturating_sub(body_top + 2 + usize::from(explained));
    match view.tab {
        Tab::Session => session(&mut frame, view, shape, body_top, body_height, tick),
        Tab::Policy => policy(&mut frame, view, shape, body_top, body_height, tick),
        Tab::Tools => tools(&mut frame, view, shape, body_top, body_height),
        Tab::Settings => settings(&mut frame, view, shape, body_top, body_height, tick),
    }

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
        // Two lines when the agent explained itself, and the explanation above the command: a person reads top to
        // bottom, and "it says: this lists the build folder" is the frame the command is read in. The rule is what
        // gives way, because a rule is decoration and the claim about the command is not.
        match ask.detail_line() {
            Some(detail) => {
                footer_line(&mut frame, rows - 3, &format!("{}{}{}", DIM, fit(&detail, columns), RESET));
                footer_line(&mut frame, rows - 2, &line);
            }
            None => {
                frame.rule(rows - 2);
                footer_line(&mut frame, rows - 2, &line);
            }
        }
    } else if let Some(busy) = &view.busy {
        // Something with a length to it: a download. The same line as the ask, and for the same reason — it is not
        // finished, and the keys are not the point until it is. An ask outranks it, because an agent held is a person
        // who has to answer, while a download can wait for the frame.
        footer_line(&mut frame, rows - 2, &format!("{}{}{}", DIM, fit(busy, columns), RESET));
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
        let note = if view.session_note.is_empty() {
            String::new()
        } else {
            format!(" \u{00b7} {}", view.session_note)
        };
        frame.set(top, &format!("{}Session {}{}{}", DIM, view.session, note, RESET));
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

    // O-9 item 5: the opened line is described *under the line*, not at the bottom of the tab. The detail is inserted
    // into the list and the lines below it carry on underneath, so the act and its description are in one place and
    // the reader's eye does not travel from the last feed line to the foot of the frame. Rows come from scrolling the
    // list up rather than from clipping the detail.
    let open = view.session_open && height >= 12;
    let remembered = view.feed.get(view.selected).map(|item| item.facts.len()).unwrap_or(0);
    // A rule and at least one row under it, and never so many that the list has nothing left to sit on.
    let detail_rows = if open { (remembered + 2).min(height.saturating_sub(3)).max(2) } else { 0 };
    let list_height = height - detail_rows;

    let lines = view.feed.len();
    let shown = list_height.min(lines);
    let mut first = lines - shown;
    // The window has to hold the opened line and the room under it. A cursor above the window scrolls the list up to
    // itself; a cursor already inside it always fits, because `shown + detail_rows` is the height of the tab.
    if open && view.selected < first {
        first = view.selected;
    }
    let shown = list_height.min(lines.saturating_sub(first));

    let mut row = top;
    for index in first..first + shown {
        let item = &view.feed[index];
        let focused = view.selected == index;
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
        frame.compose(row, &borrowed);
        row += 1;
        if open && focused {
            let room = detail_rows.min(top + height - row);
            session_detail(frame, view, row, room, columns);
            row += room;
        }
    }

    if shown == 0 {
        frame.set(top, &format!("{}nothing has happened yet{}", DIM, RESET));
    }
}

/// The opened line's detail, drawn immediately under the line it belongs to.
///
/// The heading used to repeat the line's kind and detail, because the pane sat at the bottom of the tab with the whole
/// middle of the frame empty between it and the line. It now sits under the line, so the heading is the label and
/// nothing else. The label still matters: everything in here was held in the window's memory and is gone when it
/// closes, while the record keeps a summary and nothing more, and a person reading an argument has to know which of
/// the two they are looking at.
fn session_detail(frame: &mut Frame, view: &View, top: usize, rows: usize, columns: usize) {
    if rows == 0 {
        return;
    }
    let label = "as the window remembers it, not the record";
    let bar = "\u{2500}";
    let indent = "  ";
    let width = columns.saturating_sub(indent.len());
    let room = width.saturating_sub(label.chars().count() + 5);
    frame.set(top, &format!("{}{}{} {} {}{}", indent, DIM, bar.repeat(1), label, bar.repeat(room), RESET));
    let mut row = top + 1;
    let end = top + rows;
    let body = columns.saturating_sub(indent.len() + 2);
    let facts = view.feed.get(view.selected).map(|item| item.facts.as_slice()).unwrap_or(&[]);
    if facts.is_empty() {
        if row < end {
            let said = if view.feed.is_empty() {
                "nothing has happened yet, so there is nothing to open."
            } else {
                "this act is not remembered: the parameters are held only while the window is open, and the record keeps a summary."
            };
            frame.set(row, &format!("{}  {}{}{}", indent, DIM, cells::fit(said, body), RESET));
        }
        return;
    }
    let label_width = if columns < 60 { 11 } else { 14 };
    for (name, value) in facts {
        if row >= end {
            break;
        }
        let room = body.saturating_sub(label_width);
        frame.set(
            row,
            &format!("{}  {}{}{}{}", indent, DIM, cells::pad(name, label_width), RESET, cells::fit(value, room)),
        );
        row += 1;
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

/// How wide the rail of section names is. Zero when the window cannot afford one: at that width the section's name is
/// drawn as a heading over its rows instead, which is the same fact in one more row.
fn rail_width(shape: Breakpoint) -> usize {
    match shape {
        Breakpoint::Narrow => 0,
        Breakpoint::Tiny => 0,
        // Wide enough for the longest section name with the marker in front of it and the hairline after it, so no
        // name is ever cut to "Trust and to…" and no name has to be shortened to fit.
        Breakpoint::Standard => 20,
        Breakpoint::Wide => 24,
    }
}

/// A tab that is a collection of unrelated lists, drawn with its sections down the left and one section at a time in
/// the body. The rail is what makes the tab navigable: a person can see the four things this tab is about without
/// scrolling to the bottom of a list that mixes them.
fn sectioned(
    frame: &mut Frame,
    view: &View,
    shape: Breakpoint,
    top: usize,
    height: usize,
    body: fn(&mut Frame, &View, Breakpoint, usize, usize, u64),
    tick: u64,
) {
    if height == 0 {
        return;
    }
    let rail = rail_width(shape);
    if rail == 0 || rail + 24 > frame.width() {
        let mut inner = Frame::new(frame.width(), height);
        heading(&mut inner, view, 0);
        if height > 2 {
            body(&mut inner, view, Breakpoint::Narrow, 2, height - 2, tick);
        }
        for row in 0..height {
            frame.set(top + row, inner.line(row));
        }
        return;
    }
    let body_width = frame.width() - rail;
    let mut left = Frame::new(rail, height);
    let mut right = Frame::new(body_width, height);
    rail_column(&mut left, view, height);
    // 1.10.0: the policy tab draws one section at a time and no longer writes its own headings, so the heading line
    // — the section's name and the sentence about what it is for — is exactly what Settings has, and it is drawn.
    if view.tab == Tab::Policy && false {
        body(&mut right, view, shape, 0, height, tick);
    } else {
        heading(&mut right, view, 0);
        if height > 2 {
            body(&mut right, view, shape, 2, height - 2, tick);
        }
    }
    for row in 0..height {
        frame.set(top + row, &format!("{}{}", left.line(row), right.line(row)));
    }
}

/// The names of the sections stacked down the left, the one the cursor is in lit. Every line is exactly the rail's
/// width and ends with a reset, because the body is written straight after it on the same line.
fn rail_column(frame: &mut Frame, view: &View, height: usize) {
    let width = frame.width();
    let active = view.active_section();
    let sections = view.sections();
    let room = width.saturating_sub(2);
    // Every row of the rail is drawn, not just the ones with a name on them, and the name is padded rather than cut
    // short. That is what makes the rule a line down the side of the tab instead of a mark after each name: three
    // sections of different lengths used to leave three hairlines at three different columns, which reads as a
    // rendering fault and was one.
    for row in 0..height {
        let line = match sections.get(row) {
            Some(section) => {
                let here = active == Some(row);
                let marker = if here { "\u{25b8} " } else { "  " };
                // A section with nothing in it says so on the rail, because the keys step over it: a person should be
                // able to see that there is nothing kept out without walking to the place where nothing is.
                let text = match section.count {
                    0 => format!("{}{} (empty)", marker, capitalised(&section.name)),
                    _ => format!("{}{}", marker, capitalised(&section.name)),
                };
                format!(
                    "{}{}{}{}\u{2502}{}",
                    if here { BOLD } else { DIM },
                    cells::pad(&text, room),
                    RESET,
                    DIM,
                    RESET
                )
            }
            None => format!("{}{}\u{2502}{}", " ".repeat(room), DIM, RESET),
        };
        frame.set(row, &line);
    }
}

/// The name of the section being drawn, and what it is about, on the body's first line so the rail never has to be
/// read on its own.
fn heading(frame: &mut Frame, view: &View, row: usize) {
    let Some(index) = view.active_section() else { return };
    let sections = view.sections();
    let Some(section) = sections.get(index) else { return };
    let columns = frame.width();
    let name = capitalised(&section.name);
    if columns < 40 {
        frame.set(row, &format!("{}{}{}", BOLD, cells::fit(&name, columns), RESET));
        return;
    }
    let name_width = name.chars().count().min(columns / 2);
    frame.compose(
        row,
        &[
            (&format!("{}{}{}", BOLD, name, RESET), name_width + 1),
            (&format!("{}{}{}", DIM, cells::fit(&section.hint, columns.saturating_sub(name_width + 1)), RESET), columns.saturating_sub(name_width + 1)),
        ],
    );
}

/// The policy tab, in four sections: what an agent may do at all, the paths inside the folder that have their own read
/// and write, the patterns it is never shown, and what each tool does without asking.
///
/// All four were one list, and the list grew until the part a person came to change was four sections down and could
/// not be found. The cursor still walks all of them — up and down cross from one section into the next — because a
/// person editing a policy is often moving between them, and having to change mode to do it would be worse.
fn policy(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize, tick: u64) {
    sectioned(frame, view, shape, top, height, policy_body, tick);
}

fn policy_body(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize, _tick: u64) {
    if height == 0 {
        return;
    }
    let columns = frame.width();
    let sections = view.sections();
    let Some(group) = view.active_section() else { return };
    let Some(section) = sections.get(group) else { return };

    // One section at a time (O-13, 1.10.0).
    //
    // 1.8.6 put all four sections on one page under a grey rule each, because a tab that opened on five rows hid the
    // other three quarters of the answer. What has changed since is that the verdict that page existed to show is gone
    // (O-10 item 1) and the rail already names the four sections and marks which are empty — so the page was showing
    // everything to answer a question the rail answers, and putting three headings between a person and the row they
    // came to change. It is now the same shape as the Settings tab, which is the report that prompted it.
    let mut lines: Vec<(String, Option<usize>)> = Vec::new();
    let mut parked_at: Option<usize> = None;
    if section.count == 0 {
        // The cursor can be parked on this line, so it is drawn the way a row is: a marker in front, and the sentence
        // lit rather than grey. A heading with nothing under it and no marker would read as a fault.
        let parked = view.section_cursor == Some(group);
        let marker = if parked { "\u{25b8} " } else { "  " };
        let sentence = format!("{}{}", marker, empty_words(group));
        lines.push((
            format!("{}{}{}", if parked { ACCENT } else { DIM }, cells::fit(&sentence, columns.saturating_sub(1)), RESET),
            None,
        ));
        if parked {
            parked_at = Some(lines.len() - 1);
        }
    }
    for at in 0..section.count {
        let index = section.first + at;
        lines.push((policy_line(view, shape, group, index, columns), Some(index)));
    }
    // The facts that belong to one section rather than to the tab. The absence of `env.get` is one of them: two tools
    // change nothing and never ask, and a list that silently leaves them out reads as a list that has lost them.
    if group == 3 {
        // A line the loaded policy asked to have said: the file was rewritten and this is the reason. Rare, and worth a
        // line when it happens, because a settings file that changes itself in silence is not a thing a person should
        // have to notice by comparing.
        if !view.notice.is_empty() {
            lines.push((format!("{}{}{}", DIM, cells::fit(&view.notice, columns.saturating_sub(1)), RESET), None));
        }
        if !view.modes.iter().any(|item| item.name == "env.get") {
            let note = "env.get is not here: the env row above decides it. sys.info and self never ask.";
            lines.push((format!("{}{}{}", DIM, cells::fit(note, columns.saturating_sub(1)), RESET), None));
        }
    }

    // Enough of the page to hold the cursor, and no more: a policy that scrolls itself while somebody is reading it is
    // worse than one that says how much is left.
    let here = match parked_at {
        Some(at) => at,
        None => lines.iter().position(|(_, row)| *row == Some(view.selected)).unwrap_or(0),
    };
    let start = (here + 1).saturating_sub(height).min(lines.len().saturating_sub(height));
    let end = top + height;
    let mut row = top;
    let mut at = start;
    while row < end && at < lines.len() {
        frame.set(row, &lines[at].0);
        row += 1;
        at += 1;
    }
    if at < lines.len() && row > top {
        let more = lines.len() - at;
        let said = format!(
            "\u{25be} {} more line{}. Down scrolls, and ] is the next section.",
            more,
            if more == 1 { "" } else { "s" }
        );
        frame.set(row - 1, &format!("{}{}{}", DIM, cells::fit(&said, columns.saturating_sub(1)), RESET));
    }
}

/// Which colour a mode word is drawn in: a refusal is the thing a person needs to see, a question is next.
fn mode_colour(mode: &str) -> &'static str {
    match mode {
        "deny" => ACCENT,
        "ask" => BOLD,
        _ => DIM,
    }
}

fn empty_words(group: usize) -> &'static str {
    match group {
        1 => "no path has its own permission, so the rows above cover the whole folder",
        2 => "nothing is kept out. i adds a pattern, and the picker fills it in",
        _ => "no tool has said what it does without asking",
    }
}

/// One row of the page, drawn the way its own section draws it.
fn policy_line(view: &View, shape: Breakpoint, group: usize, index: usize, columns: usize) -> String {
    let focused = view.selected == index;
    let marker = if focused { "\u{25b8} " } else { "  " };
    match group {
        0 => {
            let Some(item) = view.policy.get(index) else { return String::new() };
            let cap_width = if shape == Breakpoint::Narrow { 8 } else { 12 };
            // The decision is two positions with the live one bracketed, not a word with a colour: it is a switch
            // with two settings, and it should look like one.
            let allow = if item.restrictive { format!("{} allow {}", DIM, RESET) } else { format!("{}[allow]{}", ACCENT, RESET) };
            let deny = if item.restrictive { format!("{}[deny]{}", ACCENT, RESET) } else { format!("{} deny {}", DIM, RESET) };
            let means = CAP_MEANS.iter().find(|(cap, _)| *cap == item.cap.to_lowercase()).map(|(_, means)| *means).unwrap_or("");
            let switch_width = 14;
            let means_width = columns.saturating_sub(2 + cap_width + switch_width);
            format!(
                "{}{}{}{}{}{}{}{}{}",
                marker,
                if focused { ACCENT } else { "" },
                cells::pad(&capitalised(&item.cap), cap_width),
                RESET,
                allow,
                deny,
                " ",
                DIM,
                format!("{}{}", cells::fit(means, means_width), RESET)
            )
        }
        1 => {
            let Some(grant) = view.grants.get(index - view.policy.len()) else { return String::new() };
            // A space, then the flags, so the two columns never touch and the row is exactly as wide as the body.
            let flags_width = if shape == Breakpoint::Narrow { 0 } else { 6 };
            let path_width = columns.saturating_sub(2 + flags_width);
            let flags = if flags_width > 0 { format!("{} {}", DIM, cells::pad(&grant.flags(), flags_width - 1)) } else { String::new() };
            format!(
                "{}{}{}{}{}",
                marker,
                if focused { ACCENT } else { "" },
                cells::pad(&grant.path, path_width),
                RESET,
                flags
            )
        }
        2 => {
            let at = index.saturating_sub(view.policy.len() + view.grants.len());
            let Some(pattern) = view.ignores.get(at) else { return String::new() };
            format!(
                "{}{}{}{}",
                marker,
                if focused { ACCENT } else { "" },
                cells::fit(pattern, columns.saturating_sub(3)),
                RESET
            )
        }
        _ => {
            let at = index.saturating_sub(view.policy.len() + view.grants.len() + view.ignores.len());
            let Some(item) = view.modes.get(at) else { return String::new() };
            let mode_width = if shape == Breakpoint::Narrow { 5 } else { 6 };
            let name_width = if shape == Breakpoint::Narrow { 14 } else { 18 };
            let name = item.name.clone();
            let name_cell = format!("{}{}{}", if focused { ACCENT } else { "" }, cells::pad(&name, name_width), RESET);
            let mode_cell = format!("{}{}{}", mode_colour(&item.mode), cells::pad(&item.mode, mode_width), RESET);
            let rest_width = columns.saturating_sub(2 + name_width + mode_width);
            format!("{}{}{}{}", marker, name_cell, mode_cell, format!("{}{}{}", DIM, cells::fit(&item.what, rest_width), RESET))
        }
    }
}

/// What each capability means, in the words the row needs beside it.
///
/// The names are not self-explaining: `Env` means nothing to somebody opening this tab for the first time,
/// and a decision with no clause beside it is a switch a person flips to see what happens.
const CAP_MEANS: [(&str, &str); 4] = [
    ("read", "reads a file it was given"),
    ("write", "replaces one whole, and makes new ones"),
    // 1.10.0: one row for both sizes of act. The count a folder delete needs is asked for by the call, not by a second
    // row — and the clause says so, because `delete` now covers more than it used to.
    ("delete", "takes a file away, or a folder and everything in it. there is no undo"),
    ("env", "reads twelve named variables, and no others"),
];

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
        // O-15 (1.10.0): the marker is drawn wherever the cursor is, builtin rows included. It used to require
        // `item.state.is_custom()`, which meant the cursor vanished on the half of the list that is builtins — a list
        // where `a` and `x` act on the row under the cursor, with a cursor that is nowhere to be seen.
        let focused = view.selected == index;
        let marker = if focused { "\u{25b8} " } else { "  " };
        // A row that is a decision to make is drawn in the warning colour; a row that works is not.
        let waiting = matches!(item.state, ToolState::NeedsApproval | ToolState::Changed | ToolState::NotATool);
        let state_width = name_width;
        let rest = columns.saturating_sub(2 + name_width + caps_width + state_width);
        let note = if item.note.is_empty() { item.state.as_str().to_string() } else { item.note.clone() };
        // O-10 item 3 lit only the cursor; O-15 (1.10.0) finished the job by un-dimming the rest. `DIM` reads as "this
        // row is disabled", which is a lie about nine programs that work: an ordinary name is drawn in the terminal's
        // own colour, and only the cursor is ACCENT — exactly how the Session feed has always done it.
        let mut pieces: Vec<(String, usize)> = vec![
            (marker.to_string(), 2),
            (format!("{}{}{}", if focused { ACCENT } else { "" }, item.name, RESET), name_width),
            (format!("{}{}{}", DIM, capitalised(&item.caps), RESET), caps_width),
            (format!("{}{}{}", DIM, fit(&note, rest), RESET), rest),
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

/// The settings tab, in four sections rather than one list of twelve unrelated switches.
fn settings(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize, tick: u64) {
    sectioned(frame, view, shape, top, height, settings_body, tick);
}

fn settings_body(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize, tick: u64) {
    if height == 0 {
        return;
    }
    let Some(section) = view.active_section() else { return };
    let (first, count) = view.section_rows(section);
    let columns = frame.width();
    let name_width = if shape == Breakpoint::Narrow { 12 } else { 16 };
    // O-10 items 6 and 7: the note is where a value explains itself, so it is drawn at every width with room for one,
    // and when it does not fit it slides instead of ending in an ellipsis. Two rows in the screenshot that prompted
    // this were cut in the middle of a word.
    let note_width = match shape {
        Breakpoint::Wide => 28,
        Breakpoint::Standard => 22,
        _ => 0,
    };
    let mut row = top;
    let end = top + height;
    for (index, item) in view.settings.iter().enumerate().skip(first).take(count) {
        if row >= end {
            return;
        }
        let focused = view.selected == index;
        let marker = if focused { "\u{25b8} " } else { "  " };
        let value_width = columns.saturating_sub(2 + name_width + note_width);
        let mut pieces: Vec<(String, usize)> = vec![
            (marker.to_string(), 2),
            (format!("{}{}{}", DIM, cells::fit(&item.name, name_width), RESET), name_width),
            (cells::fit(&item.value, value_width), value_width),
        ];
        if note_width > 0 {
            let note = marquee::slice(&item.note, note_width, tick, view.motion && focused);
            pieces.push((format!("{}{}{}", DIM, note, RESET), note_width));
        }
        let borrowed: Vec<(&str, usize)> = pieces.iter().map(|(text, width)| (text.as_str(), *width)).collect();
        frame.compose(row, &borrowed);
        row += 1;
    }
    // O-20: the per-section keys line used to sit here — `p privacy   m motion   s sound` — one row above a footer
    // that already names the same keys. Two guides stacked on each other, and the lower one was the one that stayed
    // right when the cursor moved. It is gone; the footer is the only place keys are named.
}

fn footer(frame: &mut Frame, view: &View, shape: Breakpoint, row: usize) {
    // The keys that do something *here*, because a guide that lists every key on every tab is a guide nobody reads.
    let hint = if !view.hint.is_empty() {
        view.hint.clone()
    } else if shape == Breakpoint::Narrow {
        "1-4 Tabs   Up Down   Q quit".to_string()
    } else {
        match view.tab {
            Tab::Session => "C copy the note   1-4 Tabs   Up Down move   Q quit",
            Tab::Policy => "[ ] section   Up Down row   A S D what a tool does   R W read and write   G I X add, keep out, remove   Q quit",
            // O-10 item 5: Enter no longer opens a row, so the guide says where the hash actually is — the one thing
            // the detail under a row used to be the only place for. `proxtrace tools` prints it in full.
            Tab::Tools => "A approve   X take off the list   R read the folder again   hashes are in proxtrace tools   Q quit",
            Tab::Settings => "[ ] section   P M S A switches   K key   H helper   X export   Q quit",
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
    use crate::view::{FeedLine, PolicyRow, SettingRow};

    fn sample() -> View {
        let mut view = View::default();
        view.workspace = "C:\\Users\\owner\\proxtrace-workspace".to_string();
        view.state = "admitted".to_string();
        view.address = Some("https://quiet-marble-otter.trycloudflare.com".to_string());
        view.feed = vec![
            FeedLine {
                at: "14:22:07".into(),
                kind: "fs.write".into(),
                detail: "src/main.rs 18 bytes".into(),
                facts: Vec::new(),
            },
            FeedLine { at: "14:22:09".into(), kind: "tool.call".into(), detail: "find TODO".into(), facts: Vec::new() },
        ];
        view.policy = vec![
            PolicyRow { cap: "read".into(), decision: "allow".into(), restrictive: false },
            PolicyRow { cap: "write".into(), decision: "allow".into(), restrictive: false },
            PolicyRow { cap: "delete".into(), decision: "deny".into(), restrictive: true },
        ];
        view.ignores = vec![".git".to_string(), "node_modules".to_string()];
        view.settings = vec![SettingRow {
            group: 0,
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
    fn a_label_is_capitalised_and_a_value_is_not_and_the_same_is_true_on_every_tab() {
        // The rule the whole window follows, in one place: a label somebody reads — a tab, a section, a column of
        // capabilities, a state — starts with a capital; a value, a tool name, a path and a sentence in the app's own
        // voice do not. It was not a rule before, which is why the same list had `On` beside `off` and `Read` beside
        // `read`.
        let mut view = sample();
        view.settings = vec![
            SettingRow { group: 0, name: "Privacy".into(), value: "redacted".into(), note: String::new() },
            SettingRow { group: 0, name: "Motion".into(), value: "on".into(), note: String::new() },
            SettingRow { group: 0, name: "Sound".into(), value: "off".into(), note: String::new() },
        ];
        view.tab = Tab::Settings;
        let rows: Vec<String> = {
            let frame = render(&view, Size::new(100, 30), 0);
            (0..30).map(|row| cells::plain(frame.line(row))).collect()
        };
        for (label, value) in [("Privacy", "redacted"), ("Motion", "on"), ("Sound", "off")] {
            let row = rows.iter().find(|row| row.contains(label)).unwrap_or_else(|| panic!("{} was not drawn", label));
            assert!(row.contains(value), "{} should read {}: {:?}", label, value, row);
            // The value is a value: it is not capitalised, and neither is any other value on the tab.
            assert!(!row.contains(" On ") && !row.contains(" Off "), "a value was capitalised: {:?}", row);
        }

        // A section name is a label, so it is capitalised, and the rail marks the one the cursor is in.
        let rail = rows.iter().find(|row| row.contains("The window")).expect("no rail").clone();
        assert!(rail.contains("\u{25b8}"), "the rail did not mark where the cursor is: {:?}", rail);
        assert!(rail.contains('\u{2502}'), "the rail did not draw its own edge: {:?}", rail);

        // The rail is one line down the side, not a mark after each name: the edge is at the same column on every body
        // row, including the ones below the last section, which had no edge at all until 1.8.5.
        let frame = render(&view, Size::new(100, 30), 0);
        // The body only: the last two rows are the rule and the key guide, which are not the rail's business.
        let body: Vec<String> = (4..28).map(|row| cells::plain(frame.line(row))).collect();
        // Counted in cells, not bytes: the marker is three bytes wide and one cell wide, so a byte offset would put
        // the same rule at two different columns depending on whether the section happened to be the active one.
        let columns: Vec<Option<usize>> = body
            .iter()
            .map(|row| row.chars().position(|c| c == '\u{2502}'))
            .collect();
        let first = columns[0].expect("the first body row has no rail");
        for (row, column) in body.iter().zip(columns.iter()) {
            assert_eq!(*column, Some(first), "the rail moved on {:?}", row);
        }
        for name in view.sections().iter().map(|section| section.name.clone()) {
            let mut letters = name.chars();
            let first = letters.next().unwrap();
            assert!(first.is_uppercase(), "the section {:?} is a label and was not capitalised", name);
        }

        // A tool name is a name an agent types, so it is never capitalised, and the capability beside it is a label.
        let mut view = sample();
        view.tab = Tab::Tools;
        view.tool_rows = vec![crate::view::ToolRow {
            name: "fs.write".into(),
            caps: "write".into(),
            note: "replace a file whole".into(),
            state: ToolState::Builtin,
        }];
        let frame = render(&view, Size::new(100, 30), 0);
        let all: String = (0..30).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(all.contains("fs.write"), "{}", all);
        assert!(!all.contains("Fs.write"), "a tool name was capitalised: {}", all);
        assert!(all.contains("Write"), "the capability column is a label and was not capitalised: {}", all);
    }

    /// Two tools are deliberately absent from the list, and the screen has to say so: an unexplained absence reads as
    /// a tool that was forgotten, which is how a person ends up asking why `env.get` is missing from a build that has it.
    #[test]
    fn the_unasked_list_says_which_tools_it_does_not_cover() {
        let mut view = sample();
        view.tab = Tab::Policy;
        view.modes = vec![crate::view::ModeRow {
            name: "fs.write".into(),
            mode: "ask".into(),
            what: "write a file".into(),
            changed: false,
        }];
        // The last section, so its body is the one drawn.
        view.selected = view.row_count() - 1;
        let frame = render(&view, Size::new(110, 30), 0);
        let all: String = (0..30).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(all.contains("env.get is not here"), "the absence was not explained:\n{}", all);
        assert!(all.contains("sys.info and self never ask"), "{}", all);

        // And when a build does put env.get on the list, the line goes away rather than contradicting it.
        view.modes.push(crate::view::ModeRow {
            name: "env.get".into(),
            mode: "ask".into(),
            what: "one of the machine's own settings".into(),
            changed: false,
        });
        let frame = render(&view, Size::new(110, 30), 0);
        let all: String = (0..30).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(!all.contains("env.get is not here"), "{}", all);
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
        // The cursor is on the second path, which is where `R` and `W` act, and which is also the section the body
        // shows: one section at a time is the whole design.
        view.selected = view.policy.len() + 1;
        let frame = render(&view, Size::new(100, 30), 0);
        let rows: Vec<String> = (0..30).map(|row| cells::plain(frame.line(row))).collect();
        let all = rows.join("\n");
        // The rail names every section, and the body is the one the cursor is in.
        assert!(all.contains("Paths"), "the rail did not name the sections:\n{}", all);
        assert!(all.contains("Kept out"), "the rail did not name the sections:\n{}", all);
        // O-13 (1.10.0): the page draws its own section and no other, so the heading is the one Settings has — the
        // name and the sentence about what it is for — and the other three sections are not on it.
        assert!(all.contains("one path in the folder, with its own read and write"), "no heading for the page:\n{}", all);
        assert!(!all.contains("read\u{2026}") && !all.contains("an agent may do at all"), "another section was drawn:\n{}", all);
        // O-10 item 1: the two-line verdict that used to open the page is gone. The rows under it are the answer, and
        // a summary of them was one more thing to read before the thing somebody came to change.
        assert!(!all.contains("This agent may"), "the verdict came back:\n{}", all);
        assert!(!all.contains("run without asking"), "the verdict came back:\n{}", all);
        assert!(all.contains("docs") && all.contains("src"), "{}", all);
        // The flags column says which of the two a path has, and the cursor is on the row it acts on.
        let docs_row = rows.iter().find(|row| row.contains("docs")).unwrap();
        assert!(docs_row.contains("R -"), "the read and write flags were not drawn: {:?}", docs_row);
        let src_row = rows.iter().find(|row| row.contains(" src")).unwrap();
        assert!(src_row.contains("\u{25b8}"), "the cursor was not on the selected path: {:?}", src_row);
        // The other three sections are pages now, so a pattern kept out is not on this one — that is the change, and
        // the rail is what says where it went.
        assert!(!all.contains("secrets"), "a section other than the cursor's was drawn:\n{}", all);
        assert!(!all.contains("WHAT MAY BE DONE"), "an uppercase rule heading came back:\n{}", all);
    }

    /// O-15 (1.10.0). The Tools tab is the Session tab's list, drawn the same way: an ordinary name in the terminal's
    /// own colour, the cursor's row in the accent colour, and the marker on whatever row the cursor is on — builtins
    /// included, because `a` and `x` act on that row.
    #[test]
    fn the_tools_tab_lights_only_the_cursor_and_marks_a_builtin_like_any_other_row() {
        let mut view = sample();
        view.tab = Tab::Tools;
        view.tool_rows = vec![
            crate::view::ToolRow { name: "fs.read".into(), caps: "read".into(), state: crate::view::ToolState::Builtin, note: "read a file".into() },
            crate::view::ToolRow { name: "fs.write".into(), caps: "write".into(), state: crate::view::ToolState::Builtin, note: "write a file".into() },
            crate::view::ToolRow { name: "cleanup".into(), caps: "write".into(), state: crate::view::ToolState::Ready, note: "a program".into() },
        ];
        // The cursor is on the first row, which is a builtin.
        view.selected = 0;
        let frame = render(&view, Size::new(110, 30), 0);
        let rows: Vec<String> = (0..30).map(|row| frame.line(row).to_string()).collect();
        let plain: Vec<String> = rows.iter().map(|row| cells::plain(row)).collect();
        let cursor_at = plain.iter().position(|row| row.contains("fs.read")).unwrap();
        assert!(plain[cursor_at].contains("\u{25b8}"), "a builtin row was not marked: {:?}", plain[cursor_at]);
        // Only the cursor's name is lit; every other name is drawn with no colour at all rather than dimmed.
        assert!(rows[cursor_at].contains(&format!("{}fs.read", ACCENT)), "the cursor is not in the accent colour");
        let other = plain.iter().position(|row| row.contains("fs.write")).unwrap();
        assert!(!rows[other].contains(&format!("{}fs.write", ACCENT)), "a row that is not the cursor was lit");
        assert!(!rows[other].contains(&format!("{}fs.write", DIM)), "a working row was dimmed: {:?}", rows[other]);
    }

    /// O-20. The Settings tab used to print a second key guide under its last row — `p privacy   m motion   s sound` —
    /// one row above the footer, which names the same keys. A body that draws its rows and then stops is the point:
    /// keys are named once, at the bottom, where they are always in the same place.

    #[test]
    fn the_settings_body_draws_its_rows_and_then_stops() {
        for section in 0..4 {
            let mut view = sample();
            view.tab = Tab::Settings;
            view.section_cursor = Some(section);
            let frame = render(&view, Size::new(120, 30), 0);
            let rows: Vec<String> = (0..30).map(|row| cells::plain(frame.line(row))).collect();
            for (at, row) in rows.iter().enumerate() {
                // The footer is the last row and the rule is two above it; everything between is rows of settings.
                if at < 4 || at >= 28 {
                    continue;
                }
                assert!(
                    !row.trim_start().starts_with("p privacy") && !row.trim_start().starts_with("a admission"),
                    "a second key guide on the settings body at section {section}: {:?}",
                    row
                );
            }
        }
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
        // The cursor is in the last section, which is the one that draws when it is there.
        view.selected = view.policy.len() + view.grants.len() + view.ignores.len() + 1;
        // Tall enough for the whole page: on a short terminal the last group is below the fold, and that is
        // answered by a line saying so rather than by drawing less than there is.
        let frame = render(&view, Size::new(100, 44), 0);
        let all: String = (0..44).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(all.contains("Unasked"), "the page has no heading:\n{}", all);
        assert!(all.contains("what each tool does without asking"), "the page has no sentence:\n{}", all);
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
        view.ask = Some(crate::view::AskRow {
            tool: "fs.write".into(),
            summary: "write docs/readme.md".into(),
            detail: None,
        });
        for tab in [Tab::Session, Tab::Policy, Tab::Tools, Tab::Settings] {
            view.tab = tab;
            let frame = render(&view, Size::new(100, 30), 0);
            let all: String = (0..30).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
            assert!(all.contains("fs.write wants to write docs/readme.md"), "tab {:?}:\n{}", tab, all);
            assert!(all.contains("y let it run"), "tab {:?}:\n{}", tab, all);
            assert!(all.contains("t refuse with a note"), "tab {:?}:\n{}", tab, all);
            assert_sound(&frame, Size::new(100, 30));
        }
    }

    /// A shell call carries the agent's own sentence, and the person sees both lines: the command, and what the agent
    /// claims it does. The claim is marked as the agent's, because the app has not checked it and cannot.
    #[test]
    fn an_explained_request_shows_the_command_and_the_sentence_about_it_without_eating_the_body() {
        let mut view = sample();
        view.ask = Some(crate::view::AskRow {
            tool: "pwsh".into(),
            summary: "run pwsh: Remove-Item -Recurse .\\build".into(),
            detail: Some("deletes the build output so the next test run starts clean".into()),
        });
        for tab in [Tab::Session, Tab::Policy, Tab::Tools, Tab::Settings] {
            view.tab = tab;
            let frame = render(&view, Size::new(140, 30), 0);
            let all: String = (0..30).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
            assert!(all.contains("pwsh wants to run pwsh: Remove-Item -Recurse .\\build"), "tab {:?}:\n{}", tab, all);
            assert!(
                all.contains("it says: deletes the build output so the next test run starts clean"),
                "the agent's sentence was not on the screen, tab {:?}:\n{}",
                tab,
                all
            );
            // The body gives up a row for it, so the two lines do not land on the last thing the person was reading.
            let first = cells::plain(frame.line(3));
            assert!(!first.contains("it says:"), "the sentence landed in the header: {}", first);
            assert_sound(&frame, Size::new(140, 30));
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
        view.tab = Tab::Session;
        view.selected = 0;
        view.feed[0].detail =
            "a detail long enough that it cannot fit inside the column at this size, so it has to move".to_string();
        let early = render(&view, Size::new(80, 24), 0);
        // Walked rather than picked, because a marquee is a cycle: a tick that happens to land in the dwell at each
        // end shows nothing moving, and a test that names one such tick would be a test of the arithmetic instead of
        // the rule.
        let mut moving: Vec<usize> = Vec::new();
        for tick in (10..400).step_by(10) {
            let later = render(&view, Size::new(80, 24), tick);
            for row in 0..early.height() {
                if early.line(row) != later.line(row) && !moving.contains(&row) {
                    moving.push(row);
                }
            }
        }
        assert_eq!(moving.len(), 1, "more than the focused row moves: {:?}", moving);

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
    fn an_empty_session_says_so_instead_of_drawing_nothing() {
        let mut view = View::default();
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

    /// Opening a line has to leave the list where it was — the line above is the context for the line below — and it
    /// has to say that what it is showing is remembered rather than recorded, because the two are different files and
    /// only one of them is evidence.
    #[test]
    fn a_session_line_opens_underneath_the_list_and_says_what_it_is_not() {
        let mut view = sample();
        view.tab = Tab::Session;
        view.feed = vec![FeedLine {
            at: "0:01".into(),
            kind: "tool.done".into(),
            detail: "find TODO".into(),
            facts: vec![
                ("Tool".to_string(), "find".to_string()),
                ("Arguments".to_string(), "{\"needle\":\"TODO\"}".to_string()),
            ],
        }];
        view.selected = 0;
        view.session_open = true;
        let frame = render(&view, Size::new(100, 30), 0);
        let all: String = (0..30).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(all.contains("as the window remembers it, not the record"), "the pane did not say what it is:\n{}", all);
        assert!(all.contains("Arguments") && all.contains("needle"), "the parameters were not drawn:\n{}", all);
        assert!(all.contains("find TODO"), "the list was replaced instead of shortened:\n{}", all);

        // An act the window has forgotten says so, rather than drawing an empty pane that reads as a fault.
        view.feed[0].facts.clear();
        let frame = render(&view, Size::new(100, 30), 0);
        let all: String = (0..30).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(all.contains("not remembered"), "an empty pane said nothing about why:\n{}", all);
    }

    /// O-9 item 5: the description sits immediately under the line it describes, and the list carries on underneath
    /// it, so the act and its detail are in one place instead of at opposite ends of the frame.
    #[test]
    fn an_opened_line_is_described_under_itself_and_the_list_carries_on_beneath() {
        let mut view = sample();
        view.tab = Tab::Session;
        view.feed = (0..6)
            .map(|i| FeedLine {
                at: "0:01".into(),
                kind: "write.done".into(),
                detail: format!("line-{}", i),
                facts: vec![("Path".to_string(), format!("p{}", i))],
            })
            .collect();
        view.selected = 1;
        view.session_open = true;
        let frame = render(&view, Size::new(100, 30), 0);
        let rows: Vec<String> = (0..30).map(|row| cells::plain(frame.line(row))).collect();
        let all = rows.join("\n");
        let line_row = rows.iter().position(|row| row.contains("line-1")).expect("the opened line");
        assert!(rows[line_row].contains('\u{25b8}'), "the cursor is not on it:\n{}", all);
        assert!(
            rows[line_row + 1].contains("as the window remembers it"),
            "the detail is not directly under its own line:\n{}",
            all
        );
        assert!(rows[line_row + 2].contains("p1"), "the fact is not under the rule:\n{}", all);
        let next = rows.iter().position(|row| row.contains("line-2")).expect("the next line");
        assert!(next > line_row + 2, "the list did not carry on beneath the detail:\n{}", all);
    }

    /// Closed, there is no pane and the list has the whole tab back.
    #[test]
    fn a_closed_line_leaves_the_whole_tab_to_the_list() {
        let mut view = sample();
        view.tab = Tab::Session;
        view.session_open = false;
        let frame = render(&view, Size::new(100, 30), 0);
        let all: String = (0..30).map(|row| cells::plain(frame.line(row))).collect::<Vec<_>>().join("\n");
        assert!(!all.contains("as the window remembers it"), "{}", all);
    }
}

