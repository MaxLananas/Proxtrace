//! Lending a folder, from the kernel's side.
//!
//! The jail tests say a lent path lands where it says and cannot climb out. This file says what the kernel does with
//! one: it is read only, it needs the `lend` row to be on, and a write into it is refused with a code of its own
//! rather than being quietly reported as a policy denial.

use proxtrace_core::audit::{Chain, Sink};
use proxtrace_core::jail::{Jail, Lent};
use proxtrace_core::kernel::{Kernel, KernelError, Platform};
use proxtrace_core::policy::{Cap, Policy};
use proxtrace_core::session::State;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

struct Quiet;

impl Sink for Quiet {
    fn append(&mut self, _line: &str) -> Result<(), String> {
        Ok(())
    }
    fn flush(&mut self) -> Result<(), String> {
        Ok(())
    }
}

/// A machine with two folders on it: the workspace and the one being lent. Nothing here touches a disk, because what
/// is being tested is which of the two the kernel will act in.
struct TwoFolders {
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
}

impl Platform for TwoFolders {
    fn canonical(&self, absolute: &str) -> Result<String, String> {
        Ok(absolute.to_string())
    }
    fn read(&self, absolute: &str) -> Result<Vec<u8>, String> {
        self.files.lock().unwrap().get(absolute).cloned().ok_or_else(|| "not found".to_string())
    }
    fn write(&self, absolute: &str, bytes: &[u8]) -> Result<(), String> {
        self.files.lock().unwrap().insert(absolute.to_string(), bytes.to_vec());
        Ok(())
    }
    fn list(&self, absolute: &str) -> Result<Vec<String>, String> {
        let prefix = format!("{}\\", absolute);
        let mut names: Vec<String> = self
            .files
            .lock()
            .unwrap()
            .keys()
            .filter_map(|key| key.strip_prefix(&prefix).map(|rest| rest.to_string()))
            .collect();
        names.sort();
        Ok(names)
    }
}

const ROOT: &str = "C:\\Users\\owner\\workspace";
const LENT: &str = "D:\\paperwork\\invoices";

fn kernel_with(lend_allowed: bool) -> Kernel {
    let mut files = BTreeMap::new();
    files.insert(format!("{}\\notes.txt", ROOT), b"mine".to_vec());
    files.insert(format!("{}\\march.pdf", LENT), b"%PDF-1.4 fake".to_vec());
    let jail = Jail::new(ROOT, true).with_lent(vec![Lent { name: "invoices".to_string(), root: LENT.to_string() }]);
    // Writing is on in both worlds, so the write refusal below is never a policy refusal in disguise.
    let mut policy = Policy::first_session().allowing(Cap::Write).allowing(Cap::Delete);
    if lend_allowed {
        policy = policy.allowing(Cap::Lend);
    }
    let mut kernel = Kernel::new(
        jail,
        policy,
        Chain::new(Box::new(Quiet)),
        Box::new(TwoFolders { files: Arc::new(Mutex::new(files)) }),
        500,
        proxtrace_journal::Journal::memory(),
    );
    kernel.set_state(State::Admitted);
    kernel
}

#[test]
fn a_lent_file_can_be_read_and_listed_when_the_lend_row_is_on() {
    let mut kernel = kernel_with(true);
    assert_eq!(kernel.read(1_000, "@invoices/march.pdf").unwrap(), b"%PDF-1.4 fake");
    assert_eq!(kernel.list(1_001, "@invoices").unwrap(), vec!["march.pdf".to_string()]);
    // And the workspace is unaffected by any of it.
    assert_eq!(kernel.read(1_002, "notes.txt").unwrap(), b"mine");
}

#[test]
fn a_lent_file_cannot_be_written_even_when_lending_is_allowed_and_writing_is_allowed() {
    let mut kernel = kernel_with(true);
    // Writing inside the workspace is fine, so the refusal below is about the folder and not about the session.
    kernel.write(1_000, "notes.txt", b"changed").expect("a workspace write should be allowed");
    assert_eq!(
        kernel.write(1_001, "@invoices/march.pdf", b"gone").unwrap_err(),
        KernelError::LentReadOnly
    );
    assert_eq!(KernelError::LentReadOnly.code(), "px1.jail.lent_read_only");
    // Nothing was deleted, and no folder was made in somebody else's paperwork.
    assert_eq!(kernel.delete(1_002, "@invoices/march.pdf").unwrap_err(), KernelError::LentReadOnly);
    assert_eq!(kernel.make_dir(1_003, "@invoices/notes").unwrap_err(), KernelError::LentReadOnly);
}

#[test]
fn with_the_lend_row_denied_the_folder_is_not_readable() {
    // `first_session` allows reading and nothing else, so this is the default state of a new app: the folder is lent,
    // and the agent still cannot see it until a person turns the row on.
    let mut kernel = kernel_with(false);
    assert_eq!(
        kernel.read(1_000, "@invoices/march.pdf").unwrap_err(),
        KernelError::Denied("policy does not allow this")
    );
    // The workspace is still readable, which is what makes the difference a decision rather than an outage.
    assert!(kernel.read(1_001, "notes.txt").is_ok());
}

#[test]
fn a_name_nobody_lent_is_refused_with_its_own_code() {
    let mut kernel = kernel_with(true);
    let err = kernel.read(1_000, "@taxes/2024.pdf").unwrap_err();
    assert_eq!(err.code(), "px1.jail.unknown_lend");
}

/// A move is a write to two paths, so the lending rule applies twice: a lent folder can be the place a file is read
/// from but never the place it is renamed into or out of.
#[test]
fn a_file_cannot_be_moved_into_or_out_of_a_lent_folder() {
    let mut kernel = kernel_with(true);
    kernel.write(1_000, "notes.txt", b"mine").ok();
    // Out of the workspace and into somebody else's paperwork.
    assert_eq!(
        kernel.move_file(1_001, "notes.txt", "@invoices/notes.txt").unwrap_err(),
        KernelError::LentReadOnly
    );
    // And back the other way, from the lent folder into the workspace.
    assert_eq!(
        kernel.move_file(1_002, "@invoices/march.pdf", "stolen.pdf").unwrap_err(),
        KernelError::LentReadOnly
    );
    // Neither file moved.
    assert_eq!(kernel.read(1_003, "notes.txt").unwrap(), b"mine");
    assert_eq!(kernel.read(1_004, "@invoices/march.pdf").unwrap(), b"%PDF-1.4 fake");
}
