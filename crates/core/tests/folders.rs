//! Deleting a folder, from the kernel's side (O-8).
//!
//! Three promises collide at this feature and the collision is the whole design: every change is recorded before it
//! happens, nothing is taken back afterwards, and a path that leaves the folder is refused. So these tests are about
//! what the answer says and what the record holds, not only about what is on the disk afterwards.
//!
//! A real folder on a real disk, rather than the map of files the other kernel tests use: a tree delete is a walk, and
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
fn an_empty_folder_goes_and_one_with_something_in_it_is_refused_with_the_count() {
    let desk = Desk::new("rmdir");
    desk.folder("empty");
    let notebook = Notebook::default();
    let mut kernel = desk.kernel(deleting(), notebook.clone());

    assert_eq!(kernel.remove_dir(NOW, "empty"), Ok(()));
    assert!(!desk.there("empty"), "the empty folder is still there");
    assert!(notebook.said().iter().any(|line| line.contains("rmdir.done")), "{:?}", notebook.said());

    // A folder with one thing in it is not a folder this act touches — and the refusal says how many, because "no"
    // and "no, there are three" lead an agent to different next moves.
    desk.make("full/notes.md", "hello");
    desk.make("full/more.md", "hello again");
    let refusal = kernel.remove_dir(NOW, "full").unwrap_err();
    match &refusal {
        KernelError::Refused { code, detail } => {
            assert_eq!(*code, "px1.fs.not_empty");
            assert!(detail.contains("2 entries"), "{}", detail);
            assert!(detail.contains("fs.delete_tree"), "the way forward was not named: {}", detail);
        }
        other => panic!("{:?}", other),
    }
    assert!(desk.there("full/notes.md"), "a refused act took a file with it");
}

#[test]
fn the_workspace_itself_is_not_something_a_session_deletes() {
    let desk = Desk::new("root");
    desk.make("notes.md", "mine");
    let notebook = Notebook::default();
    let mut kernel = desk.kernel(deleting(), notebook);

    // `.` and the empty path are the same place as far as the jail is concerned, and both are refused. What matters is
    // that neither reaches the disk: a session that could delete its own root would delete the folder a person chose.
    for path in [".", ""] {
        assert!(kernel.remove_dir(NOW, path).is_err(), "{} was accepted", path);
    }
    assert!(desk.there("notes.md"));
}

#[test]
fn a_tree_delete_refuses_a_count_that_is_not_what_is_there_and_names_both_numbers() {
    let desk = Desk::new("count");
    desk.make("demo/a.txt", "a");
    desk.make("demo/b.txt", "bb");
    desk.make("demo/deeper/c.txt", "ccc");
    let mut policy = deleting();
    policy.allow.insert(Cap::DeleteTree);
    let notebook = Notebook::default();
    let mut kernel = desk.kernel(policy, notebook.clone());

    // Three files and one folder below `demo`: four entries, not three and not five.
    let refusal = kernel.delete_tree(NOW, "demo", 3).unwrap_err();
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

    let gone = kernel.delete_tree(NOW, "demo", 4).expect("four entries, four gone");
    assert_eq!((gone.files, gone.folders), (3, 1));
    assert_eq!(gone.bytes, 1 + 2 + 3);
    assert!(!desk.there("demo"), "the folder is still there");
}

#[test]
fn every_file_that_went_is_written_down_before_it_goes() {
    let desk = Desk::new("record");
    desk.make("demo/a.txt", "a");
    desk.make("demo/deeper/c.txt", "ccc");
    let mut policy = deleting();
    policy.allow.insert(Cap::DeleteTree);
    let notebook = Notebook::default();
    let mut kernel = desk.kernel(policy, notebook.clone());

    kernel.delete_tree(NOW, "demo", 3).unwrap();
    let said = notebook.said();
    // One intent line per file, and the tree's own line saying how much: a record that says "a folder went" and cannot
    // say what was in it is the one thing the record exists to answer.
    assert!(said.iter().any(|line| line.contains("delete.intent") && line.contains("a.txt")), "{:?}", said);
    assert!(said.iter().any(|line| line.contains("delete.intent") && line.contains("c.txt")), "{:?}", said);
    assert!(said.iter().any(|line| line.contains("delete_tree.done") && line.contains("2 files")), "{:?}", said);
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
    policy.allow.insert(Cap::DeleteTree);
    policy.grants.push(Grant { path: "demo/docs".to_string(), read: true, write: false });
    let notebook = Notebook::default();
    let mut kernel = desk.kernel(policy, notebook);

    let refusal = kernel.delete_tree(NOW, "demo", 3).unwrap_err();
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

    let mut policy = deleting();
    policy.allow.insert(Cap::DeleteTree);
    let mut kernel = desk.kernel(policy, Notebook::default());

    let refusal = kernel.delete_tree(NOW, "demo", 3).unwrap_err();
    match refusal {
        KernelError::LinkRefused(detail) => assert!(detail.contains("link"), "{}", detail),
        other => panic!("{:?}", other),
    }
    assert!(desk.there("outside/precious.txt"), "the link was followed out of the folder");
    assert!(desk.there("demo/a.txt"), "a refused act deleted something");
}

#[test]
fn a_delete_tree_row_that_is_not_allowed_is_refused_with_the_policy_code() {
    let desk = Desk::new("denied");
    desk.make("demo/a.txt", "a");
    let mut kernel = desk.kernel(deleting(), Notebook::default());

    // `delete` is allowed and `delete_tree` is not, which is the whole point of it being its own row.
    match kernel.delete_tree(NOW, "demo", 1) {
        Err(KernelError::Denied(_)) => {}
        other => panic!("{:?}", other),
    }
    assert!(desk.there("demo/a.txt"));
}

#[test]
fn deleting_a_folder_with_the_file_tool_says_which_two_tools_do_that() {
    let desk = Desk::new("wrong-tool");
    desk.make("demo/a.txt", "a");
    let mut kernel = desk.kernel(deleting(), Notebook::default());

    match kernel.delete(NOW, "demo") {
        Err(KernelError::Refused { code, detail }) => {
            assert_eq!(code, "px1.fs.is_a_folder");
            assert!(detail.contains("fs.rmdir") && detail.contains("fs.delete_tree"), "{}", detail);
        }
        other => panic!("{:?}", other),
    }
    assert!(desk.there("demo/a.txt"));
}
