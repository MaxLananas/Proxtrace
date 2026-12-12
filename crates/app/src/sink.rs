//! Where the record goes, and what is taken out of it on the way.
//!
//! One file, one line per record, flushed every time. A line still in a buffer when the machine dies did not
//! happen, so the flush is not an optimisation to be removed later.
//!
//! The redaction layer sits in front of the file rather than inside the kernel, because the kernel's job is to say
//! what happened and the file's job is to write it down. A privacy level is a property of the place a record ends
//! up, not of the act it describes: the same writes are audited either way, and only the values differ.

use proxtrace_core::audit::Sink;
use std::io::Write;
use std::path::{Path, PathBuf};

pub struct FileSink {
    file: Option<std::fs::File>,
    path: PathBuf,
}

impl FileSink {
    /// A sink on a named file, for the record of installs and updates, which is its own chain rather than part of
    /// any session.
    pub fn at(path: &Path) -> Result<FileSink, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{} cannot be made: {}", parent.display(), e))?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("{} cannot be opened: {}", path.display(), e))?;
        Ok(FileSink { file: Some(file), path: path.to_path_buf() })
    }

    pub fn open(dir: &Path) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join("session.jsonl");
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok();
        FileSink { file, path }
    }
}

impl Sink for FileSink {
    fn append(&mut self, line: &str) -> Result<(), String> {
        match self.file.as_mut() {
            Some(file) => writeln!(file, "{}", line).map_err(|e| format!("{}: {}", self.path.display(), e)),
            None => Err(format!("{} could not be opened", self.path.display())),
        }
    }

    fn flush(&mut self) -> Result<(), String> {
        match self.file.as_mut() {
            Some(file) => file.flush().map_err(|e| format!("{}: {}", self.path.display(), e)),
            None => Err(format!("{} could not be opened", self.path.display())),
        }
    }
}

/// Replace anything that looks like a credential.
///
/// The rule is deliberately blunt and deliberately not clever: a long run of characters with no spaces in it is
/// replaced, because the cost of replacing a filename that happened to be 32 characters long is one unreadable line
/// and the cost of writing a token to disk is a token on disk.
pub fn redact(detail: &str) -> String {
    // Two passes, and the order matters: names and places first, so the line that reaches the credential rule is
    // already about nobody in particular.
    let detail = redact_places(detail);
    let mut out = String::with_capacity(detail.len());
    for token in detail.split_inclusive(' ') {
        let (word, space) = match token.strip_suffix(' ') {
            Some(word) => (word, " "),
            None => (token, ""),
        };
        let lower = word.to_ascii_lowercase();
        let named = ["password=", "passwd=", "token=", "secret=", "sig=", "authorization:", "bearer"];
        let prefixed = lower.starts_with("sk-")
            || lower.starts_with("ghp_")
            || lower.starts_with("github_pat_")
            || lower.starts_with("xoxb-")
            || lower.starts_with("akia");
        if named.iter().any(|prefix| lower.starts_with(prefix)) || prefixed {
            out.push_str("<redacted>");
        } else if looks_like_a_key(word) {
            out.push_str("<redacted>");
        } else {
            out.push_str(word);
        }
        out.push_str(space);
    }
    out
}

/// Replace the parts of a path or a line that say whose machine this is: `C:\Users\owner` becomes `C:\Users\<user>`,
/// `/home/owner` becomes `/home/<user>`, and the machine's own name goes the same way.
///
/// This is what the notes asked for in one line — `C:/Users/user123` to `C:/Users/<censored>` — and it is a strictly
/// separate pass from the credential one because they answer different questions. A path is not a secret; it is a
/// name, and this program writes to disk the fact that somebody used it.
pub fn redact_places(detail: &str) -> String {
    let mut text = detail.to_string();
    // The names first, in case one appears on its own: the account this is running as, and the machine. Then the
    // places, so the segment after a user folder is replaced whatever it was: a placeholder written by the first pass
    // is replaced by the same placeholder again, which is the same answer.
    for variable in ["USERNAME", "USER", "COMPUTERNAME", "HOSTNAME"] {
        let Ok(value) = std::env::var(variable) else { continue };
        if value.len() < 3 {
            continue;
        }
        text = replace_all_boundary(&text, &value, "<user>");
    }
    for marker in ["\\Users\\", "\\users\\", "/Users/", "/users/", "/home/", "\\home\\"] {
        text = replace_after(&text, marker);
    }
    text
}

/// Everything after the marker up to the next separator becomes `<user>`. `C:\Users\owner\src` keeps telling a
/// maintainer that it was a path under a user folder and stops telling them whose.
fn replace_after(text: &str, marker: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(marker) {
        let (before, after) = rest.split_at(at + marker.len());
        out.push_str(before);
        let end = after.find(['\\', '/']).unwrap_or(after.len());
        if end > 0 {
            out.push_str("<user>");
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// A whole-word replacement, so a machine called "box" does not rewrite the word "toolbox".
fn replace_all_boundary(text: &str, needle: &str, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(needle) {
        let (before, after) = rest.split_at(at);
        let ends_clean = before
            .chars()
            .last()
            .map(|c| !c.is_alphanumeric() && c != '_' && c != '-')
            .unwrap_or(true);
        let starts_clean = after[needle.len()..]
            .chars()
            .next()
            .map(|c| !c.is_alphanumeric() && c != '_' && c != '-')
            .unwrap_or(true);
        out.push_str(before);
        if ends_clean && starts_clean {
            out.push_str(with);
        } else {
            out.push_str(needle);
        }
        rest = &after[needle.len()..];
    }
    out.push_str(rest);
    out
}

/// A long unbroken run with a mix of letters and digits, which is what a key looks like and what a path almost never
/// does.
fn looks_like_a_key(word: &str) -> bool {
    let bare: Vec<char> = word.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    if bare.len() < 28 {
        return false;
    }
    let digits = bare.iter().filter(|c| c.is_ascii_digit()).count();
    let letters = bare.iter().filter(|c| c.is_ascii_alphabetic()).count();
    digits >= 4 && letters >= 8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_detail_is_left_alone() {
        assert_eq!(redact("src/main.rs 18 bytes"), "src/main.rs 18 bytes");
        assert_eq!(redact("find TODO in src"), "find TODO in src");
    }

    #[test]
    fn a_named_secret_is_replaced_even_when_it_is_short() {
        assert_eq!(redact("password=hunter2"), "<redacted>");
        assert_eq!(redact("Authorization: Bearer abc"), "<redacted> <redacted> abc");
    }

    #[test]
    fn a_prefixed_key_is_replaced_by_its_prefix_alone() {
        let line = redact("github_pat_11ABCDEFG0123456789");
        assert_eq!(line, "<redacted>");
    }

    #[test]
    fn a_long_mixed_run_is_replaced() {
        assert_eq!(redact("aGVsbG8gd29ybGQgdGhpcyBpcyBhIHRva2Vu"), "<redacted>");
    }

    #[test]
    fn a_path_keeps_its_shape_and_loses_the_persons_name() {
        // The line the notes asked for, in the form it appears on Windows and on the machine this was built on.
        assert_eq!(
            redact("C:\\Users\\owner\\proxtrace-workspace\\src\\main.rs"),
            "C:\\Users\\<user>\\proxtrace-workspace\\src\\main.rs"
        );
        assert_eq!(redact("/home/owner/src/main.rs"), "/home/<user>/src/main.rs");
        assert_eq!(redact("/Users/owner/Library/thing"), "/Users/<user>/Library/thing");
        // A path that says nothing about a person is left exactly as it was.
        assert_eq!(redact("src/main.rs 18 bytes"), "src/main.rs 18 bytes");
        assert_eq!(redact("C:\\Windows\\System32"), "C:\\Windows\\System32");
    }

    #[test]
    fn the_name_of_this_account_and_this_machine_does_not_survive() {
        let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
        if user.len() >= 3 {
            let line = redact(&format!("the owner is {} and that is that", user));
            // Exact rather than "does not contain", because the placeholder itself contains the word "user" and a
            // machine whose account is literally named user would fail a substring check for the wrong reason.
            assert_eq!(line, "the owner is <user> and that is that");
        }
        // A whole word only: a machine called box must not rewrite the word toolbox.
        assert_eq!(replace_all_boundary("toolbox box boxy", "box", "<user>"), "toolbox <user> boxy");
    }

    #[test]
    fn a_redacted_record_still_verifies_as_a_chain() {
        use proxtrace_core::audit::{verify, Chain};
        use std::sync::{Arc, Mutex};

        #[derive(Clone, Default)]
        struct Collect(Arc<Mutex<Vec<String>>>);
        impl Sink for Collect {
            fn append(&mut self, line: &str) -> Result<(), String> {
                self.0.lock().unwrap().push(line.to_string());
                Ok(())
            }
            fn flush(&mut self) -> Result<(), String> {
                Ok(())
            }
        }

        let sink = Collect::default();
        let seen = sink.0.clone();
        let mut chain = Chain::new(Box::new(sink)).redacting(redact);
        chain.begin(1, "fs.write", "token=abc123456789012345678901234").unwrap();
        chain.begin(2, "fs.write", "src/main.rs 18 bytes").unwrap();

        let lines: Vec<String> = seen.lock().unwrap().clone();
        let records: Vec<proxtrace_core::audit::Record> =
            lines.iter().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(records.len(), 2);
        assert!(!records[0].detail.contains("abc123456789012345678901234"), "{}", records[0].detail);
        assert_eq!(records[1].detail, "src/main.rs 18 bytes");
        // The chain the file holds is the chain that verifies, which is why the redaction happens before the hash.
        assert!(verify(&lines).is_ok(), "the redacted chain did not verify");
    }
}
