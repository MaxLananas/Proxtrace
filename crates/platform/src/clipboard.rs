//! Putting the hand-over note where the person can paste it.
//!
//! When a session gets an address, somebody has to give that address — and the code, and the session id — to an agent.
//! The app already writes all of it on the screen, and asking a person to select text out of a terminal with a mouse
//! is a small indignity that also tends to select the wrong thing. So the window copies the note to the clipboard and
//! says so, and the person pastes.
//!
//! **This is the app doing something for the person in front of it, not a capability an agent has.** `clip.write` and
//! `clip.read` remain unbuilt and unanswered (D-119): an agent that can write the clipboard can replace what somebody
//! is about to paste, and an agent that can read it can read the password that was there for thirty seconds. The
//! distinction is not "who calls the function" but "who is the caller": here the caller is the human's own window, on
//! one event, with one fixed string that the person can read on the screen first.
//!
//! On anything that is not Windows this reports `false` and copies nothing. A window that claimed to have copied
//! something it did not would be worse than one that never tried: the note is on the screen either way.

/// Put text on the clipboard, and say whether it went.
pub fn set_text(text: &str) -> bool {
    #[cfg(windows)]
    {
        crate::sys::clipboard_set(text)
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the platform, asking is safe and the answer is a bool. The real check is a Windows test; this one
    /// exists so the call cannot start panicking on a machine without a clipboard.
    #[test]
    fn copying_answers_without_panicking() {
        let copied = set_text("proxtrace test");
        #[cfg(not(windows))]
        assert!(!copied, "a platform with no clipboard claimed to have copied something");
        #[cfg(windows)]
        let _ = copied;
    }
}
