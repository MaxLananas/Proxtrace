//! A path with its own read and write, from the kernel's side.
//!
//! The policy tests say which decision a path gets. This file says the decision is the one the kernel acts on: a write
//! the policy refuses for a folder is refused with the policy's code and the file is untouched, and a write the policy
//! allows inside that same folder goes through even when writing is off everywhere else. Two directions, because a
//! rule that only works in the tightening direction is half a rule.

use proxtrace_core::audit::{Chain, Sink};
use proxtrace_core::jail::Jail;
use proxtrace_core::kernel::{Kernel, Platform};
use proxtrace_core::policy::{Cap, Grant, Policy};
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

/// A folder on a machine that is not this one: `docs/` and `src/` exist as files would, and nothing touches a disk.
struct AWorkspace {
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
}

impl Platform for AWorkspace {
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

fn kernel_with(policy: Policy) -> Kernel {
    let mut files = BTreeMap::new();
    files.insert(format!("{}\\notes.txt", ROOT), b"mine".to_vec());
    files.insert(format!("{}\\docs\\readme.md", ROOT), b"the docs".to_vec());
    files.insert(format!("{}\\docs\\drafts\\one.md", ROOT), b"a draft".to_vec());
    let mut kernel = Kernel::new(
        Jail::new(ROOT, true),
        policy,
        Chain::new(Box::new(Quiet)),
        Box::new(AWorkspace { files: Arc::new(Mutex::new(files)) }),
        500,
        proxtrace_journal::Journal::memory(),
    );
    kernel.set_state(State::Admitted);
    kernel
}

fn readable_and_writable() -> Policy {
    Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write).allowing(Cap::Delete)
}

#[test]
fn a_folder_turned_read_only_refuses_a_write_inside_it_and_nowhere_else() {
    let mut policy = readable_and_writable();
    policy.grants.push(Grant { path: "docs".to_string(), read: true, write: false });
    let mut kernel = kernel_with(policy);

    // The rest of the folder is as it was.
    kernel.write(1_000, "notes.txt", b"changed").expect("writing outside the granted path is still allowed");
    // And inside it, the write is refused by the policy, with the policy's code rather than the jail's.
    let refused = kernel.write(1_001, "docs/readme.md", b"changed").unwrap_err();
    assert_eq!(refused.code(), "px1.policy.denied");
    assert_eq!(kernel.read(1_002, "docs/readme.md").unwrap(), b"the docs", "the file was changed anyway");
    // Deleting follows writing: the same folder cannot be erased out from under the rule.
    let refused = kernel.delete(1_003, "docs/readme.md").unwrap_err();
    assert_eq!(refused.code(), "px1.policy.denied");
}

#[test]
fn a_folder_can_be_opened_for_writing_inside_a_session_that_cannot_write() {
    let mut policy = Policy::deny_all().allowing(Cap::Read);
    policy.grants.push(Grant { path: "docs/drafts".to_string(), read: true, write: true });
    let mut kernel = kernel_with(policy);

    assert_eq!(
        kernel.write(1_000, "notes.txt", b"changed").unwrap_err().code(),
        "px1.policy.denied",
        "writing was allowed outside the one folder that grants it"
    );
    kernel.write(1_001, "docs/drafts/one.md", b"a better draft").expect("the grant should have been enough");
    // The grant covers what is under it and not its parent.
    assert_eq!(kernel.write(1_002, "docs/readme.md", b"no").unwrap_err().code(), "px1.policy.denied");
}

#[test]
fn the_deeper_grant_is_the_one_the_kernel_acts_on() {
    let mut policy = readable_and_writable();
    policy.grants.push(Grant { path: "docs".to_string(), read: true, write: false });
    policy.grants.push(Grant { path: "docs/drafts".to_string(), read: true, write: true });
    let mut kernel = kernel_with(policy);

    assert_eq!(kernel.write(1_000, "docs/readme.md", b"no").unwrap_err().code(), "px1.policy.denied");
    kernel.write(1_001, "docs/drafts/one.md", b"yes").expect("the deeper grant should win");
}

#[test]
fn a_path_that_climbs_out_of_a_read_only_folder_is_still_refused_by_the_jail() {
    let mut policy = readable_and_writable();
    policy.grants.push(Grant { path: "docs".to_string(), read: true, write: false });
    let mut kernel = kernel_with(policy);
    // Spelling the same file a different way does not get around the rule, and the refusal is the jail's, because
    // climbing out is a different thing from disagreeing with a policy.
    let refused = kernel.write(1_000, "docs/../docs/readme.md", b"changed").unwrap_err();
    assert_eq!(refused.code(), "px1.policy.denied");
    let outside = kernel.write(1_001, "../../something.txt", b"changed").unwrap_err();
    assert_eq!(outside.code(), "px1.jail.parent_escape");
}
