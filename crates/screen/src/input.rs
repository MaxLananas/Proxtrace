//! Terminal key decoding, independent of terminal I/O and platform dependencies.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Character(char),
    Enter,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Tab,
    BackTab,
    Backspace,
    /// Ctrl-C. Handled as a key so the terminal can be put back before the process ends.
    Interrupt,
    /// Ctrl-X: emergency revocation, even inside an approval or text prompt.
    Emergency,
    /// Ctrl-R: revoke extended execution without ending the workspace session.
    RevokeHost,
}

/// Translate the bytes a terminal sends into keys.
///
/// Only the sequences this app uses are understood, and everything else is ignored rather than guessed at. A key
/// the app has no use for should do nothing, and doing nothing is the safe reading of an unknown escape.
pub fn parse(bytes: &[u8]) -> Vec<Key> {
    let mut keys = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        match byte {
            0x12 => { keys.push(Key::RevokeHost); at += 1; }
            0x18 => { keys.push(Key::Emergency); at += 1; }
            0x03 => {
                keys.push(Key::Interrupt);
                at += 1;
            }
            b'\r' | b'\n' => {
                keys.push(Key::Enter);
                at += 1;
            }
            b'\t' => {
                keys.push(Key::Tab);
                at += 1;
            }
            0x7f | 0x08 => {
                keys.push(Key::Backspace);
                at += 1;
            }
            0x1b => {
                if at + 2 < bytes.len() && bytes[at + 1] == b'[' {
                    // A sequence runs to its final byte, and the whole of it is consumed even when the app has no
                    // use for it. Stopping early would leave the tail to be read as typing.
                    let mut end = at + 2;
                    while end < bytes.len() && !(0x40..=0x7e).contains(&bytes[end]) {
                        end += 1;
                    }
                    match bytes.get(at + 2) {
                        Some(b'A') => keys.push(Key::Up),
                        Some(b'B') => keys.push(Key::Down),
                        Some(b'C') => keys.push(Key::Right),
                        Some(b'D') => keys.push(Key::Left),
                        Some(b'Z') => keys.push(Key::BackTab),
                        _ => {}
                    }
                    at = end.min(bytes.len() - 1) + 1;
                } else {
                    keys.push(Key::Escape);
                    at += 1;
                }
            }
            0x20..=0x7e => {
                keys.push(Key::Character(byte as char));
                at += 1;
            }
            _ => {
                // Consume one malformed byte, never the valid text following it.
                let count = match byte {
                    0xc2..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf4 => 4,
                    _ => { at += 1; continue; }
                };
                let end = (at + count).min(bytes.len());
                match std::str::from_utf8(&bytes[at..end]) {
                    Ok(text) => {
                        if let Some(character) = text.chars().next() {
                            if !character.is_control() { keys.push(Key::Character(character)); }
                        }
                        at = end;
                    }
                    Err(_) => at += 1,
                }
            }
        }
    }
    keys
}

/// Keep a UTF-8 code point intact when a terminal read splits its bytes.
#[derive(Default)]
pub(crate) struct Decoder { pending: Vec<u8> }
impl Decoder {
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<Key> {
        // Safety controls must not be swallowed by an incomplete UTF-8 or CSI
        // sequence. Discard the rest of that input batch, not the stop request.
        for (byte, key) in [(0x18, Key::Emergency), (0x12, Key::RevokeHost), (0x03, Key::Interrupt)] {
            if bytes.contains(&byte) { self.pending.clear(); return vec![key]; }
        }
        self.pending.extend_from_slice(bytes);
        // Find an incomplete trailing code point even after an invalid byte.
        // from_utf8 stops at the *first* error; treating that error as the end
        // of the check used to discard a subsequent split accented character.
        let mut scan = 0;
        let mut end = self.pending.len();
        while scan < self.pending.len() {
            match std::str::from_utf8(&self.pending[scan..]) {
                Ok(_) => break,
                Err(error) => match error.error_len() {
                    Some(length) => scan += error.valid_up_to() + length,
                    None => { end = scan + error.valid_up_to(); break; }
                }
            }
        }
        // Escape and CSI sequences can also straddle terminal reads. A lone Escape
        // is dispatched on the next idle tick rather than confused with an arrow.
        if let Some(start) = self.pending[..end].iter().rposition(|b| *b == 0x1b) {
            let tail = &self.pending[start..end];
            if tail.len() == 1 || (tail.get(1) == Some(&b'[')
                && !tail[2..].iter().any(|b| (0x40..=0x7e).contains(b))) {
                end = start;
            }
        }
        let keys = parse(&self.pending[..end]);
        self.pending.drain(..end);
        keys
    }
    pub(crate) fn idle(&mut self) -> Vec<Key> {
        if self.pending == [0x1b] {
            self.pending.clear();
            vec![Key::Escape]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_controls_are_one_key_each() {
        assert_eq!(parse(b"u"), vec![Key::Character('u')]);
        assert_eq!(parse(b"q\t\r"), vec![Key::Character('q'), Key::Tab, Key::Enter]);
        assert_eq!(parse(&[0x03]), vec![Key::Interrupt]);
        assert_eq!(parse(&[0x18]), vec![Key::Emergency]);
    }

    #[test]
    fn arrows_are_read_as_arrows_and_unknown_sequences_are_ignored() {
        assert_eq!(parse("\u{1b}[A".as_bytes()), vec![Key::Up]);
        assert_eq!(parse("\u{1b}[B".as_bytes()), vec![Key::Down]);
        assert_eq!(parse("\u{1b}[Z".as_bytes()), vec![Key::BackTab]);
        // A sequence the app has no use for does nothing at all, rather than becoming four stray characters.
        assert_eq!(parse("\u{1b}[5~".as_bytes()), vec![]);
    }

    #[test]
    fn a_lone_escape_is_the_escape_key() {
        assert_eq!(parse(&[0x1b]), vec![Key::Escape]);
        assert_eq!(parse(&[0x1b, b'x']), vec![Key::Escape, Key::Character('x')]);
    }

    #[test]
    fn multibyte_input_becomes_one_character_not_several_bytes() {
        assert_eq!(parse("\u{00e9}".as_bytes()), vec![Key::Character('\u{00e9}')]);
    }
}

#[cfg(test)]
mod unicode_stream_tests {
    use super::*;
    #[test]
    fn split_accent_and_emoji_survive_reads() {
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();
        for byte in "été 🦀".as_bytes() { keys.extend(decoder.feed(&[*byte])); }
        assert_eq!(keys, "été 🦀".chars().map(Key::Character).collect::<Vec<_>>());
        assert!(decoder.feed(b"\x1b[").is_empty());
        assert_eq!(decoder.feed(b"A"), vec![Key::Up]);
        assert!(decoder.feed(b"\x1b").is_empty());
        assert_eq!(decoder.idle(), vec![Key::Escape]);
    }
    #[test]
    fn malformed_input_does_not_eat_the_next_split_character() {
        let mut decoder = Decoder::default();
        assert!(decoder.feed(&[0xff, 0xc3]).is_empty());
        assert_eq!(decoder.feed(&[0xa9]), vec![Key::Character('é')]);
        assert_eq!(parse(&[0xff, b'a']), vec![Key::Character('a')]);
    }

    #[test]
    fn safety_controls_escape_incomplete_terminal_sequences() {
        let mut decoder = Decoder::default();
        assert!(decoder.feed(b"\x1b[").is_empty());
        assert_eq!(decoder.feed(b"\x18"), vec![Key::Emergency]);
        assert_eq!(decoder.feed(b"a"), vec![Key::Character('a')]);
        assert!(decoder.feed(&[0xc3]).is_empty());
        assert_eq!(decoder.feed(b"\x12"), vec![Key::RevokeHost]);
        assert!(decoder.feed(b"\x1b[").is_empty());
        assert_eq!(decoder.feed(b"\x03"), vec![Key::Interrupt]);
    }

}
