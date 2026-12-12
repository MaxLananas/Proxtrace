//! The loop that draws the frame and waits for a key.
//!
//! The only part of this crate that talks to a terminal. It is deliberately thin, because it is the part that
//! cannot be tested here: everything it does is either "ask the platform for the size", "write these bytes", or
//! "read these bytes", and all the deciding happens in the screen it is given.
//!
//! Two habits make it survivable. The alternate screen and the raw mode are restored by a guard, so a normal
//! return, an error, or a panic all put the terminal back. And Control-C is read as a key rather than left to
//! interrupt the process, because an interrupt skips the guard and leaves a person with a broken terminal and no
//! cursor.

use crate::frame::Frame;
use crate::layout::Size;
use crate::render::render;
use crate::view::View;
use proxtrace_core::errors::ToolError;
use proxtrace_platform::term;
use std::io::Write;
use std::time::Duration;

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
}

/// Anything that can be drawn in this window and driven by these keys.
///
/// The session is one of these, and so is the screen a person sees before there is a session at all. The loop below
/// knows nothing about either: it asks for a frame, writes it, waits for a key, and stops when told to. That is why
/// the terminal guard, the raw mode and the frame-per-tick discipline are written once.
pub trait Panel {
    fn frame(&self, size: Size, tick: u64) -> Frame;
    fn key(&mut self, key: Key);
    fn tick(&mut self);
    fn done(&self) -> bool;
}

/// What the app in front of the screen has to provide.
pub trait Screen {
    fn view(&self) -> View;
    fn key(&mut self, key: Key);
    /// Called once per tick, whether or not anything happened. This is where the app polls the tunnel and the room.
    fn tick(&mut self);
    fn done(&self) -> bool;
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
                // Multi byte input: take as much as decodes and ignore the rest.
                let rest = &bytes[at..];
                let take = match rest.len() {
                    0 => 1,
                    _ if rest[0] < 0x80 => 1,
                    _ if rest[0] >= 0xf0 => 4.min(rest.len()),
                    _ if rest[0] >= 0xe0 => 3.min(rest.len()),
                    _ => 2.min(rest.len()),
                };
                if let Ok(text) = std::str::from_utf8(&rest[..take]) {
                    if let Some(character) = text.chars().next() {
                        keys.push(Key::Character(character));
                    }
                }
                at += take;
            }
        }
    }
    keys
}

/// Put the terminal into the state a screen needs, and make sure something puts it back.
struct Restored {
    _raw: term::Raw,
}

impl Restored {
    fn enter() -> Result<Restored, ToolError> {
        let raw = term::Raw::enter()?;
        let mut out = std::io::stdout();
        // Alternate screen, cursor hidden, and no autowrap: a frame is exactly the width of the window, and this is
        // the belt to the padding's braces.
        let _ = out.write_all("\u{1b}[?1049h\u{1b}[?25l\u{1b}[?7l".as_bytes());
        let _ = out.flush();
        Ok(Restored { _raw: raw })
    }
}

impl Drop for Restored {
    fn drop(&mut self) {
        let mut out = std::io::stdout();
        let _ = out.write_all("\u{1b}[0m\u{1b}[?7h\u{1b}[?25h\u{1b}[?1049l\r\n".as_bytes());
        let _ = out.flush();
    }
}

/// Draw, wait, repeat, until the screen says it is done.
pub fn run(screen: &mut dyn Screen, tick: Duration) -> Result<(), ToolError> {
    let mut panel = SessionPanel { screen };
    run_panel(&mut panel, tick)
}

/// The same loop, for anything that can draw itself.
pub fn run_panel(panel: &mut dyn Panel, tick: Duration) -> Result<(), ToolError> {
    let guard = Restored::enter()?;
    let keys = term::keys();
    let mut ticks: u64 = 0;
    let mut last_size = Size::new(80, 24);

    loop {
        let size = match term::size() {
            Some((columns, rows)) => Size::new(columns, rows),
            None => last_size,
        };
        last_size = size;

        let frame = panel.frame(size, ticks);
        let mut out = std::io::stdout();
        // Cursor home, draw, clear to the end of the screen. No scrolling, so a frame that is one row too tall
        // cannot scroll the top line away.
        let _ = out.write_all(format!("\u{1b}[H{}\u{1b}[J", frame.text()).as_bytes());
        let _ = out.flush();

        match keys.recv_timeout(tick) {
            Ok(bytes) => {
                for key in parse(&bytes) {
                    panel.key(key);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        }

        ticks = ticks.wrapping_add(1);
        panel.tick();
        if panel.done() {
            drop(guard);
            return Ok(());
        }
    }
}

/// A session, seen as a panel: the view it hands over is rendered, and the rest goes straight through.
struct SessionPanel<'a> {
    screen: &'a mut dyn Screen,
}

impl Panel for SessionPanel<'_> {
    fn frame(&self, size: Size, tick: u64) -> Frame {
        render(&self.screen.view(), size, tick)
    }

    fn key(&mut self, key: Key) {
        self.screen.key(key);
    }

    fn tick(&mut self) {
        self.screen.tick();
    }

    fn done(&self) -> bool {
        self.screen.done()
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
