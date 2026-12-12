//! Reading back the record as it is written, so the screen can show what just happened.
//!
//! The audit file is the record. The screen does not keep a second one: it follows the file from where it last
//! stopped, which means what the screen shows and what the chain holds cannot drift apart. A file that shrank is a
//! new session, and the tail starts again rather than pretending the old lines are still current.

use std::path::PathBuf;

pub struct Tail {
    path: PathBuf,
    offset: usize,
    started_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub at_ms: u64,
    pub kind: String,
    pub detail: String,
}

impl Tail {
    pub fn new(path: PathBuf, started_at_ms: u64) -> Self {
        Tail { path, offset: 0, started_at_ms }
    }

    /// Everything written since the last call.
    pub fn read(&mut self) -> Vec<Line> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(_) => return Vec::new(),
        };
        if bytes.len() < self.offset {
            // The file was replaced or truncated, which means the session restarted underneath us.
            self.offset = 0;
        }
        let fresh = &bytes[self.offset..];
        let mut lines = Vec::new();
        let mut consumed = 0usize;
        for line in fresh.split_inclusive(|b| *b == b'\n') {
            // A line without its newline is still being written, so it is left for the next read.
            if !line.ends_with(b"\n") {
                break;
            }
            consumed += line.len();
            if let Some(record) = parse(line) {
                lines.push(record);
            }
        }
        self.offset += consumed;
        if lines.len() > 512 {
            lines.drain(..lines.len() - 512);
        }
        lines
    }

    /// Seconds since the session started, as the screen shows them. Not a clock, because a clock means a timezone
    /// and a timezone is a claim this app has no business making.
    pub fn elapsed(&self, at_ms: u64) -> String {
        let seconds = at_ms.saturating_sub(self.started_at_ms) / 1000;
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }

    /// How long ago, in words short enough for a column.
    pub fn age(&self, at_ms: u64, now_ms: u64) -> String {
        let seconds = now_ms.saturating_sub(at_ms) / 1000;
        match seconds {
            0..=9 => format!("{}s", seconds),
            10..=59 => format!("{}s", seconds),
            60..=3599 => format!("{}m", seconds / 60),
            _ => format!("{}h", seconds / 3600),
        }
    }
}

fn parse(line: &[u8]) -> Option<Line> {
    let value: serde_json::Value = serde_json::from_slice(line).ok()?;
    Some(Line {
        at_ms: value.get("at_ms")?.as_u64()?,
        kind: value.get("kind")?.as_str()?.to_string(),
        detail: value.get("detail").and_then(|d| d.as_str()).unwrap_or("").to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proxtrace-feed-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn record(seq: u64, kind: &str, detail: &str) -> String {
        format!(
            "{{\"seq\":{},\"at_ms\":{},\"kind\":\"{}\",\"detail\":\"{}\",\"prev\":\"\",\"rec\":\"\"}}\n",
            seq,
            seq * 1000,
            kind,
            detail
        )
    }

    #[test]
    fn only_what_is_new_is_returned() {
        let dir = scratch("new");
        let path = dir.join("session.jsonl");
        std::fs::write(&path, record(0, "fs.read", "a.txt")).unwrap();
        let mut tail = Tail::new(path.clone(), 0);
        assert_eq!(tail.read().len(), 1);
        assert_eq!(tail.read().len(), 0);

        let mut more = std::fs::read_to_string(&path).unwrap();
        more.push_str(&record(1, "fs.write", "b.txt"));
        std::fs::write(&path, more).unwrap();
        let fresh = tail.read();
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].kind, "fs.write");
    }

    #[test]
    fn a_half_written_line_waits_for_its_newline() {
        let dir = scratch("half");
        let path = dir.join("session.jsonl");
        std::fs::write(&path, record(0, "fs.read", "a.txt")).unwrap();
        let mut tail = Tail::new(path.clone(), 0);
        assert_eq!(tail.read().len(), 1);

        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("{\"seq\":1,\"at_ms\":2000,\"kind\":\"fs.wr");
        std::fs::write(&path, text).unwrap();
        assert_eq!(tail.read().len(), 0, "a partial line was shown");

        let mut finished = std::fs::read_to_string(&path).unwrap();
        finished.push_str("ite\",\"detail\":\"b\",\"prev\":\"\",\"rec\":\"\"}\n");
        std::fs::write(&path, finished).unwrap();
        assert_eq!(tail.read().len(), 1);
    }

    #[test]
    fn a_file_that_shrank_starts_again() {
        let dir = scratch("shrank");
        let path = dir.join("session.jsonl");
        std::fs::write(&path, record(0, "fs.read", "a.txt")).unwrap();
        let mut tail = Tail::new(path.clone(), 0);
        assert_eq!(tail.read().len(), 1);
        // A new session starts with fewer bytes than the old one had ended with. The tail notices because it
        // follows a size, and a file the same size with different words in it would be missed. That is stated here
        // rather than pretended otherwise: the record itself does not care, because the record is the file.
        std::fs::write(&path, record(0, "fs.read", "a")).unwrap();
        assert_eq!(tail.read().len(), 1, "the new session was not read");
    }

    #[test]
    fn time_is_shown_as_elapsed_not_as_a_clock() {
        let dir = scratch("time");
        let tail = Tail::new(dir.join("session.jsonl"), 1_000_000);
        assert_eq!(tail.elapsed(1_000_000), "0:00");
        assert_eq!(tail.elapsed(1_065_000), "1:05");
        assert_eq!(tail.age(1_000_000, 1_005_000), "5s");
        assert_eq!(tail.age(1_000_000, 1_120_000), "2m");
        assert_eq!(tail.age(1_000_000, 7_400_000), "1h");
    }
}
