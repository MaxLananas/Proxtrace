//! Platform tests.
//!
//! The POSIX half runs anywhere and proves the wiring. The Windows half is written so the owner can run one
//! command on the machine that matters and get real information back: junctions, the verbatim prefix, hidden
//! children, and the job object's kill on close.

use proxtrace_core::audit::{Chain, VecSink};
use proxtrace_core::jail::Jail;
use proxtrace_core::kernel::{Kernel, KernelError};
use proxtrace_core::policy::{Cap, Policy};
use proxtrace_core::session::State;
use proxtrace_platform::ThisMachine;

fn kernel_over(root: &str) -> Kernel {
    let chain = Chain::new(Box::new(VecSink::default()));
    let mut kernel = Kernel::new(Jail::new(root, false), Policy::first_session(), chain, Box::new(ThisMachine), 100,
        proxtrace_journal::Journal::memory());
    kernel.set_state(State::Admitted);
    kernel
}

fn writable_kernel(root: &str) -> Kernel {
    let policy = Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write);
    let chain = Chain::new(Box::new(VecSink::default()));
    let mut kernel = Kernel::new(Jail::new(root, false), policy, chain, Box::new(ThisMachine), 100,
        proxtrace_journal::Journal::memory());
    kernel.set_state(State::Admitted);
    kernel
}

#[test]
fn the_kernel_runs_through_the_real_platform() {
    let base = std::env::temp_dir().join(format!("proxtrace-platform-{}", std::process::id()));
    let root = base.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("hello.txt"), b"through the real machine").unwrap();

    let canonical = std::fs::canonicalize(&root).unwrap().to_string_lossy().to_string();
    let mut kernel = kernel_over(&canonical);
    assert_eq!(kernel.read(1, "hello.txt").unwrap(), b"through the real machine");

    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn the_kernel_writes_inside_the_workspace() {
    let base = std::env::temp_dir().join(format!("proxtrace-write-{}", std::process::id()));
    let root = base.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let canonical = std::fs::canonicalize(&root).unwrap().to_string_lossy().to_string();

    let mut kernel = writable_kernel(&canonical);
    kernel.write(1, "notes\\today.txt", b"first").unwrap();
    assert_eq!(kernel.read(2, "notes\\today.txt").unwrap(), b"first");

    // A second write replaces, rather than appending or leaving a temporary behind.
    kernel.write(3, "notes\\today.txt", b"second").unwrap();
    assert_eq!(kernel.read(4, "notes\\today.txt").unwrap(), b"second");
    let entries: Vec<String> = std::fs::read_dir(root.join("notes")).unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(entries, vec!["today.txt".to_string()], "a temporary file was left behind: {:?}", entries);

    std::fs::remove_dir_all(&base).ok();
}

/// A write through a link must not land outside, and must not leave damage behind.
#[test]
#[cfg(unix)]
fn a_write_through_a_link_is_refused() {
    let base = std::env::temp_dir().join(format!("proxtrace-write-escape-{}", std::process::id()));
    let root = base.join("ws");
    let outside = base.join("outside");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("escape")).unwrap();

    let canonical = std::fs::canonicalize(&root).unwrap().to_string_lossy().to_string();
    let mut kernel = writable_kernel(&canonical);

    assert_eq!(kernel.write(1, "escape\\pwned.txt", b"owned").unwrap_err(), KernelError::OutsideRoot);
    assert!(!outside.join("pwned.txt").exists(), "the write escaped the workspace");

    std::fs::remove_dir_all(&base).ok();
}

/// The attack the lexical half cannot see. A link that passes the folder line and resolves outside it.
#[test]
#[cfg(unix)]
fn a_link_out_of_the_workspace_is_refused_by_the_real_platform() {
    let base = std::env::temp_dir().join(format!("proxtrace-escape-{}", std::process::id()));
    let root = base.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("inside.txt"), b"fine").unwrap();
    std::os::unix::fs::symlink("/etc/hostname", root.join("outside.txt")).unwrap();

    let canonical = std::fs::canonicalize(&root).unwrap().to_string_lossy().to_string();
    let mut kernel = kernel_over(&canonical);

    assert_eq!(kernel.read(1, "inside.txt").unwrap(), b"fine");
    assert_eq!(kernel.read(2, "outside.txt").unwrap_err(), KernelError::OutsideRoot);

    std::fs::remove_dir_all(&base).ok();
}

#[cfg(windows)]
mod windows {
    use super::*;
    use proxtrace_core::kernel::GuardedError;
    use proxtrace_platform::limits::JobLimits;
    use proxtrace_platform::sys;

    fn temp(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("proxtrace-{}-{}", name, std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// A junction is the Windows shape of the same attack, and it does not need a developer mode symlink.
    #[test]
    fn a_junction_out_of_the_workspace_is_refused() {
        let base = temp("junction");
        let root = base.join("ws");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("inside.txt"), b"fine").unwrap();

        let link = root.join("escape");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg("C:\\Windows")
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !made {
            // Junctions can be blocked by policy on managed machines. Not a failure of the app.
            eprintln!("skipping: this machine refused to create a junction");
            std::fs::remove_dir_all(&base).ok();
            return;
        }

        let canonical = std::fs::canonicalize(&root).unwrap().to_string_lossy().to_string();
        let mut kernel = kernel_over(&canonical);
        assert_eq!(kernel.read(1, "inside.txt").unwrap(), b"fine");
        assert_eq!(kernel.read(2, "escape\\win.ini").unwrap_err(), KernelError::OutsideRoot);

        std::fs::remove_dir_all(&base).ok();
    }

    /// The resolved path must arrive without the verbatim prefix, or every comparison against the root fails.
    #[test]
    fn the_final_path_has_no_verbatim_prefix() {
        let base = temp("verbatim");
        std::fs::write(base.join("a.txt"), b"x").unwrap();
        let resolved = sys::final_path(&base.join("a.txt").to_string_lossy()).unwrap();
        assert!(!resolved.starts_with(r"\\?\"), "the prefix survived: {}", resolved);
        assert!(resolved.to_lowercase().ends_with("a.txt"));

        // A directory resolves too, which is what the listing path needs.
        let dir = sys::final_path(&base.to_string_lossy()).unwrap();
        assert!(!dir.starts_with(r"\\?\"));
        std::fs::remove_dir_all(&base).ok();
    }

    fn junction(link: &std::path::Path, target: &std::path::Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    /// The write side of the same attack. A junction points outside the workspace, and nothing must appear
    /// through it. The outside directory is one we own, so a failure here is visible rather than silently
    /// landing somewhere we cannot see.
    #[test]
    fn a_write_through_a_junction_never_lands_outside() {
        let base = temp("write-junction");
        let root = base.join("ws");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("precious.txt"), b"do not touch").unwrap();

        if !junction(&root.join("escape"), &outside) {
            eprintln!("skipping: this machine refused to create a junction");
            std::fs::remove_dir_all(&base).ok();
            return;
        }

        let canonical = std::fs::canonicalize(&root).unwrap().to_string_lossy().to_string();
        let mut kernel = writable_kernel(&canonical);

        // Creating a new file through the link.
        assert_eq!(kernel.write(1, "escape\\pwned.txt", b"owned").unwrap_err(), KernelError::OutsideRoot);
        assert!(!outside.join("pwned.txt").exists(), "a new file escaped the workspace");

        // Replacing an existing file through the link.
        let err = kernel.write(2, "escape\\precious.txt", b"overwritten").unwrap_err();
        assert_eq!(err, KernelError::OutsideRoot);
        assert_eq!(std::fs::read(outside.join("precious.txt")).unwrap(), b"do not touch", "a file outside was modified");

        std::fs::remove_dir_all(&base).ok();
    }

    /// A normal write, through the real platform, replaces the file and leaves no temporary behind.
    #[test]
    fn a_write_inside_creates_and_then_replaces() {
        let base = temp("write-inside");
        let root = base.join("ws");
        std::fs::create_dir_all(&root).unwrap();
        let canonical = std::fs::canonicalize(&root).unwrap().to_string_lossy().to_string();
        let mut kernel = writable_kernel(&canonical);

        kernel.write(1, "a.txt", b"first").unwrap();
        assert_eq!(kernel.read(2, "a.txt").unwrap(), b"first");
        kernel.write(3, "a.txt", b"second").unwrap();
        assert_eq!(kernel.read(4, "a.txt").unwrap(), b"second");

        let leftovers: Vec<String> = std::fs::read_dir(&root).unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("proxtrace-"))
            .collect();
        assert!(leftovers.is_empty(), "temporary files left behind: {:?}", leftovers);

        std::fs::remove_dir_all(&base).ok();
    }

    /// The closure contract of a guarded read: the resolved path is shown to the check, and a refusal returns
    /// no bytes even though the file itself was perfectly readable.
    #[test]
    fn a_guarded_read_checks_the_resolved_path_before_returning_bytes() {
        let base = temp("guarded");
        let file = base.join("a.txt");
        std::fs::write(&file, b"hello").unwrap();
        let path = file.to_string_lossy().to_string();

        assert_eq!(sys::read_guarded(&path, &|_| true).unwrap(), b"hello");

        let err = sys::read_guarded(&path, &|resolved| {
            assert!(resolved.to_lowercase().ends_with("a.txt"), "resolved to {}", resolved);
            false
        })
        .unwrap_err();
        assert_eq!(err, GuardedError::Outside);

        std::fs::remove_dir_all(&base).ok();
    }

    /// The one window rule, as an assertion. A console child that was not hidden would show up here.
    #[test]
    fn children_own_no_visible_window() {
        sys::suppress_crash_dialogs().unwrap();
        let mut children = Vec::new();
        for _ in 0..5 {
            let mut command = std::process::Command::new("cmd");
            command.args(["/C", "ping -n 3 127.0.0.1 > NUL"]);
            command.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
            sys::hide(&mut command);
            children.push(command.spawn().expect("spawn"));
        }
        let intruders = sys::window_intruders(&[std::process::id()]).unwrap();
        for child in &mut children {
            let _ = child.kill();
            let _ = child.wait();
        }
        assert!(intruders.is_empty(), "a child owned a visible window: {:?}", intruders);
    }

    /// A child must not outlive the app. Closing the job handle is the whole mechanism.
    #[test]
    fn a_child_dies_when_the_job_closes() {
        let limits = JobLimits::default();
        let job = sys::Job::new(&limits).unwrap();
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "ping -n 30 127.0.0.1 > NUL"]);
        sys::hide(&mut command);
        let mut child = command.spawn().expect("spawn");
        job.assign(&child).unwrap();
        let pid_alive = |child: &mut std::process::Child| child.try_wait().map(|s| s.is_none()).unwrap_or(false);
        assert!(pid_alive(&mut child));
        drop(job);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!pid_alive(&mut child), "the child survived the job");
        let _ = child.kill();
        let _ = child.wait();
    }

    /// A runaway child is stopped by the job rather than by the app noticing: the memory ceiling is the system's, so a
    /// program that allocates in a loop dies whether or not anybody is watching the screen. Sixty four megabytes is
    /// small enough that the child reaches it at once and large enough that starting up does not trip it.
    #[test]
    fn a_child_that_allocates_without_end_is_stopped_by_the_ceiling() {
        let limits = JobLimits { memory_bytes: Some(64 << 20), job_memory_bytes: Some(128 << 20), ..Default::default() };
        let job = sys::Job::new(&limits).expect("the system must accept a small ceiling");
        // PowerShell is present on every Windows this runs on; the loop asks for memory until it is refused, and the
        // job refuses it by ending the process.
        let mut command = std::process::Command::new("powershell");
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$a=@(); while($true){ $a += (New-Object byte[] (8MB)) }",
        ]);
        command.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        sys::hide(&mut command);
        let mut child = command.spawn().expect("spawn");
        job.assign(&child).unwrap();

        let mut died = None;
        for step in 0..200 {
            if let Ok(Some(_)) = child.try_wait() {
                died = Some(step);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(died.is_some(), "a child was allowed to allocate past the ceiling");
        let _ = child.kill();
        let _ = child.wait();
    }

    /// The processor share is applied through a union, which is easy to get wrong and silent when wrong.
    #[test]
    fn a_processor_share_is_accepted_by_the_system() {
        let limits = JobLimits { cpu_percent: Some(25), memory_bytes: Some(64 << 20), active_processes: Some(4), ..Default::default() };
        let job = sys::Job::new(&limits).expect("the system must accept a legal limit set");
        assert!(job.peak_memory().is_ok());
    }
}

/// A move through the real platform: the file ends up under the new name, the old name is gone, and one undo puts it
/// back. This is the whole reason the journal grew a move entry rather than two captures — one move is one undo.
#[test]
fn a_move_renames_the_file_and_one_undo_puts_it_back() {
    let base = std::env::temp_dir().join(format!("proxtrace-move-{}", std::process::id()));
    let root = base.join("ws");
    let journal_dir = base.join("journal");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&journal_dir).unwrap();
    std::fs::write(root.join("before.txt"), b"the bytes that travel").unwrap();

    let canonical = std::fs::canonicalize(&root).unwrap().to_string_lossy().to_string();
    let policy = Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write);
    let journal = proxtrace_journal::Journal::open(&journal_dir, 20).unwrap();
    let mut kernel = Kernel::new(
        Jail::new(&canonical, cfg!(windows)),
        policy,
        Chain::new(Box::new(VecSink::default())),
        Box::new(ThisMachine),
        100,
        journal,
    );
    kernel.set_state(State::Admitted);

    kernel.move_file(1, "before.txt", "after.txt").expect("the move should succeed");
    assert!(!root.join("before.txt").exists(), "the old name survived");
    assert_eq!(std::fs::read(root.join("after.txt")).unwrap(), b"the bytes that travel");

    let undone = kernel.undo_last(2).expect("one undo should put the move back");
    assert_eq!(undone.path, "before.txt");
    assert_eq!(std::fs::read(root.join("before.txt")).unwrap(), b"the bytes that travel");
    assert!(!root.join("after.txt").exists(), "the new name survived the undo");

    std::fs::remove_dir_all(&base).ok();
}

/// A move whose destination is already there is refused rather than merging two files into one.
#[test]
fn a_move_onto_a_file_that_exists_is_refused() {
    let base = std::env::temp_dir().join(format!("proxtrace-move-exists-{}", std::process::id()));
    let root = base.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("one.txt"), b"one").unwrap();
    std::fs::write(root.join("two.txt"), b"two").unwrap();

    let canonical = std::fs::canonicalize(&root).unwrap().to_string_lossy().to_string();
    let mut kernel = writable_kernel(&canonical);
    assert_eq!(kernel.move_file(1, "one.txt", "two.txt").unwrap_err(), KernelError::WouldOverwrite);
    assert_eq!(std::fs::read(root.join("one.txt")).unwrap(), b"one");
    assert_eq!(std::fs::read(root.join("two.txt")).unwrap(), b"two");

    std::fs::remove_dir_all(&base).ok();
}

/// An undo that would put a changed file back refuses: a file somebody else has edited since is not the file that was
/// moved, and moving it back would be a lie about what happened.
#[test]
fn an_undo_of_a_move_refuses_when_the_file_has_changed_since() {
    let base = std::env::temp_dir().join(format!("proxtrace-move-changed-{}", std::process::id()));
    let root = base.join("ws");
    let journal_dir = base.join("journal");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&journal_dir).unwrap();
    std::fs::write(root.join("before.txt"), b"original").unwrap();

    let canonical = std::fs::canonicalize(&root).unwrap().to_string_lossy().to_string();
    let policy = Policy::deny_all().allowing(Cap::Read).allowing(Cap::Write);
    let journal = proxtrace_journal::Journal::open(&journal_dir, 20).unwrap();
    let mut kernel = Kernel::new(
        Jail::new(&canonical, cfg!(windows)),
        policy,
        Chain::new(Box::new(VecSink::default())),
        Box::new(ThisMachine),
        100,
        journal,
    );
    kernel.set_state(State::Admitted);
    kernel.move_file(1, "before.txt", "after.txt").unwrap();

    std::fs::write(root.join("after.txt"), b"somebody edited this").unwrap();
    let refused = kernel.undo_last(2).unwrap_err();
    assert!(refused.code().starts_with("px1.journal"), "{}", refused.code());
    assert!(!root.join("before.txt").exists(), "a changed file was put back as if it had not changed");

    std::fs::remove_dir_all(&base).ok();
}
