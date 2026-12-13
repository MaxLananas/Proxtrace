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

/// A bar of `width` cells for a proportion that is between nothing and done, with the percentage beside it.
///
/// Two things this is for: a download with a size the server promised, and a download without one — Cloudflare's
/// release is fetched from a redirect chain that does not always say how heavy the file is, and a bar that reads
/// `37%` when nobody knows the denominator is a lie. So a total that is missing draws a bar that fills by a tenth and
/// says the bytes instead of a percentage.
///
/// The bar is drawn in full blocks with a half block at the moving edge, because a bar that jumps a whole cell at a
/// time looks like it is stuttering when it is working perfectly.
pub fn bar(got: u64, total: Option<u64>, width: usize) -> String {
    let width = width.max(4);
    match total.filter(|total| *total > 0) {
        Some(total) => {
            let share = (got as f64 / total as f64).clamp(0.0, 1.0);
            let cells = share * width as f64;
            let full = cells.floor() as usize;
            let mut out = String::new();
            for cell in 0..width {
                if cell < full {
                    out.push('\u{2588}');
                } else if cell == full && cells - full as f64 >= 0.5 {
                    out.push('\u{258c}');
                } else {
                    out.push('\u{2591}');
                }
            }
            format!("{} {:>3}%", out, (share * 100.0).round() as u64)
        }
        None => format!("{} {:>6}", "\u{2591}".repeat(width), humans(got)),
    }
}

/// Bytes as a person reads them: `512 B`, `48 KB`, `55 MB`. One decimal only where it helps, because `55.3 MB` is
/// what a download dialogue says and `55.28 MB` is what a log says.
pub fn humans(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        return format!("{} {}", bytes, UNITS[0]);
    }
    // One decimal where it says something, none where it does not: `55 MB` and `56.3 KB`, never `55.0 MB`.
    let shown = if value >= 100.0 { format!("{:.0}", value) } else { format!("{:.1}", value) };
    format!("{} {}", shown.trim_end_matches(".0"), UNITS[unit])
}

#[cfg(test)]
mod bar_tests {
    use super::*;

    /// O-23. The two halves of a bar that has to be honest: a promised size gives a percentage, and no promised size
    /// gives bytes and an empty bar rather than a made-up denominator.
    #[test]
    fn a_bar_counts_cells_when_it_knows_the_size_and_bytes_when_it_does_not() {
        let half = bar(55, Some(110), 10);
        assert!(half.ends_with(" 50%"), "{}", half);
        assert_eq!(half.chars().filter(|c| *c == '\u{2588}').count(), 5, "{}", half);

        let done = bar(110, Some(110), 10);
        assert!(done.ends_with("100%"), "{}", done);
        assert_eq!(done.chars().filter(|c| *c == '\u{2588}').count(), 10, "{}", done);

        // A server that never said how heavy the file is gets no percentage at all: 41 MB of an unknown total is not
        // 41% of anything.
        let unknown = bar(41 * 1024 * 1024, None, 10);
        assert!(!unknown.contains('%'), "{}", unknown);
        assert!(unknown.contains("41 MB"), "{}", unknown);
        assert_eq!(unknown.chars().filter(|c| *c == '\u{2591}').count(), 10, "{}", unknown);
    }

    /// A download that reports more than the server promised must not overflow the bar or the percentage.
    #[test]
    fn a_bar_does_not_run_past_its_own_end() {
        let over = bar(200, Some(110), 8);
        assert!(over.ends_with("100%"), "{}", over);
        assert_eq!(over.chars().filter(|c| *c == '\u{2588}').count(), 8, "{}", over);
        // And a zero-length file is a division by nothing, so it is treated as "no size promised".
        assert!(!bar(0, Some(0), 8).contains('%'));
    }

    #[test]
    fn sizes_are_the_ones_a_download_dialogue_uses() {
        assert_eq!(humans(512), "512 B");
        assert_eq!(humans(1536), "1.5 KB");
        assert_eq!(humans(57_671_680), "55 MB");
        assert_eq!(humans(57_671_680 / 1000), "56.3 KB");
    }
}
