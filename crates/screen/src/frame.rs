//! A frame: what goes to the terminal this tick, decided before anything is written.
//!
//! A frame is a rectangle of text, every line exactly the same width in cells and every line present even when it
//! is blank. That is the whole contract, and it is what makes the driver boring: it moves the cursor home and
//! writes what it was given. The terminal never has to decide where a line ends, so it never wraps one.

use crate::cells;

pub struct Frame {
    width: usize,
    lines: Vec<String>,
}

impl Frame {
    pub fn new(width: usize, height: usize) -> Frame {
        Frame { width, lines: vec![" ".repeat(width); height] }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.lines.len()
    }

    /// Replace a whole line. Padded or cut to the frame width, so a caller cannot make a line too long by accident.
    pub fn set(&mut self, row: usize, text: &str) {
        if let Some(slot) = self.lines.get_mut(row) {
            *slot = cells::pad(text, self.width);
        }
    }

    /// A line made of pieces, each with the width it was given. The widths are the layout's decision, and this is
    /// where they become exact.
    pub fn compose(&mut self, row: usize, pieces: &[(&str, usize)]) {
        let mut line = String::new();
        let mut used = 0usize;
        for (text, width) in pieces {
            if used >= self.width {
                break;
            }
            let room = self.width - used;
            let take = (*width).min(room);
            line.push_str(&cells::pad(text, take));
            used += take;
        }
        if used < self.width {
            line.push_str(&" ".repeat(self.width - used));
        }
        if let Some(slot) = self.lines.get_mut(row) {
            *slot = line;
        }
    }

    pub fn rule(&mut self, row: usize) {
        if let Some(slot) = self.lines.get_mut(row) {
            *slot = cells::hairline(self.width);
        }
    }

    /// The whole frame as one string, ready to write after a cursor home.
    pub fn text(&self) -> String {
        self.lines.join("\r\n")
    }

    pub fn line(&self, row: usize) -> &str {
        self.lines.get(row).map(String::as_str).unwrap_or("")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_is_exactly_the_frame_width_even_when_it_was_given_nothing() {
        let mut frame = Frame::new(20, 3);
        frame.set(0, "short");
        frame.compose(1, &[("a", 5), ("b", 5)]);
        frame.rule(2);
        for row in 0..3 {
            assert_eq!(cells::width(frame.line(row)), 20, "row {} was {:?}", row, frame.line(row));
        }
    }

    #[test]
    fn pieces_wider_than_the_frame_are_cut_rather_than_pushed_off_the_end() {
        let mut frame = Frame::new(10, 1);
        frame.compose(0, &[("0123456789abcdef", 40)]);
        assert_eq!(cells::width(frame.line(0)), 10);
    }

    #[test]
    fn a_piece_that_does_not_fit_the_remaining_room_takes_what_is_left() {
        let mut frame = Frame::new(8, 1);
        frame.compose(0, &[("ab", 2), ("cdefghij", 10)]);
        assert_eq!(cells::width(frame.line(0)), 8);
        assert!(frame.line(0).starts_with("ab"));
    }
}
