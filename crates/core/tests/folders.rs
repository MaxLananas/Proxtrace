//! Deleting a file or a folder, from the kernel's side.
//!
//! Since 1.10.0 there is one act and not three (O-14): `fs.delete` takes a file, or a folder with `expect` — the number
//! of entries the caller believes are below it. The amount of ceremony grows with the target rather than with the tool,
//! and these tests are about what that ceremony says and what the record holds, not only about what is on the disk.
//!
//! A real folder on a real disk, rather than the map of files the other kernel tests use: a folder delete is a walk, and
//! a walk has to see folders as entries.

use proxtrace_core::audit::{Chain, Sink};
use proxtrace_core::jail::Jail;
use proxtrace_core::kernel::{Kernel, KernelError, LocalFs};
use proxtrace_core::policy::{Cap, Grant, Policy};
use proxtrace_core::session::State;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Notebook {
    lines: Arc<Mutex<Vec<String>>>,
}

impl Sink for Notebook {
    fn append(&mut self, line: &str) -> Result<(), String> {
        self.lines.lock().unwrap().push(line.to_string());
        Ok(())
    }
    fn flush(&mut self) -> Result<(), String> {
        Ok(())
    }
}

impl Notebook {
    fn said(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }
}

/// A folder with a name of its own under the system temp folder, removed when the test ends.
struct Desk {
    root: PathBuf,
}

impl Desk {
    fn new(name: &str) -> Desk {
        let root = std::env::temp_dir().join(format!("proxtrace-folders-{}-{}", name, proxtrace_server_now()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Desk { root }
    }

    fn make(&self, relative: &str, bytes: &str) -> PathBuf {
        let path = self.root.join(relative.replace('\\', "/"));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn folder(&self, relative: &str) -> PathBuf {
        let path = self.root.join(relative.replace('\\', "/"));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn there(&self, relative: &str) -> bool {
        self.root.join(relative.replace('\\', "/")).exists()
    }

    fn kernel(&self, policy: Policy, notebook: Notebook) -> Kernel {
        let root = std::fs::canonicalize(&self.root).unwrap().to_string_lossy().to_string();
        let mut kernel = Kernel::new(
            Jail::new(root, false),
            policy,
            Chain::new(Box::new(notebook)),
            Box::new(LocalFs),
            500,
        );
        kernel.set_state(State::Admitted);
        kernel
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn proxtrace_server_now() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn deleting() -> Policy {
    Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write).allowing(Cap::Delete)
}

const NOW: u64 = 1_700_000_000_000;

#[test]
fn a_file_goes_and_the_answer_says_how_many_bytes_went() {
    let desk = Desk::new("file");
    desk.make("notes.md", "hello");
    let notebook = Notebook::default();
    let mut kernel = desk.kernel(deleting(), notebook.clone());

    let gone = kernel.delete(NOW, "notes.md", None).expect("one file");
    assert_eq!((gone.files, gone.folders, gone.bytes), (1, 0, 5));
    assert!(!desk.there("notes.md"));
    assert!(notebook.said().iter().any(|line| line.contains("delete.done")), "{:?}", notebook.said());
}

#[test]
fn an_empty_folder_goes_with_expect_zero_and_a_full_one_without_expect_is_refused_with_the_count() {
    let desk = Desk::new("expect");
    desk.folder("empty");
    let notebook = Notebook::default();
    let mut kernel = desk.kernel(deleting(), notebook.clone());

    let gone = kernel.delete(NOW, "empty", Some(0)).expect("expect 0 is how an empty folder is said");
    assert_eq!((gone.files, gone.folders), (0, 1));
    assert!(!desk.there("empty"));

    // Without the count there is no delete, and the refusal hands back the number so the next call can use it.
    desk.make("full/notes.md", "hello");
    desk.make("full/more.md", "hello again");
    match kernel.delete(NOW, "full", None) {
        Err(KernelError::Refused { code, detail }) => {
            assert_eq!(code, "px1.fs.expect");
            assert!(detail.contains("2 entries"), "{}", detail);
            assert!(detail.contains("2 files"), "{}", detail);
            assert!(detail.contains("expect"), "the way forward was not named: {}", detail);
        }
        other => panic!("{:?}", other),
    }
    assert!(desk.there("full/notes.md"), "a refused act took a file with it");
}

#[test]
fn expect_on_a_file_is_refused_rather_than_ignored() {
    let desk = Desk::new("expect-file");
    desk.make("notes.md", "hello");
    let mut kernel = desk.kernel(deleting(), Notebook::default());

    // A caller that sends a count for a file believes it is looking at a folder. That belief costs a refusal, not a
    // delete of whatever happens to be there.
    match kernel.delete(NOW, "notes.md", Some(1)) {
        Err(KernelError::Refused { code, .. }) => assert_eq!(code, "px1.fs.not_a_folder"),
        other => panic!("{:?}", other),
    }
    assert!(desk.there("notes.md"));
}

#[test]
fn the_workspace_itself_is_not_something_a_session_deletes() {
    let desk = Desk::new("root");
    desk.make("notes.md", "mine");
    let mut kernel = desk.kernel(deleting(), Notebook::default());

    // `.` and the empty path are the same place as far as the jail is concerned, and both are refused. What matters is
    // that neither reaches the disk: a session that could delete its own root would delete the folder a person chose.
    for path in [".", ""] {
        match kernel.delete(NOW, path, Some(1)) {
            Err(KernelError::Refused { code, .. }) => assert_eq!(code, "px1.fs.root", "{}", path),
            other => panic!("{}: {:?}", path, other),
        }
    }
    assert!(desk.there("notes.md"));
}

#[test]
fn a_folder_delete_refuses_a_count_that_is_not_what_is_there_and_names_both_numbers() {
    let desk = Desk::new("count");
    desk.make("demo/a.txt", "a");
    desk.make("demo/b.txt", "bb");
    desk.make("demo/deeper/c.txt", "ccc");
    let notebook = Notebook::default();
    let mut kernel = desk.kernel(deleting(), notebook.clone());

    // Three files and one folder below `demo`: four entries, not three and not five.
    let refusal = kernel.delete(NOW, "demo", Some(3)).unwrap_err();
    match &refusal {
        KernelError::Refused { code, detail } => {
            assert_eq!(*code, "px1.fs.count_mismatch");
            assert!(detail.contains("you said 3 entries"), "{}", detail);
            assert!(detail.contains("there are 4"), "{}", detail);
            assert!(detail.contains("3 files and 1 folder"), "{}", detail);
        }
        other => panic!("{:?}", other),
    }
    assert!(desk.there("demo/a.txt"), "a refused act deleted something");

    // Four entries below `demo` were what `expect` counted, and five things went: the four plus `demo` itself.
    let gone = kernel.delete(NOW, "demo", Some(4)).expect("four entries, four gone");
    assert_eq!((gone.files, gone.folders), (3, 2));
    assert_eq!(gone.bytes, 1 + 2 + 3);
    assert!(!desk.there("demo"), "the folder is still there");
}

#[test]
fn every_file_that_went_is_written_down_before_it_goes() {
    let desk = Desk::new("record");
    desk.make("demo/a.txt", "a");
    desk.make("demo/deeper/c.txt", "ccc");
    let notebook = Notebook::default();
    let mut kernel = desk.kernel(deleting(), notebook.clone());

    kernel.delete(NOW, "demo", Some(3)).unwrap();
    let said = notebook.said();
    // One intent line per file, and one line for the folder saying how much: a record that says "a folder went" and
    // cannot say what was in it is the one thing the record exists to answer.
    assert!(said.iter().any(|line| line.contains("delete.intent") && line.contains("a.txt")), "{:?}", said);
    assert!(said.iter().any(|line| line.contains("delete.intent") && line.contains("c.txt")), "{:?}", said);
    assert!(said.iter().any(|line| line.contains("delete.done") && line.contains("2 files")), "{:?}", said);
    // Every intent comes before the done it belongs to, which is the promise: nothing happens before it is written.
    let intent = said.iter().position(|line| line.contains("a.txt")).unwrap();
    let done = said
        .iter()
        .position(|line| line.contains("delete.done") && line.contains("a.txt"))
        .unwrap();
    assert!(intent < done);
}

#[test]
fn a_rule_that_is_not_an_allow_stops_the_walk_before_anything_is_deleted() {
    let desk = Desk::new("grant");
    desk.make("demo/a.txt", "a");
    desk.make("demo/docs/readme.md", "keep me");
    let mut policy = deleting();
    policy.grants.push(Grant { path: "demo/docs".to_string(), read: true, write: false });
    let mut kernel = desk.kernel(policy, Notebook::default());

    let refusal = kernel.delete(NOW, "demo", Some(3)).unwrap_err();
    match refusal {
        KernelError::Refused { code, detail } => {
            assert_eq!(code, "px1.policy.denied");
            assert!(detail.contains("demo\\docs"), "the path was not named: {}", detail);
        }
        other => panic!("{:?}", other),
    }
    assert!(desk.there("demo/docs/readme.md"), "the protected file went anyway");
    assert!(desk.there("demo/a.txt"), "a file outside the protected path went anyway");
}

#[cfg(unix)]
#[test]
fn a_link_inside_the_folder_stops_the_whole_act_rather_than_being_followed() {
    let desk = Desk::new("link");
    desk.make("demo/a.txt", "a");
    desk.folder("demo/deeper");
    let outside = desk.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("precious.txt"), "not yours").unwrap();
    std::os::unix::fs::symlink(&outside, desk.root.join("demo/deeper/link")).unwrap();

    let mut kernel = desk.kernel(deleting(), Notebook::default());

    let refusal = kernel.delete(NOW, "demo", Some(3)).unwrap_err();
    match refusal {
        KernelError::LinkRefused(detail) => assert!(detail.contains("link"), "{}", detail),
        other => panic!("{:?}", other),
    }
    assert!(desk.there("outside/precious.txt"), "the link was followed out of the folder");
    assert!(desk.there("demo/a.txt"), "a refused act deleted something");
}

#[test]
fn a_delete_row_that_is_not_allowed_is_refused_with_the_policy_code() {
    let desk = Desk::new("denied");
    desk.make("demo/a.txt", "a");
    let mut policy = Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write);
    let mut kernel = desk.kernel(std::mem::replace(&mut policy, Policy::deny_all()), Notebook::default());

    // One row now covers both sizes of act, so the row is the whole of the decision — the count is the ceremony on top.
    match kernel.delete(NOW, "demo", Some(1)) {
        Err(KernelError::Denied(_)) => {}
        other => panic!("{:?}", other),
    }
    assert!(desk.there("demo/a.txt"));
}
