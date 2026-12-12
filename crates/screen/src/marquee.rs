//! Text that is too long for its column, moved slowly enough to read.
//!
//! Four rules, and each of them exists because the obvious version of a marquee is worse than no marquee:
//!
//! - It waits. Nothing moves for a while after the row is chosen, so a person reading a short list is not punished.
//! - It pauses at both ends. The first and last characters get the same chance to be read as the middle ones.
//! - It goes back the way it came. A loop that jumps makes the eye chase a seam.
//! - It does not run at all when motion is turned off, and it only ever runs for one row: the focused one.
//!
//! All of it is a pure function of the tick, so it can be tested without a terminal and cannot drift.

/// Ticks a row is left alone after it becomes the focused one.
pub const DWELL: u64 = 20;

/// Ticks held at each end before turning round.
pub const PAUSE: u64 = 6;

/// Ticks per cell of movement.
pub const SPEED: u64 = 2;

/// Which cell of the text to start at, so that `window` cells are filled.
///
/// Returns zero whenever there is nothing to move, which is most of the time and the only case that has to be fast.
pub fn offset(text: usize, window: usize, tick: u64, motion: bool) -> usize {
    if !motion || window == 0 || text <= window {
        return 0;
    }
    let travel = text - window;
    let leg = travel as u64 * SPEED;
    let cycle = DWELL + leg + PAUSE + leg + PAUSE;
    let mut at = tick % cycle;
    if at < DWELL {
        return 0;
    }
    at -= DWELL;
    if at < leg {
        return (at / SPEED) as usize;
    }
    at -= leg;
    if at < PAUSE {
        return travel;
    }
    at -= PAUSE;
    if at < leg {
        return travel - (at / SPEED) as usize;
    }
    // The last pause is at the start, which is where the next cycle begins anyway.
    0
}

/// The part of `text` that fits in `window` cells, given the tick. Used by the renderer once and by tests often.
pub fn slice(text: &str, window: usize, tick: u64, motion: bool) -> String {
    let cells = crate::cells::width(text);
    let cut = offset(cells, window, tick, motion);
    if cut == 0 {
        return crate::cells::pad(text, window);
    }
    // A cell offset is not a byte offset, so the string is walked rather than sliced.
    let mut seen = 0usize;
    let mut out = String::new();
    for character in text.chars() {
        if seen >= cut {
            out.push(character);
        }
        seen += 1;
    }
    crate::cells::pad(&out, window)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_moves_when_everything_fits() {
        for tick in [0, 5, 100, 10_000] {
            assert_eq!(offset(10, 20, tick, true), 0);
            assert_eq!(offset(20, 20, tick, true), 0);
        }
    }

    #[test]
    fn nothing_moves_when_motion_is_off() {
        for tick in [0, 30, 300] {
            assert_eq!(offset(100, 10, tick, false), 0);
        }
    }

    #[test]
    fn it_waits_before_it_moves() {
        let travel = 30;
        assert_eq!(offset(travel + 10, 10, 0, true), 0);
        assert_eq!(offset(travel + 10, 10, DWELL - 1, true), 0);
        assert_eq!(offset(travel + 10, 10, DWELL + SPEED, true), 1);
    }

    #[test]
    fn it_reaches_the_end_and_holds_there() {
        let text = 40;
        let window = 10;
        let travel = text - window;
        let at_end = DWELL + travel as u64 * SPEED;
        assert_eq!(offset(text, window, at_end, true), travel);
        assert_eq!(offset(text, window, at_end + PAUSE - 1, true), travel);
    }

    #[test]
    fn it_comes_back_and_never_leaves_the_range() {
        let text = 30;
        let window = 10;
        let travel = text - window;
        for tick in 0..2000u64 {
            let at = offset(text, window, tick, true);
            assert!(at <= travel, "tick {} gave {}", tick, at);
        }
        let cycle = DWELL + 2 * travel as u64 * SPEED + 2 * PAUSE;
        assert_eq!(offset(text, window, 0, true), offset(text, window, cycle, true));
    }

    #[test]
    fn the_slice_is_always_the_window_width() {
        for tick in [0u64, 25, 60, 200] {
            let shown = slice("C:\\Users\\owner\\src\\crates\\app\\src\\main.rs", 12, tick, true);
            assert_eq!(crate::cells::width(&shown), 12, "tick {} gave {:?}", tick, shown);
        }
    }
}
