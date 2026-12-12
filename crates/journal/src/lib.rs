//! The journal: what a file held before something changed it.
//!
//! A write that cannot be taken back is a write a person has to be sure about before it happens, and nobody can be
//! sure about every write an agent makes. So every write records what it is about to destroy, and the record is on
//! disk and flushed before the write is allowed to start. If the record cannot be written, the write does not
//! happen. That is the whole bargain, and everything below exists to keep it.
//!
//! What the journal is not:
//!
//! - It is not a backup system. Entries are pruned once there are too many, so the oldest writes stop being
//!   reversible. The count kept is visible rather than implied.
//! - It is not a version control system. It holds one step back, per file, per write, in the order the writes
//!   happened.
//! - It is not readable by the agent. It lives in the app's own folder, outside the workspace, which is why the
//!   agent cannot edit the record of what it did.
//!
//! Restoring verifies the hash of what it is about to put back. A journal entry whose contents no longer match what
//! was captured is refused rather than restored, because restoring corrupt bytes over good ones would turn a
//! recoverable mistake into an unrecoverable one.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const SCHEMA: u32 = 1;
/// How many writes stay reversible. Beyond this the oldest entries are dropped, oldest first.
pub const DEFAULT_LIMIT: usize = 200;

/// The hash the journal writes down for a body of bytes. One function so the kernel and this crate cannot disagree
/// about which hash a restore is checked against.
pub fn hash_of(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub schema: u32,
    pub id: String,
    pub seq: u64,
    pub at_ms: u64,
    /// Absolute, as it was written. Kept so a person reading the journal can see exactly what was touched.
    pub path: String,
    pub previous: Previous,
    pub undone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Previous {
    /// The file did not exist, so undoing this means removing it.
    Absent,
    /// The file existed, and this is what it held.
    Content { size: u64, hash: String, blob: String },
    /// The file was moved here from `from`. No blob is kept, because the bytes are still on the disk, one name away,
    /// and copying them into the journal would double the space for a rename. Undoing means putting it back there and
    /// taking the new name away, which is what a person means by taking a rename back.
    Moved { from: String, size: u64, hash: String },
}

impl Entry {
    pub fn size(&self) -> u64 {
        match &self.previous {
            Previous::Absent => 0,
            Previous::Content { size, .. } => *size,
            Previous::Moved { size, .. } => *size,
        }
    }

    pub fn summary(&self) -> String {
        match &self.previous {
            Previous::Absent => format!("{} (created)", self.path),
            Previous::Content { size, .. } => format!("{} ({} bytes)", self.path, size),
            Previous::Moved { from, size, .. } => format!("{} moved from {} ({} bytes)", self.path, from, size),
        }
    }
}

/// What putting an entry back means for the file.
#[derive(Debug, PartialEq, Eq)]
pub enum Restore {
    /// The file was not there before, so it should not be there now.
    Remove,
    /// The file held these bytes before.
    Write(Vec<u8>),
    /// The file was moved here from `from`, and putting it back means moving it there again.
    Move { from: String, size: u64, hash: String },
}

pub struct Journal {
    /// `None` means nothing is written down. Only used by tests whose subject is not the journal.
    dir: Option<PathBuf>,
    entries: Vec<Entry>,
    next_seq: u64,
    limit: usize,
}

impl Journal {
    pub fn open(dir: &Path, limit: usize) -> Result<Journal, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not open the journal: {}", e))?;
        let mut journal = Journal {
            dir: Some(dir.to_path_buf()),
            entries: Vec::new(),
            next_seq: 1,
            limit: limit.max(1),
        };
        journal.load()?;
        Ok(journal)
    }

    /// Nothing is written down, and every capture is forgotten. For tests of things that are not the journal, and
    /// for nothing else: a real session with a memory journal has no undo at all.
    pub fn memory() -> Journal {
        Journal { dir: None, entries: Vec::new(), next_seq: 1, limit: DEFAULT_LIMIT }
    }

    fn load(&mut self) -> Result<(), String> {
        let Some(dir) = &self.dir else { return Ok(()) };
        let mut entries = Vec::new();
        let listing = std::fs::read_dir(dir).map_err(|e| format!("could not read the journal: {}", e))?;
        for item in listing.flatten() {
            let name = item.file_name().to_string_lossy().to_string();
            if !name.ends_with(".json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(item.path()) else { continue };
            let Ok(entry) = serde_json::from_str::<Entry>(&text) else { continue };
            entries.push(entry);
        }
        entries.sort_by_key(|entry| entry.seq);
        self.next_seq = entries.last().map(|entry| entry.seq + 1).unwrap_or(1);
        self.entries = entries;
        Ok(())
    }

    /// Record what is about to be destroyed, then return. When this returns, the record is on disk and flushed.
    ///
    /// `previous` is `None` when the file does not exist. The caller decides that, because only the caller can tell
    /// "no such file" from "cannot read it", and those two must not be confused: one is a file to remove on undo,
    /// the other is a reason not to write at all.
    pub fn capture(&mut self, at_ms: u64, path: &str, previous: Option<&[u8]>) -> Result<Entry, String> {
        let seq = self.next_seq;
        let id = format!("j{:06}", seq);
        let kept: Option<&[u8]> = previous;
        let previous = match previous {
            None => Previous::Absent,
            Some(bytes) => Previous::Content {
                size: bytes.len() as u64,
                hash: blake3::hash(bytes).to_hex().to_string(),
                blob: format!("{:06}.blob", seq),
            },
        };
        let entry = Entry {
            schema: SCHEMA,
            id: id.clone(),
            seq,
            at_ms,
            path: path.to_string(),
            previous: previous.clone(),
            undone: false,
        };

        if let Some(dir) = &self.dir {
            // The contents first, then the record that points at them. If the machine dies in between, the result
            // is an orphaned blob, which is harmless, rather than a record pointing at nothing.
            if let (Previous::Content { blob, .. }, Some(bytes)) = (&previous, kept) {
                write_flushed(&dir.join(blob), bytes)?;
            }
            let text = serde_json::to_string_pretty(&entry).map_err(|e| format!("could not write the journal: {}", e))?;
            write_flushed(&dir.join(format!("{:06}.json", seq)), text.as_bytes())?;
        }

        self.entries.push(entry.clone());
        self.next_seq += 1;
        self.prune()?;
        Ok(entry)
    }

    /// Record a move: the file now at `to` was at `from`, and these are its bytes as they are now, so putting it back
    /// can check that nothing has changed it in between.
    ///
    /// This exists rather than being two captures because one move has to be one undo. Two entries would mean a person
    /// pressing the key twice and being left with a file that is in neither place, which is worse than not offering
    /// the undo at all.
    pub fn capture_move(&mut self, at_ms: u64, to: &str, from: &str, bytes: &[u8]) -> Result<Entry, String> {
        let seq = self.next_seq;
        let id = format!("j{:06}", seq);
        let previous = Previous::Moved {
            from: from.to_string(),
            size: bytes.len() as u64,
            hash: blake3::hash(bytes).to_hex().to_string(),
        };
        let entry = Entry {
            schema: SCHEMA,
            id: id.clone(),
            seq,
            at_ms,
            path: to.to_string(),
            previous,
            undone: false,
        };
        if let Some(dir) = &self.dir {
            let text = serde_json::to_string_pretty(&entry).map_err(|e| format!("could not write the journal: {}", e))?;
            write_flushed(&dir.join(format!("{:06}.json", seq)), text.as_bytes())?;
        }
        self.entries.push(entry.clone());
        self.next_seq += 1;
        self.prune()?;
        Ok(entry)
    }

    /// The most recent entry that could still be taken back.
    pub fn last_live(&self) -> Option<Entry> {
        self.entries.iter().rev().find(|entry| !entry.undone).cloned()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// What would have to happen to a file to put it back. The hash is checked here, so a corrupted blob is refused
    /// at the point of decision rather than halfway through writing it.
    pub fn restore_plan(&self, id: &str) -> Result<Restore, String> {
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| format!("there is no journal entry {}", id))?;
        if entry.undone {
            return Err(format!("{} has already been undone", id));
        }
        match &entry.previous {
            Previous::Absent => Ok(Restore::Remove),
            Previous::Content { hash, blob, size } => {
                let Some(dir) = &self.dir else {
                    return Err(format!(
                        "{} was recorded in a journal that keeps no contents, so it cannot be put back",
                        id
                    ));
                };
                let bytes = std::fs::read(dir.join(blob))
                    .map_err(|e| format!("the contents of {} are missing: {}", id, e))?;
                if bytes.len() as u64 != *size {
                    return Err(format!("the contents of {} are not the size they were", id));
                }
                if &blake3::hash(&bytes).to_hex().to_string() != hash {
                    return Err(format!("the contents of {} have changed since they were recorded", id));
                }
                Ok(Restore::Write(bytes))
            }
            Previous::Moved { from, size, hash } => {
                // Nothing to read here: the bytes are at `path`, and the kernel checks them against this hash before it
                // moves anything. That keeps one reader of the file rather than two.
                Ok(Restore::Move { from: from.clone(), size: *size, hash: hash.clone() })
            }
        }
    }

    /// Mark it taken back. Called after the file is back, so a crash in between leaves an entry that can be undone
    /// again rather than a file that cannot be recovered.
    pub fn mark_undone(&mut self, id: &str) -> Result<(), String> {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return Err(format!("there is no journal entry {}", id));
        };
        entry.undone = true;
        let rewritten = entry.clone();
        if let Some(dir) = &self.dir {
            let text = serde_json::to_string_pretty(&rewritten).map_err(|e| format!("could not write the journal: {}", e))?;
            write_flushed(&dir.join(format!("{:06}.json", rewritten.seq)), text.as_bytes())?;
        }
        Ok(())
    }

    /// Drop the oldest entries beyond the limit, and say how many went. The files are removed rather than kept,
    /// because a journal nobody prunes is a folder that grows until somebody deletes it in a hurry.
    pub fn prune(&mut self) -> Result<usize, String> {
        if self.entries.len() <= self.limit {
            return Ok(0);
        }
        let drop_count = self.entries.len() - self.limit;
        let dropped: Vec<Entry> = self.entries.drain(..drop_count).collect();
        if let Some(dir) = &self.dir {
            for entry in &dropped {
                let _ = std::fs::remove_file(dir.join(format!("{:06}.json", entry.seq)));
                if let Previous::Content { blob, .. } = &entry.previous {
                    let _ = std::fs::remove_file(dir.join(blob));
                }
            }
        }
        Ok(dropped.len())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn limit(&self) -> usize {
        self.limit
    }
}

fn write_flushed(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::File::create(path).map_err(|e| format!("could not write {}: {}", path.display(), e))?;
    file.write_all(bytes).map_err(|e| format!("could not write {}: {}", path.display(), e))?;
    file.sync_all().map_err(|e| format!("could not flush {}: {}", path.display(), e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proxtrace-journal-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn journal(tag: &str) -> (Journal, PathBuf) {
        let dir = temp("tag-" .to_string().as_str()).with_file_name(format!("proxtrace-journal-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (Journal::open(&dir, DEFAULT_LIMIT).unwrap(), dir)
    }

    #[test]
    fn a_capture_is_on_disk_before_the_caller_is_told() {
        let (mut journal, dir) = journal("ondisk");
        let entry = journal.capture(1_000, "C:\\ws\\notes.txt", Some(b"the old words")).unwrap();
        assert_eq!(entry.seq, 1);
        assert_eq!(entry.size(), 13);

        // Read it back through a fresh journal, which is what a crash and a restart looks like.
        let reopened = Journal::open(&dir, DEFAULT_LIMIT).unwrap();
        assert_eq!(reopened.len(), 1);
        let again = reopened.last_live().unwrap();
        assert_eq!(again.path, "C:\\ws\\notes.txt");
        assert_eq!(again.previous, entry.previous);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn restoring_gives_back_exactly_the_bytes_captured() {
        let (mut journal, dir) = journal("restore");
        let old = b"line one\nline two\n";
        let entry = journal.capture(1, "a.txt", Some(old)).unwrap();
        match journal.restore_plan(&entry.id).unwrap() {
            Restore::Write(bytes) => assert_eq!(bytes, old),
            other => panic!("a file that existed was restored as {:?}", other),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_move_is_one_entry_that_puts_the_file_back_where_it_was() {
        let (mut journal, dir) = journal("move");
        let bytes = b"the file that was renamed";
        let entry = journal.capture_move(1, "C:\\ws\\new.txt", "C:\\ws\\old.txt", bytes).unwrap();
        assert!(entry.summary().contains("moved from C:\\ws\\old.txt"), "{}", entry.summary());
        assert_eq!(entry.size(), bytes.len() as u64);
        // One entry, so one undo. Two would leave a file in neither place if a person pressed the key twice.
        assert_eq!(journal.len(), 1);
        match journal.restore_plan(&entry.id).unwrap() {
            Restore::Move { from, size, hash } => {
                assert_eq!(from, "C:\\ws\\old.txt");
                assert_eq!(size, bytes.len() as u64);
                assert_eq!(hash, hash_of(bytes));
            }
            other => panic!("a move was planned as {:?}", other),
        }
        // And it survives being read back by a fresh journal, which is what a restart looks like.
        let reopened = Journal::open(&dir, DEFAULT_LIMIT).unwrap();
        assert!(matches!(reopened.restore_plan(&entry.id).unwrap(), Restore::Move { .. }));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_file_that_did_not_exist_is_undone_by_removing_it() {
        let (mut journal, dir) = journal("absent");
        let entry = journal.capture(1, "new.txt", None).unwrap();
        assert_eq!(journal.restore_plan(&entry.id).unwrap(), Restore::Remove);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_last_live_entry_skips_the_ones_already_taken_back() {
        let (mut journal, dir) = journal("skiptaken");
        let first = journal.capture(1, "a.txt", Some(b"a")).unwrap();
        let second = journal.capture(2, "b.txt", Some(b"b")).unwrap();
        assert_eq!(journal.last_live().unwrap().id, second.id);
        journal.mark_undone(&second.id).unwrap();
        assert_eq!(journal.last_live().unwrap().id, first.id);
        journal.mark_undone(&first.id).unwrap();
        assert!(journal.last_live().is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_already_undone_entry_cannot_be_undone_again() {
        let (mut journal, dir) = journal("twice");
        let entry = journal.capture(1, "a.txt", Some(b"a")).unwrap();
        journal.mark_undone(&entry.id).unwrap();
        assert!(journal.restore_plan(&entry.id).unwrap_err().contains("already"));
        // And the mark survives a reload, so a second run of the app cannot undo it either.
        let reopened = Journal::open(&dir, DEFAULT_LIMIT).unwrap();
        assert!(reopened.restore_plan(&entry.id).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn contents_that_have_changed_since_are_refused_rather_than_restored() {
        let (mut journal, dir) = journal("corrupt");
        let entry = journal.capture(1, "a.txt", Some(b"the good words")).unwrap();
        let Previous::Content { blob, .. } = &entry.previous else { panic!("expected content") };
        // Same length, different bytes, so this tests the hash rather than the size check.
        std::fs::write(dir.join(blob), b"the BAD words!").unwrap();
        let error = journal.restore_plan(&entry.id).unwrap_err();
        assert!(error.contains("changed"), "{}", error);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_oldest_entries_fall_off_the_end_and_say_so() {
        let dir = temp("prune");
        let mut journal = Journal::open(&dir, 3).unwrap();
        for step in 0..5 {
            journal.capture(step, &format!("f{}.txt", step), Some(b"x")).unwrap();
        }
        assert_eq!(journal.len(), 3, "the journal grew past its limit");
        assert_eq!(journal.entries()[0].seq, 3);
        // The files are gone too, not merely forgotten.
        let blobs: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".blob"))
            .collect();
        assert_eq!(blobs.len(), 3, "{:?}", blobs);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_sequence_survives_a_restart_so_entries_cannot_be_overwritten() {
        let dir = temp("seq");
        {
            let mut journal = Journal::open(&dir, DEFAULT_LIMIT).unwrap();
            journal.capture(1, "a.txt", Some(b"a")).unwrap();
            journal.capture(2, "b.txt", Some(b"b")).unwrap();
        }
        let mut journal = Journal::open(&dir, DEFAULT_LIMIT).unwrap();
        let third = journal.capture(3, "c.txt", Some(b"c")).unwrap();
        assert_eq!(third.seq, 3, "a restart reused a sequence number");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_memory_journal_records_nothing_and_is_only_for_tests() {
        let mut journal = Journal::memory();
        let entry = journal.capture(1, "a.txt", Some(b"a")).unwrap();
        assert_eq!(entry.seq, 1);
        assert_eq!(journal.last_live().unwrap().id, entry.id);
    }
}
