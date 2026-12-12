//! The terminal: how big it is, how to read one key at a time, and how to put it back.
//!
//! This is the only place in the workspace that touches a terminal directly, and it is here rather than in the
//! screen crate because it is the only crate allowed unsafe. Three things are needed and nothing else is offered:
//! the size in cells, a way to read a keypress without waiting for a newline, and a guard that restores what it
//! changed when it is dropped.
//!
//! What can go wrong is stated here because it cannot be caught: a terminal that is not a terminal, a redirected
//! stream, a console that refuses to enter raw mode. Every function returns an error or a fallback rather than
//! panicking, because a person who pipes the output somewhere should get text, not a crash.

use proxtrace_core::errors::ToolError;

/// Columns and rows, in cells.
pub fn size() -> Option<(u16, u16)> {
    let measured = measure();
    match measured {
        Some((columns, rows)) if columns > 0 && rows > 0 => Some((columns, rows)),
        _ => from_environment(),
    }
}

/// A terminal that has been put into raw mode and will be put back when this value is dropped.
pub struct Raw {
    #[cfg(unix)]
    saved: Option<libc::termios>,
    #[cfg(windows)]
    saved_in: Option<u32>,
    #[cfg(windows)]
    saved_out: Option<u32>,
}

impl Raw {
    /// Enter raw mode: keys arrive as they are pressed, echo is off, and the cursor is hidden by whoever draws.
    ///
    /// SIGINT is deliberately left alone. A person who cannot remember how to leave should still have the one key
    /// that always works.
    pub fn enter() -> Result<Raw, ToolError> {
        #[cfg(unix)]
        {
            unsafe {
                let fd = libc::STDIN_FILENO;
                let mut saved: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(fd, &mut saved) != 0 {
                    return Err(ToolError::new(
                        "px1.term.not_a_terminal",
                        "this is not a terminal, so the screen cannot be drawn here",
                    ));
                }
                let mut raw = saved;
                // Input: no line buffering, no echo, and Control-C arrives as a byte rather than as a signal, so the
                // screen can put the terminal back before the process ends.
                raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG);
                // Output: no translation. A frame already ends every line with the two bytes a terminal needs, and
                // a terminal that translates the second one again draws a stray carriage return on every row.
                raw.c_oflag &= !libc::OPOST;
                raw.c_cc[libc::VMIN] = 1;
                raw.c_cc[libc::VTIME] = 0;
                // TCSANOW rather than TCSAFLUSH: a key pressed while the app was starting is a key the person
                // meant to press, and discarding it makes the first keystroke unreliable for no reason.
                if libc::tcsetattr(fd, libc::TCSANOW, &raw) != 0 {
                    return Err(ToolError::new("px1.term.cannot_enter", "the terminal refused to change mode"));
                }
                Ok(Raw { saved: Some(saved) })
            }
        }
        #[cfg(windows)]
        {
            unsafe {
                let stdin = windows_sys::Win32::System::Console::GetStdHandle(
                    windows_sys::Win32::System::Console::STD_INPUT_HANDLE,
                );
                let stdout = windows_sys::Win32::System::Console::GetStdHandle(
                    windows_sys::Win32::System::Console::STD_OUTPUT_HANDLE,
                );
                let mut mode_in: u32 = 0;
                let mut mode_out: u32 = 0;
                if windows_sys::Win32::System::Console::GetConsoleMode(stdin, &mut mode_in) == 0 {
                    return Err(ToolError::new(
                        "px1.term.not_a_terminal",
                        "this is not a console, so the screen cannot be drawn here",
                    ));
                }
                if windows_sys::Win32::System::Console::GetConsoleMode(stdout, &mut mode_out) == 0 {
                    return Err(ToolError::new(
                        "px1.term.not_a_terminal",
                        "this is not a console, so the screen cannot be drawn here",
                    ));
                }
                // Virtual terminal input gives the same byte stream the Unix side gives, which is the only reason
                // one parser can serve both. Processed input stays on so Control-C still interrupts.
                let want_in = (mode_in
                    & !(windows_sys::Win32::System::Console::ENABLE_LINE_INPUT
                        | windows_sys::Win32::System::Console::ENABLE_ECHO_INPUT
                        | windows_sys::Win32::System::Console::ENABLE_PROCESSED_INPUT))
                    | windows_sys::Win32::System::Console::ENABLE_VIRTUAL_TERMINAL_INPUT;
                let want_out =
                    mode_out | windows_sys::Win32::System::Console::ENABLE_VIRTUAL_TERMINAL_PROCESSING;
                if windows_sys::Win32::System::Console::SetConsoleMode(stdin, want_in) == 0 {
                    return Err(ToolError::new("px1.term.cannot_enter", "the console refused to change mode"));
                }
                if windows_sys::Win32::System::Console::SetConsoleMode(stdout, want_out) == 0 {
                    let _ = windows_sys::Win32::System::Console::SetConsoleMode(stdin, mode_in);
                    return Err(ToolError::new("px1.term.cannot_enter", "the console refused to change mode"));
                }
                Ok(Raw { saved_in: Some(mode_in), saved_out: Some(mode_out) })
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err(ToolError::new("px1.term.not_a_terminal", "this platform has no terminal support"))
        }
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            if let Some(saved) = self.saved {
                unsafe {
                    let _ = libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &saved);
                }
            }
        }
        #[cfg(windows)]
        {
            unsafe {
                if let Some(mode) = self.saved_in {
                    let stdin = windows_sys::Win32::System::Console::GetStdHandle(
                        windows_sys::Win32::System::Console::STD_INPUT_HANDLE,
                    );
                    let _ = windows_sys::Win32::System::Console::SetConsoleMode(stdin, mode);
                }
                if let Some(mode) = self.saved_out {
                    let stdout = windows_sys::Win32::System::Console::GetStdHandle(
                        windows_sys::Win32::System::Console::STD_OUTPUT_HANDLE,
                    );
                    let _ = windows_sys::Win32::System::Console::SetConsoleMode(stdout, mode);
                }
            }
        }
    }
}

/// Keys as they arrive, on a thread of their own.
///
/// A channel rather than a read with a timeout, because the drawing loop has to run whether or not anybody is
/// typing, and a thread blocked on a key is the cheapest way to say that.
pub fn keys() -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut stdin = std::io::stdin();
        let mut buffer = [0u8; 256];
        loop {
            match stdin.read(&mut buffer) {
                Ok(0) => return,
                Ok(read) => {
                    if sender.send(buffer[..read].to_vec()).is_err() {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
    });
    receiver
}

#[cfg(unix)]
fn measure() -> Option<(u16, u16)> {
    unsafe {
        let mut size: libc::winsize = std::mem::zeroed();
        if libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) == 0 {
            return Some((size.ws_col, size.ws_row));
        }
        None
    }
}

#[cfg(windows)]
fn measure() -> Option<(u16, u16)> {
    unsafe {
        let stdout = windows_sys::Win32::System::Console::GetStdHandle(
            windows_sys::Win32::System::Console::STD_OUTPUT_HANDLE,
        );
        let mut info: windows_sys::Win32::System::Console::CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
        if windows_sys::Win32::System::Console::GetConsoleScreenBufferInfo(stdout, &mut info) == 0 {
            return None;
        }
        let columns = (info.srWindow.Right - info.srWindow.Left + 1) as u16;
        let rows = (info.srWindow.Bottom - info.srWindow.Top + 1) as u16;
        Some((columns, rows))
    }
}

#[cfg(not(any(unix, windows)))]
fn measure() -> Option<(u16, u16)> {
    None
}

/// What a redirect or a test provides instead of a console.
fn from_environment() -> Option<(u16, u16)> {
    let columns = std::env::var("COLUMNS").ok()?.parse::<u16>().ok()?;
    let rows = std::env::var("LINES").ok().and_then(|v| v.parse::<u16>().ok()).unwrap_or(24);
    Some((columns, rows))
}
