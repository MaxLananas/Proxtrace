//! Four breakpoints, and the one size below which there is nothing honest to draw.
//!
//! The breakpoints are about what fits, not about device names. A terminal 110 cells wide can hold a header with
//! five facts in it. At 88 one fact has to go. At 64 the right-hand column is gone and the left one keeps the
//! name. Below 64 there are not enough cells to say anything true, so the screen says exactly that instead of
//! drawing a squeezed version of itself and letting the terminal wrap it.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
}

impl Size {
    pub fn new(columns: u16, rows: u16) -> Self {
        Size { columns, rows }
    }
}

/// The narrowest and shortest a screen may be before it is replaced by a message.
pub const MIN_COLUMNS: u16 = 64;
pub const MIN_ROWS: u16 = 14;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Breakpoint {
    /// Nothing is drawn but the size message.
    Tiny,
    /// One column. Facts beside each other become facts above each other, or leave.
    Narrow,
    /// The default. Everything needed to run a session is visible.
    Standard,
    /// Room for the things that are nice to know.
    Wide,
}

pub fn breakpoint(columns: u16) -> Breakpoint {
    if columns < MIN_COLUMNS {
        Breakpoint::Tiny
    } else if columns < 88 {
        Breakpoint::Narrow
    } else if columns < 110 {
        Breakpoint::Standard
    } else {
        Breakpoint::Wide
    }
}

/// Whether a screen of this size can hold a real frame.
pub fn can_draw(size: Size) -> bool {
    size.columns >= MIN_COLUMNS && size.rows >= MIN_ROWS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_breakpoint_starts_where_the_last_one_stops() {
        assert_eq!(breakpoint(0), Breakpoint::Tiny);
        assert_eq!(breakpoint(MIN_COLUMNS - 1), Breakpoint::Tiny);
        assert_eq!(breakpoint(MIN_COLUMNS), Breakpoint::Narrow);
        assert_eq!(breakpoint(87), Breakpoint::Narrow);
        assert_eq!(breakpoint(88), Breakpoint::Standard);
        assert_eq!(breakpoint(109), Breakpoint::Standard);
        assert_eq!(breakpoint(110), Breakpoint::Wide);
        assert_eq!(breakpoint(400), Breakpoint::Wide);
    }

    #[test]
    fn a_screen_that_is_too_small_is_not_drawable_and_says_so_with_the_same_numbers() {
        assert!(!can_draw(Size::new(63, 40)));
        assert!(!can_draw(Size::new(80, 13)));
        assert!(can_draw(Size::new(64, 14)));
        assert!(can_draw(Size::new(200, 60)));
    }
}
