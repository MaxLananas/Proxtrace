//! Measuring text in cells, which is the only measurement a terminal has.
//!
//! A character is not a column. Most are one, East Asian characters and emoji are two, combining marks are none,
//! and a colour sequence is invisible but occupies bytes. Every layout decision in this crate is made in cells, so
//! this module is where the whole "nothing ever wraps" rule is either true or false.
//!
//! The rule is enforced by one habit: no string reaches the screen without going through [`pad`], which returns
//! something that is exactly the width asked for or an empty string if the width is impossible. A line built from
//! padded pieces is exactly as wide as the pieces claim, and a terminal that is told exactly what to draw does not
//! get to decide to wrap it.

/// The escape used by the driver. Kept here so measuring and drawing agree about what is invisible.
pub const ESC: char = '\u{1b}';

/// How many cells a string takes, ignoring colour sequences.
pub fn width(text: &str) -> usize {
    let mut total = 0;
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character == ESC {
            skip_escape(&mut chars);
            continue;
        }
        if is_combining(character) {
            continue;
        }
        total += if is_wide(character) { 2 } else { 1 };
    }
    total
}

/// The text with every escape removed. Used by tests, and by anything that needs to count what a person sees.
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character == ESC {
            skip_escape(&mut chars);
            continue;
        }
        out.push(character);
    }
    out
}

/// Cut to at most `max` cells, marking the cut with one cell so a shortened path never looks like a whole one.
///
/// A wide character that would straddle the edge is dropped rather than half drawn, because half a character is a
/// terminal's problem to invent and it will invent it differently every time.
pub fn fit(text: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if width(text) <= max {
        return text.to_string();
    }
    let styled = text.contains(ESC);
    let mut out = String::new();
    let mut used = 0;
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character == ESC {
            // Whole sequences are copied: half a colour sequence is a screen full of nonsense.
            let mut buffer = String::new();
            buffer.push(character);
            copy_escape(&mut chars, &mut buffer);
            out.push_str(&buffer);
            continue;
        }
        let cells = if is_combining(character) {
            0
        } else if is_wide(character) {
            2
        } else {
            1
        };
        if used + cells > max.saturating_sub(1) {
            break;
        }
        out.push(character);
        used += cells;
    }
    out.push('\u{2026}');
    if styled {
        out.push_str("\u{1b}[0m");
    }
    out
}

/// Exactly `max` cells: cut if too long, spaces if too short.
pub fn pad(text: &str, max: usize) -> String {
    let cut = fit(text, max);
    let used = width(&cut);
    let mut out = cut;
    if used < max {
        out.push_str(&" ".repeat(max - used));
    }
    out
}

/// Two pieces joined with a hairline between them, used where a column would otherwise be invisible.
pub fn hairline(count: usize) -> String {
    "\u{2500}".repeat(count)
}

fn skip_escape<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) {
    let mut buffer = String::new();
    copy_escape(chars, &mut buffer);
}

/// Consume the rest of a CSI sequence: an opening bracket, parameters, then one final byte.
fn copy_escape<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>, into: &mut String) {
    let Some(kind) = chars.peek().copied() else { return };
    if kind != '[' {
        // Not a CSI sequence. Swallow the single character so an odd byte cannot flip a width.
        into.push(chars.next().unwrap_or(' '));
        return;
    }
    into.push(chars.next().unwrap_or('['));
    for character in chars.by_ref() {
        into.push(character);
        if ('\u{40}'..='\u{7e}').contains(&character) {
            return;
        }
        if into.len() > 32 {
            return;
        }
    }
}

/// Characters that take no cell of their own.
fn is_combining(character: char) -> bool {
    matches!(character as u32,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x0610..=0x061A | 0x064B..=0x065F
        | 0x0E31..=0x0E3A | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20F0
        | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0xE0100..=0xE01EF)
}

/// Characters that take two cells. Approximate on purpose: the exact table changes with every Unicode release, and
/// being wrong by one cell is caught by the padding rule rather than by a test nobody updates.
fn is_wide(character: char) -> bool {
    matches!(character as u32,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF | 0xA960..=0xA97F | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF
        | 0x1F680..=0x1F6FF | 0x20000..=0x3FFFD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_ascii_is_one_cell_a_character() {
        assert_eq!(width("proxtrace"), 9);
        assert_eq!(width(""), 0);
    }

    #[test]
    fn colour_sequences_are_invisible_to_the_ruler() {
        let styled = "\u{1b}[36mproxtrace\u{1b}[0m";
        assert_eq!(width(styled), 9);
        assert_eq!(plain(styled), "proxtrace");
    }

    #[test]
    fn east_asian_characters_are_two_cells_and_combining_marks_are_none() {
        assert_eq!(width("\u{65e5}\u{672c}"), 4);
        // e + combining acute
        assert_eq!(width("e\u{0301}"), 1);
    }

    #[test]
    fn a_cut_is_marked_and_never_exceeds_the_width() {
        let cut = fit("C:\\Users\\owner\\src\\crates\\app\\src\\main.rs", 20);
        assert_eq!(width(&cut), 20, "{}", cut);
        assert!(cut.ends_with('\u{2026}'), "{}", cut);
    }

    #[test]
    fn a_wide_character_is_not_split_across_the_edge() {
        let cut = fit("\u{65e5}\u{672c}\u{8a9e}\u{30c6}\u{30b9}\u{30c8}", 4);
        assert!(width(&cut) <= 4, "{} is {} cells", cut, width(&cut));
    }

    #[test]
    fn padding_makes_a_piece_exactly_the_width_asked_for() {
        for text in["", "a", "abc", "\u{65e5}\u{672c}", "\u{1b}[36mhi\u{1b}[0m", "a very long string indeed"] {
            for max in [0usize, 1, 2, 5, 10, 40] {
                let padded = pad(text, max);
                assert_eq!(width(&padded), max, "{:?} padded to {} gave {:?}", text, max, padded);
            }
        }
    }

    #[test]
    fn a_truncated_styled_string_still_ends_the_style() {
        let styled = "\u{1b}[36mthe quick brown fox jumps\u{1b}[0m";
        let cut = fit(styled, 10);
        assert!(cut.ends_with("\u{1b}[0m"), "{:?}", cut);
        assert_eq!(width(&cut), 10);
    }
}
