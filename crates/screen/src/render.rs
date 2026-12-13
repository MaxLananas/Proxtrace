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
    let body_height = rows.saturating_sub(body_top + 2);
    match view.tab {
        Tab::Session => session(&mut frame, view, shape, body_top, body_height, tick),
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

    // A line opened takes the bottom of the tab, because the list above it is the context for the line below it and
    // replacing the tab would mean losing the place somebody was reading. Six rows is the smallest pane that can say
    // anything, so on a window too short for that the key does nothing and the hint says why.
    let pane = if view.session_open && height >= 12 { Some((height * 2 / 5).max(6)) } else { None };
    let feed_height = match pane {
        Some(rows) => height.saturating_sub(rows),
        None => height,
    };

    let lines = view.feed.len();
    let shown = feed_height.min(lines);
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

    if let Some(rows) = pane {
        session_pane(frame, view, top + feed_height, rows, columns);
    }
}

/// One line of the session, opened: what the act was, when the window still remembers it.
///
/// The heading is not decoration. Everything in this pane is held in the window's memory and is gone when it closes,
/// while the record — the file the chain lives in — keeps a summary and nothing else. A person reading a parameter
/// needs to know which of those two they are looking at, or they will treat a remembered argument as evidence.
fn session_pane(frame: &mut Frame, view: &View, top: usize, rows: usize, columns: usize) {
    if rows == 0 {
        return;
    }
    let line = view.feed.get(view.selected);
    let heading = match line {
        Some(item) => format!("{} {} ", item.kind, item.detail),
        None => "nothing on this line ".to_string(),
    };
    let label = "as the window remembers it, not the record";
    let bar = "\u{2500}";
    let room = columns.saturating_sub(heading.chars().count() + label.chars().count() + 4);
    frame.set(
        top,
        &format!("{}{}{} {} {}{}", DIM, bar.repeat(2), heading, label, bar.repeat(room), RESET),
    );
    let mut row = top + 1;
    let end = top + rows;
    let facts = line.map(|item| item.facts.as_slice()).unwrap_or(&[]);
    if facts.is_empty() {
        if row < end {
            let said = if view.feed.is_empty() {
                "nothing has happened yet, so there is nothing to open."
            } else {
                "this act is not remembered: the parameters are held only while the window is open, and the record keeps a summary."
            };
            frame.set(row, &format!("{}{}{}", DIM, cells::fit(said, columns.saturating_sub(1)), RESET));
        }
        return;
    }
    let label_width = if columns < 60 { 11 } else { 14 };
    for (name, value) in facts {
        if row >= end {
            break;
        }
        let room = columns.saturating_sub(2 + label_width);
        frame.set(
            row,
            &format!("  {}{}{}{}", DIM, cells::pad(name, label_width), RESET, cells::fit(value, room)),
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
    body: fn(&mut Frame, &View, Breakpoint, usize, usize),
) {
    if height == 0 {
        return;
    }
    let rail = rail_width(shape);
    if rail == 0 || rail + 24 > frame.width() {
        let mut inner = Frame::new(frame.width(), height);
        heading(&mut inner, view, 0);
        if height > 2 {
            body(&mut inner, view, Breakpoint::Narrow, 2, height - 2);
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
    // The policy tab draws its own headings and opens with a verdict, so the line this would write — the active
    // section's name and its sentence — would be the third place on screen saying the same thing.
    if view.tab == Tab::Policy {
        body(&mut right, view, shape, 0, height);
    } else {
        heading(&mut right, view, 0);
        if height > 2 {
            body(&mut right, view, shape, 2, height - 2);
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
fn policy(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize, _tick: u64) {
    sectioned(frame, view, shape, top, height, policy_body);
}

fn policy_body(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize) {
    if height == 0 {
        return;
    }
    let columns = frame.width();
    let sections = view.sections();
    if sections.is_empty() {
        return;
    }

    // One page: the verdict, then all four sections one under the other.
    //
    // It used to be one section at a time, which meant a tab opened to answer "what may this agent do" showed five
    // rows in a body with room for twenty-eight and put the other three quarters of the answer behind a key nobody
    // had been told about. The rail is still the index and `[` / `]` still jump; what changed is that the page no
    // longer hides the rest of itself.
    let mut lines: Vec<(String, Option<usize>)> = Vec::new();
    for sentence in verdict(view) {
        lines.push((format!("{}{}{}", BOLD, cells::fit(&sentence, columns.saturating_sub(1)), RESET), None));
    }
    lines.push((String::new(), None));
    for (group, section) in sections.iter().enumerate() {
        lines.push((format!("{}{}{}", DIM, rule_with(&capitalised(&section.name).to_uppercase(), columns), RESET), None));
        if section.count == 0 {
            lines.push((format!("{}  {}{}", DIM, empty_words(group), RESET), None));
        }
        for at in 0..section.count {
            let index = section.first + at;
            lines.push((policy_line(view, shape, group, index, columns), Some(index)));
        }
        // The facts that belong under one section rather than to the tab. The absence of `env.get` is one of them:
        // two tools change nothing and never ask, and a list that silently leaves them out reads as a list that has
        // lost them.
        if group == 3 {
            if !view.lent_note.is_empty() {
                lines.push((format!("{}{}{}", DIM, cells::fit(&view.lent_note, columns.saturating_sub(1)), RESET), None));
            }
            if !view.modes.iter().any(|item| item.name == "env.get") {
                let note = "env.get is not here: the env row above decides it. sys.info and self never ask.";
                lines.push((format!("{}{}{}", DIM, cells::fit(note, columns.saturating_sub(1)), RESET), None));
            }
        }
        lines.push((String::new(), None));
    }

    // Enough of the page to hold the cursor, and no more: a policy that scrolls itself while somebody is reading it
    // is worse than one that says how much is left.
    let here = lines.iter().position(|(_, row)| *row == Some(view.selected)).unwrap_or(0);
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
            "\u{25be} {} more line{}. ] jumps to the next group, [ to the one before.",
            more,
            if more == 1 { "" } else { "s" }
        );
        frame.set(row - 1, &format!("{}{}{}", DIM, cells::fit(&said, columns.saturating_sub(1)), RESET));
    }
}

/// The whole policy in two sentences, built from the rows rather than written by hand.
///
/// A person opening this tab wants one thing before any of the detail: what can this agent do to my folder right now.
/// The sentence is derived, so it cannot drift away from the switches underneath it, and it counts the unasked tools
/// because those are the acts that happen while nobody is looking.
fn verdict(view: &View) -> Vec<String> {
    let allowed: Vec<String> = view.policy.iter().filter(|row| !row.restrictive).map(|row| row.cap.to_lowercase()).collect();
    // A capability row is allow or deny and nothing between, so anything not listed here is refused: the second half
    // of the sentence is a fact about the rows above it, not a figure of speech.
    let first = if allowed.is_empty() {
        "This agent may do nothing in this folder.".to_string()
    } else if allowed.len() == view.policy.len() {
        format!("This agent may {} here, and nothing is refused.", join_words(&allowed))
    } else {
        format!("This agent may {} here, and nothing else.", join_words(&allowed))
    };
    // "run" is what a mode row says for auto: the column is built from `Row::mark`, which spells the mode the way
    // the footer does rather than the way the settings file does.
    let unasked = view.modes.iter().filter(|row| row.mode == "run").count();
    let asking = view.modes.iter().filter(|row| row.mode == "ask").count();
    let refused = view.modes.iter().filter(|row| row.mode == "deny").count();
    let second = if view.modes.is_empty() {
        "No tool has said what it does without asking.".to_string()
    } else {
        // "1 wait for you" reads like a program that was not finished, so the verbs agree with their own counts.
        format!(
            "{} of {} tools {}, {} {}, {} {}.",
            unasked,
            view.modes.len(),
            if unasked == 1 { "runs without asking" } else { "run without asking" },
            asking,
            if asking == 1 { "waits for you" } else { "wait for you" },
            refused,
            if refused == 1 { "is refused" } else { "are refused" }
        )
    };
    vec![first, second]
}

/// Which colour a mode word is drawn in: a refusal is the thing a person needs to see, a question is next.
fn mode_colour(mode: &str) -> &'static str {
    match mode {
        "deny" => ACCENT,
        "ask" => BOLD,
        _ => DIM,
    }
}

/// "read", "read and write", "read, write and delete".
fn join_words(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} and {}", head.join(", "), last),
    }
}

/// A heading with a rule running to the right edge, so the page has four visible beginnings.
fn rule_with(name: &str, columns: usize) -> String {
    let room = columns.saturating_sub(name.chars().count() + 2);
    format!("{} {}", name, "\u{2500}".repeat(room))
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
/// The names are not self-explaining: `Lend` and `Env` mean nothing to somebody opening this tab for the first time,
/// and a decision with no clause beside it is a switch a person flips to see what happens.
const CAP_MEANS: [(&str, &str); 5] = [
    ("read", "reads a file it was given"),
    ("write", "replaces one whole, and makes new ones"),
    ("delete", "takes a file away. there is no undo"),
    ("lend", "reads one folder you lent it, and never writes"),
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
        // The rows underneath, when this is the tool somebody opened. They are indented under the name so the list
        // still reads as a list, and they are the only place the whole hash is ever written down.
        if view.expanded.as_deref() == Some(item.name.as_str()) {
            let label_width = if shape == Breakpoint::Narrow { 13 } else { 16 };
            for (label, value) in &item.detail {
                // A value with newlines in it is several lines of its own, each one under the same label column.
                for (at, line) in value.split('\n').enumerate() {
                    if row >= body_end {
                        break;
                    }
                    let room = columns.saturating_sub(4 + label_width);
                    let name = if at == 0 { label.as_str() } else { "" };
                    frame.compose(
                        row,
                        &[
                            ("    ", 4),
                            (&format!("{}{}{}", DIM, fit(name, label_width), RESET), label_width),
                            (&format!("{}{}{}", BOLD, fit(line, room), RESET), room),
                        ],
                    );
                    row += 1;
                }
            }
            if row < body_end {
                // A blank line after the detail, so the next tool is not read as part of this one.
                frame.set(row, "");
                row += 1;
            }
        }
    }
    if view.tool_rows.is_empty() && row < body_end {
        frame.set(row, &format!("{}No tools yet{}", DIM, RESET));
    }
    if !view.limits.is_empty() && limits_row > row {
        frame.set(limits_row, &format!("{}Limits: {}{}", DIM, view.limits, RESET));
    }
}

/// The settings tab, in four sections rather than one list of twelve unrelated switches.
fn settings(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize, _tick: u64) {
    sectioned(frame, view, shape, top, height, settings_body);
}

fn settings_body(frame: &mut Frame, view: &View, shape: Breakpoint, top: usize, height: usize) {
    if height == 0 {
        return;
    }
    let Some(section) = view.active_section() else { return };
    let (first, count) = view.section_rows(section);
    let columns = frame.width();
    let name_width = if shape == Breakpoint::Narrow { 12 } else { 16 };
    let note_width = if shape == Breakpoint::Wide { 28 } else { 0 };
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
            pieces.push((format!("{}{}{}", DIM, cells::fit(&item.note, note_width), RESET), note_width));
        }
        let borrowed: Vec<(&str, usize)> = pieces.iter().map(|(text, width)| (text.as_str(), *width)).collect();
        frame.compose(row, &borrowed);
        row += 1;
    }
    // Per section, the keys that change what is in it. One guide for all twelve switches listed keys that did nothing
    // on the row the person was looking at.
    let keys = match section {
        0 => "p privacy   m motion   s sound",
        1 => "a admission",
        2 => "h fetch a helper   e write a report",
        _ => "k type a key   x export   i import   r open the folder this program is in   U uninstall",
    };
    if row < end {
        frame.set(row, &format!("{}{}{}", DIM, keys, RESET));
    }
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
            Tab::Tools => "Enter open a row for its hash   A approve   X take off the list   R read the folder again   Q quit",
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
            detail: Vec::new(),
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
        assert!(all.contains("PATHS"), "the group has no heading of its own:\n{}", all);
        assert!(all.contains("This agent may"), "the verdict was not drawn:\n{}", all);
        assert!(all.contains("docs") && all.contains("src"), "{}", all);
        // The flags column says which of the two a path has, and the cursor is on the row it acts on.
        let docs_row = rows.iter().find(|row| row.contains("docs")).unwrap();
        assert!(docs_row.contains("R -"), "the read and write flags were not drawn: {:?}", docs_row);
        let src_row = rows.iter().find(|row| row.contains(" src")).unwrap();
        assert!(src_row.contains("\u{25b8}"), "the cursor was not on the selected path: {:?}", src_row);
        // Every section is on the page at once, which is the whole change: the row the cursor is on and the pattern
        // kept out three sections down are both visible without pressing anything.
        assert!(all.contains("secrets"), "a section other than the cursor's was not drawn:\n{}", all);
        assert!(all.contains("WHAT MAY BE DONE"), "the groups have no visible beginnings:\n{}", all);
        assert!(all.contains("KEPT OUT"), "the groups have no visible beginnings:\n{}", all);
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
        assert!(all.contains("UNASKED"), "the group has no heading of its own:\n{}", all);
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

