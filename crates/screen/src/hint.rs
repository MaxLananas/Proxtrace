//! The one line at the bottom of the window: a moment, not a mode.
//!
//! The line under the rule is where the keys live. When something happens it is replaced by a sentence — `the file was
//! taken back`, `that folder is not there any more` — and the replacement was, for a while, permanent: the guide never
//! came back, so a person who read one hint had to remember the keys. A hint now ages out and the guide returns, which
//! is what the line is for.
//!
//! Aged in ticks rather than seconds, because the driver calls once per tick and six seconds of frames is the same
//! six seconds by either clock. Both screens use this.
//!
//! # What may go on the line (O-20)
//!
//! Two things, and only two:
//!
//! 1. **What to type next.** A prompt while something is being typed is the only thing the next keystroke can be about.
//! 2. **Why the last key did nothing.** A refusal, a name that is not the word, a value that is not a fingerprint.
//!
//! Everything else is noise, and the noise was the fault: the program announcing what the screen already shows — a
//! switch that flipped, a grant that appeared in the list, a folder that was read again, a dialog that was cancelled, a
//! page that turned — reads like somebody talking to be reassuring, and it takes the keys away for six seconds at a
//! time to say something the person could see. Those say nothing now. The rule is not "use shorter sentences": it is
//! that a line which is only a report of the visible is a line that has nothing to say, however short.
//!
//! A sentence about a no-op is not a report, so it stays: pressing a key on a row that has no row under it, or a key
//! whose target is a built-in that cannot be approved, leaves the screen exactly as it was and must say why. Fragments,
//! lowercase, no trailing full stop — `not a switch`, `no rows in this section` — because a fragment is what this line
//! is: not a voice with opinions, a label.

use std::time::Duration;

/// How many ticks a hint stays for. Sixty at the driver's hundred milliseconds is six seconds: long enough to read a
/// sentence twice, short enough that the keys are never more than a glance away.
pub const HINT_TICKS: u64 = 60;

/// How often the driver ticks, which is what makes the count above a length of time.
pub fn tick_period() -> Duration {
    Duration::from_millis(100)
}

/// The state a hint needs: the text, what it was last tick, and how long it has been up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HintBox {
    text: String,
    seen: String,
    ticks: u64,
}

impl HintBox {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Put a sentence on the line. The same sentence again is not a new event and does not restart the count, which
    /// is what keeps a screen that repaints every tick from holding the line for ever.
    pub fn set(&mut self, text: impl Into<String>) {
        let text = text.into();
        if text != self.seen {
            self.seen = text.clone();
            self.ticks = 0;
        }
        self.text = text;
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.seen.clear();
        self.ticks = 0;
    }

    /// Count one tick. A hint that has said the same thing for [`HINT_TICKS`] ticks is taken away, so the keys come
    /// back. A hint that has just changed starts its count again: the same sentence twice in a row is one event, a
    /// new sentence is a new one.
    pub fn age(&mut self) {
        if self.text != self.seen {
            self.seen = self.text.clone();
            self.ticks = 0;
            return;
        }
        if self.text.is_empty() {
            return;
        }
        self.ticks += 1;
        if self.ticks >= HINT_TICKS {
            self.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hint_stays_for_a_while_and_then_the_keys_come_back() {
        let mut hint = HintBox::default();
        hint.set("took back src/main.rs");
        assert_eq!(hint.text(), "took back src/main.rs");
        for _ in 0..HINT_TICKS - 1 {
            hint.age();
            assert!(!hint.is_empty(), "the hint went away early");
        }
        hint.age();
        assert!(hint.is_empty(), "the hint never went away, so the key guide never came back");
    }

    #[test]
    fn saying_the_same_thing_again_does_not_keep_the_line_forever() {
        let mut hint = HintBox::default();
        hint.set("the folder is not there");
        for _ in 0..HINT_TICKS {
            hint.set("the folder is not there");
            hint.age();
        }
        assert!(hint.is_empty());
    }

    #[test]
    fn a_new_sentence_starts_the_count_again() {
        let mut hint = HintBox::default();
        hint.set("first");
        for _ in 0..HINT_TICKS - 1 {
            hint.age();
        }
        hint.set("second");
        hint.age();
        assert_eq!(hint.text(), "second");
        for _ in 0..HINT_TICKS - 1 {
            hint.age();
        }
        assert!(hint.is_empty());
    }

    /// O-20: the shape the line is allowed to take. Fragments, not sentences: no trailing full stop, and short enough
    /// to read in one glance on a narrow window.
    #[test]
    fn a_hint_is_a_fragment_and_not_a_paragraph() {
        for text in [
            "not a switch",
            "no rows in this section",
            "not the word; nothing deleted",
            "outside this workspace",
            "note copied; paste it to the agent",
        ] {
            assert!(!text.ends_with('.'), "a full sentence on the keys line: {text}");
            assert!(text.chars().count() <= 48, "too long for a glance: {text}");
        }
    }

    #[test]
    fn an_empty_hint_does_not_count() {
        let mut hint = HintBox::default();
        for _ in 0..HINT_TICKS * 2 {
            hint.age();
        }
        assert!(hint.is_empty());
    }
}
