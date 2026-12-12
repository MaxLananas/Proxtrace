//! Saying "somebody is at the door" without taking the window.
//!
//! The notes put this under privacy mode and notifications: when an agent asks to pair, a person who is looking at
//! something else should hear it rather than discover it ten minutes later. Two things happen, and neither is a
//! notification centre:
//!
//! - a beep, because it is the smallest sound Windows offers and it costs no dependency;
//! - a decision about whether the person is there at all, so the app does not beep at somebody who is already typing
//!   into the window they are looking at.
//!
//! "Is the person there" is `GetLastInputInfo`, which reports the last keyboard or mouse event anywhere on this
//! machine. That is the honest reading of it: input into any window counts as a person being present, and this app
//! cannot tell which window it was. A beep that is occasionally unnecessary is a better failure than a door nobody
//! heard.
//!
//! What this is not: a notification with a title, a toast, or a tray icon. Each of those is a thing to configure and
//! then to be annoyed by. And there is no switch for the sound yet either: one sound, made only when the machine has
//! been quiet, is the whole surface. Being able to turn it off is D-52's question (which events, and a person's
//! choice per event), and until that is answered a single switch here would be a switch that hides the only one.

/// How long the machine has to have been quiet before a beep is worth it. Ninety seconds: long enough that somebody
/// reading in another window gets told, short enough that somebody glancing away is not startled.
pub const QUIET_MS: u64 = 90_000;

/// Milliseconds since the last keyboard or mouse input anywhere on this machine, if the platform will say.
///
/// `None` means "do not know", which is treated as "someone is here" by [`worth_it`]: an unknown has never been a
/// reason to make a noise.
pub fn last_input_ms() -> Option<u64> {
    #[cfg(windows)]
    {
        crate::sys::last_input_ms()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Make a sound the person will notice, and say whether one was made.
///
/// `MessageBeep` with the warning sound rather than the default one, because the default is the same bell as an error
/// dialog and a person learns to ignore it.
pub fn beep() -> bool {
    #[cfg(windows)]
    {
        crate::sys::warning_beep()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Whether a beep is worth it now: only when the machine has been quiet for [`QUIET_MS`].
pub fn worth_it() -> bool {
    match last_input_ms() {
        Some(idle) => idle >= QUIET_MS,
        None => false,
    }
}

/// One call that does the whole thing: if the person seems to be away, beep, and report what happened in a sentence
/// the window can put on its own line.
pub fn tell() -> &'static str {
    if !worth_it() {
        return "nobody is away, so nothing was said out loud";
    }
    if beep() {
        "the machine was quiet, so it made a sound"
    } else {
        "the machine was quiet, but this system will not make that sound"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_idle_time_never_makes_a_noise() {
        // The rule that matters for a test that runs anywhere: no answer is not an excuse to beep.
        if last_input_ms().is_none() {
            assert!(!worth_it());
        }
    }

    #[test]
    fn the_quiet_threshold_is_a_long_pause_and_not_a_glance_away() {
        assert!(QUIET_MS >= 60_000, "a beep after a few seconds is a beep nobody keeps");
    }

    #[test]
    fn tell_always_answers_with_a_sentence_that_says_what_happened() {
        let said = tell();
        assert!(said.contains("sound") || said.contains("nothing"), "{}", said);
    }
}
