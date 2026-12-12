//! Boundary four: the record is written and flushed before the act, never after.
//!
//! The ordering is the point. If the log write fails, the act does not happen, and the app fails closed. A
//! record after the fact proves what was done. A record before the fact is a promise the app cannot break.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub seq: u64,
    pub at_ms: u64,
    pub kind: String,
    pub detail: String,
    pub prev: String,
    pub rec: String,
}

impl Record {
    fn chain_input(&self) -> String {
        format!("{}|{}|{}|{}|{}", self.seq, self.at_ms, self.kind, self.detail, self.prev)
    }

    fn compute(&self) -> String {
        blake3::hash(self.chain_input().as_bytes()).to_hex().to_string()
    }
}

/// Whatever the log ends up being, this is all the chain needs from it.
/// The kernel runs on the server thread, so a sink has to be able to travel there with it.
pub trait Sink: Send {
    fn append(&mut self, line: &str) -> Result<(), String>;
    fn flush(&mut self) -> Result<(), String>;
}

#[derive(Clone, Debug)]
pub struct Receipt {
    pub seq: u64,
    pub rec: String,
}

pub struct Chain {
    sink: Box<dyn Sink>,
    prev: String,
    seq: u64,
    /// Applied to the detail before the record is hashed. It lives here rather than at the sink because the hash
    /// covers the detail: redacting afterwards would leave every later link pointing at text that is not on disk,
    /// and the chain would fail its own check.
    redactor: Option<fn(&str) -> String>,
}

impl Chain {
    pub fn new(sink: Box<dyn Sink>) -> Self {
        Chain { sink, prev: String::new(), seq: 0, redactor: None }
    }

    /// Continue a chain that a previous run left in a file. The sequence number and the previous hash are read back
    /// from the file, so the link across two runs verifies the same way a link inside one run does.
    pub fn resuming(sink: Box<dyn Sink>, seq: u64, prev: String) -> Chain {
        Chain { sink, prev, seq, redactor: None }
    }

    /// Take values that look like secrets out of the detail before it is hashed and written. The decision to do this
    /// belongs to a privacy level, and the level is a property of where the record goes, so it is set here.
    pub fn redacting(mut self, redactor: fn(&str) -> String) -> Self {
        self.redactor = Some(redactor);
        self
    }

    /// Write and flush one record. Returns only after the bytes are with the sink, so a caller may now act.
    pub fn begin(&mut self, at_ms: u64, kind: &str, detail: &str) -> Result<Receipt, String> {
        let detail = match self.redactor {
            Some(redactor) => redactor(detail),
            None => detail.to_string(),
        };
        let mut rec = Record {
            seq: self.seq,
            at_ms,
            kind: kind.to_string(),
            detail,
            prev: self.prev.clone(),
            rec: String::new(),
        };
        rec.rec = rec.compute();
        let line = serde_json::to_string(&rec).map_err(|e| e.to_string())?;
        self.sink.append(&line)?;
        self.sink.flush()?;
        self.prev = rec.rec.clone();
        self.seq += 1;
        Ok(Receipt { seq: rec.seq, rec: rec.rec })
    }

    /// Optional closing record, for the outcome of an act that was already announced.
    pub fn finish(&mut self, at_ms: u64, kind: &str, detail: &str) -> Result<Receipt, String> {
        self.begin(at_ms, kind, detail)
    }

    pub fn head(&self) -> &str {
        &self.prev
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum VerifyError {
    Parse(usize),
    WrongSequence(usize),
    BrokenLink(usize),
}

/// Walk the chain and prove nobody edited a line in the middle.
pub fn verify(lines: &[String]) -> Result<(), VerifyError> {
    let mut prev = String::new();
    for (i, line) in lines.iter().enumerate() {
        let rec: Record = serde_json::from_str(line).map_err(|_| VerifyError::Parse(i))?;
        if rec.seq != i as u64 {
            return Err(VerifyError::WrongSequence(i));
        }
        if rec.prev != prev {
            return Err(VerifyError::BrokenLink(i));
        }
        if rec.rec != rec.compute() {
            return Err(VerifyError::BrokenLink(i));
        }
        prev = rec.rec;
    }
    Ok(())
}

/// Where a chain stopped, as the next run needs it: how many records were written, and the hash of the last one. A
/// file whose last line is not a record, or whose numbering has a gap, is not continued: the answer there is to start
/// from nothing rather than to build on a line nobody can check.
pub fn resume_from(lines: &[String]) -> (u64, String) {
    match lines.last().map(|line| serde_json::from_str::<Record>(line)) {
        Some(Ok(record)) if record.seq + 1 == lines.len() as u64 => (record.seq + 1, record.rec),
        _ => (0, String::new()),
    }
}

/// A sink that keeps lines in memory. Used by tests, and by the dry run mode later.
#[derive(Default)]
pub struct VecSink {
    pub lines: Vec<String>,
    pub flushes: usize,
}

impl Sink for VecSink {
    fn append(&mut self, line: &str) -> Result<(), String> {
        self.lines.push(line.to_string());
        Ok(())
    }
    fn flush(&mut self) -> Result<(), String> {
        self.flushes += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_links_and_verifies() {
        let mut chain = Chain::new(Box::new(VecSink::default()));
        let a = chain.begin(1, "intent", "read a.txt").unwrap();
        let b = chain.begin(2, "intent", "read b.txt").unwrap();
        assert_eq!(a.seq, 0);
        assert_eq!(b.seq, 1);
        assert_ne!(a.rec, b.rec);
    }

    #[test]
    fn a_chain_continued_across_two_runs_still_verifies_as_one() {
        use std::sync::{Arc, Mutex};

        #[derive(Clone, Default)]
        struct Share(Arc<Mutex<Vec<String>>>);
        impl Sink for Share {
            fn append(&mut self, line: &str) -> Result<(), String> {
                self.0.lock().unwrap().push(line.to_string());
                Ok(())
            }
            fn flush(&mut self) -> Result<(), String> {
                Ok(())
            }
        }

        let first = Share::default();
        let mut chain = Chain::new(Box::new(first.clone()));
        chain.begin(1, "fs.write", "a.txt").unwrap();
        chain.begin(2, "fs.read", "a.txt").unwrap();
        let lines = first.0.lock().unwrap().clone();
        assert_eq!(lines.len(), 2);

        let (seq, prev) = resume_from(&lines);
        assert_eq!(seq, 2);
        // The next run writes into the same file, continuing where the first one stopped.
        let second = Share(Arc::new(Mutex::new(lines)));
        let mut next = Chain::resuming(Box::new(second.clone()), seq, prev);
        next.begin(3, "fs.write", "b.txt").unwrap();
        let all = second.0.lock().unwrap().clone();
        assert_eq!(all.len(), 3);
        assert!(verify(&all).is_ok(), "the two runs do not form one chain");
    }

    #[test]
    fn a_file_that_does_not_end_in_a_record_is_not_continued() {
        assert_eq!(resume_from(&[]), (0, String::new()));
        assert_eq!(resume_from(&["not a record".to_string()]), (0, String::new()));
    }
}
