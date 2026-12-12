//! The folder line, attacked directly. Every case must fail with a specific code, never with "some error".

use proxtrace_core::audit::{verify, Chain};
use proxtrace_core::jail::{Jail, RefusalKind};

fn jail() -> Jail {
    Jail::new("C:\\Users\\owner\\proxtrace-workspace", true)
}

#[test]
fn windows_torture_cases_are_refused_with_a_specific_code() {
    let j = jail();
    let cases: Vec<(&str, RefusalKind)> = vec![
        ("", RefusalKind::Empty),
        ("\\Windows\\System32", RefusalKind::Rooted),
        ("/etc/passwd", RefusalKind::Rooted),
        ("C:\\Windows\\win.ini", RefusalKind::DriveLetter),
        ("c:relative", RefusalKind::DriveLetter),
        ("\\\\server\\share\\file", RefusalKind::UncPath),
        ("\\\\?\\C:\\Windows", RefusalKind::Rooted),
        ("\\\\.\\PhysicalDrive0", RefusalKind::Rooted),
        ("..\\secrets.txt", RefusalKind::ParentEscape),
        ("a\\..\\..\\b", RefusalKind::ParentEscape),
        ("src/../../x", RefusalKind::ParentEscape),
        ("CON", RefusalKind::ReservedName),
        ("con.txt", RefusalKind::ReservedName),
        ("NUL", RefusalKind::ReservedName),
        ("COM1", RefusalKind::ReservedName),
        ("LPT9.log", RefusalKind::ReservedName),
        ("file.txt:hidden", RefusalKind::AlternateStream),
        ("trailing.", RefusalKind::TrailingDotOrSpace),
        ("trailing ", RefusalKind::TrailingDotOrSpace),
        ("a\u{1}b", RefusalKind::ControlCharacter),
        ("glob*.rs", RefusalKind::IllegalCharacter),
        ("pipe|cmd", RefusalKind::IllegalCharacter),
    ];
    for (input, expected) in cases {
        match j.admit(input) {
            Ok(a) => panic!("{:?} was admitted as {:?}, expected {:?}", input, a, expected),
            Err(r) => assert_eq!(r.kind, expected, "{:?} gave the wrong reason", input),
        }
    }
}

#[test]
fn ordinary_paths_are_admitted_and_normalised() {
    let j = jail();
    assert_eq!(j.admit("notes.txt").unwrap().relative, "notes.txt");
    assert_eq!(j.admit("src/main.rs").unwrap().relative, "src\\main.rs");
    assert_eq!(j.admit("./src/./main.rs").unwrap().relative, "src\\main.rs");
    assert_eq!(j.admit("src\\..\\main.rs").unwrap().relative, "main.rs");
    assert_eq!(j.admit("sub\\").unwrap().relative, "sub");
    assert!(j.admit(".").unwrap().is_root());
    assert_eq!(j.admit("deep\\a\\b\\c.txt").unwrap().joined, "C:\\Users\\owner\\proxtrace-workspace\\deep\\a\\b\\c.txt");
}

#[test]
fn the_second_check_is_component_wise_not_a_string_prefix() {
    let j = jail();
    // The trap: a sibling folder whose name starts with the root's name.
    assert!(!j.contains_final("C:\\Users\\owner\\proxtrace-workspace-evil\\x"));
    assert!(j.contains_final("C:\\Users\\owner\\proxtrace-workspace\\x"));
    assert!(j.contains_final("C:\\USERS\\OWNER\\PROXTRACE-WORKSPACE\\x"));
    assert!(!j.contains_final("C:\\Windows\\win.ini"));
    // Verbatim prefixes are stripped before comparing.
    assert!(j.contains_final("\\\\?\\C:\\Users\\owner\\proxtrace-workspace\\x"));
}

#[test]
fn case_sensitivity_follows_the_platform() {
    let sensitive = Jail::new("/home/owner/ws", false);
    assert!(sensitive.contains_final("/home/owner/ws/a"));
    assert!(!sensitive.contains_final("/home/OWNER/ws/a"));
}

/// The attack the lexical half cannot see: a link inside the workspace that points outside it.
#[test]
#[cfg(unix)]
fn a_link_that_points_outside_is_caught_by_the_second_check() {
    let base = std::env::temp_dir().join(format!("proxtrace-jail-{}", std::process::id()));
    let root = base.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("inside.txt"), b"fine").unwrap();
    std::os::unix::fs::symlink("/etc/passwd", root.join("escape.txt")).unwrap();

    use proxtrace_core::audit::VecSink;
    use proxtrace_core::kernel::{Kernel, KernelError, LocalFs};
    use proxtrace_core::policy::Policy;
    use proxtrace_core::session::State;

    let canonical_root = std::fs::canonicalize(&root).unwrap().to_string_lossy().to_string();
    let chain = Chain::new(Box::new(VecSink::default()));
    let mut kernel = Kernel::new(Jail::new(canonical_root, false), Policy::first_session(), chain, Box::new(LocalFs), 100,
        proxtrace_journal::Journal::memory());
    kernel.set_state(State::Admitted);

    // Reading an ordinary file works.
    assert_eq!(kernel.read(1, "inside.txt").unwrap(), b"fine");

    // Reading through the link is refused, because the final path is outside the folder.
    let err = kernel.read(2, "escape.txt").unwrap_err();
    assert_eq!(err, KernelError::OutsideRoot);
    assert_eq!(err.code(), "px1.jail.outside_root");

    std::fs::remove_dir_all(&base).ok();
}

struct CollectingSink {
    lines: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl proxtrace_core::audit::Sink for CollectingSink {
    fn append(&mut self, line: &str) -> Result<(), String> {
        self.lines.lock().unwrap().push(line.to_string());
        Ok(())
    }
    fn flush(&mut self) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn the_audit_chain_catches_an_edited_line() {
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut chain = Chain::new(Box::new(CollectingSink { lines: lines.clone() }));
    for i in 0..3u64 {
        chain.begin(i, "read.intent", &format!("{}.txt", ["a", "b", "c"][i as usize])).unwrap();
    }

    let good = lines.lock().unwrap().clone();
    assert_eq!(good.len(), 3);
    assert!(verify(&good).is_ok(), "a clean chain must verify");

    // One character changed in the middle, which is what an attacker with disk access would try.
    let mut tampered = good.clone();
    tampered[1] = tampered[1].replace("b.txt", "B.txt");
    assert_eq!(verify(&tampered), Err(proxtrace_core::audit::VerifyError::BrokenLink(1)));

    // A dropped line is caught too, because sequence numbers stop lining up.
    let mut dropped = good.clone();
    dropped.remove(1);
    assert!(verify(&dropped).is_err());
}

/// The ignore patterns are policy, edited by a human, and they are refused with their own code so a person reading
/// a log can tell "kept out on purpose" from "tried to leave".
#[test]
fn an_ignored_path_is_refused_with_the_ignored_code() {
    let j = jail().with_ignores(vec![".git".to_string(), "secrets/*.txt".to_string(), "node_modules/".to_string()]);
    for path in [".git/config", "secrets/api.txt", "node_modules/left-pad/index.js", "sub/node_modules/x.js"] {
        let refusal = j.admit(path).unwrap_err();
        assert_eq!(refusal.code(), "px1.jail.ignored", "{} gave {}", path, refusal.code());
    }
    // Everything else still opens.
    for path in ["src/main.rs", ".gitignore", "secrets/notes.md", "node_modules.md"] {
        assert!(j.admit(path).is_ok(), "{} should have been admitted", path);
    }
}

#[test]
fn a_pattern_with_a_star_matches_only_inside_one_segment() {
    let mut j = jail();
    j.set_ignores(vec!["src/*.key".to_string()]);
    assert!(j.admit("src/private.key").is_err());
    // A star does not cross a separator, so a deeper file is a different file.
    assert!(j.admit("src/deeper/private.key").is_ok());
}

#[test]
fn a_pattern_written_with_double_star_matches_at_any_depth() {
    let mut j = jail();
    j.set_ignores(vec!["**/*.pem".to_string()]);
    for path in ["a.pem", "certs/a.pem", "certs/deep/nested/a.pem"] {
        assert_eq!(j.admit(path).unwrap_err().code(), "px1.jail.ignored", "{}", path);
    }
    assert!(j.admit("certs/readme.md").is_ok());
}

#[test]
fn an_empty_pattern_is_not_a_rule_that_refuses_everything() {
    let mut j = jail();
    j.set_ignores(vec!["".to_string(), "  ".to_string(), "/".to_string()]);
    assert!(j.admit("anything.txt").is_ok());
}

/// A lent folder is outside the workspace, so every case here is one where the lexical half is being asked to open a
/// door that does not lead inside the root. The name the agent types is `@name`, and nothing else reaches it.
fn with_a_lent_folder() -> Jail {
    jail().with_lent(vec![proxtrace_core::jail::Lent {
        name: "invoices".to_string(),
        root: "D:\\paperwork\\invoices".to_string(),
    }])
}

#[test]
fn a_lent_folder_is_reachable_under_its_name_and_lands_where_it_says() {
    let j = with_a_lent_folder();
    let admitted = j.admit("@invoices/march.pdf").expect("a lent path was refused");
    assert_eq!(admitted.joined, "D:\\paperwork\\invoices\\march.pdf");
    assert_eq!(admitted.relative, "@invoices\\march.pdf");
    assert_eq!(admitted.lent.as_deref(), Some("invoices"));

    // The folder itself can be listed, which is what an agent does first.
    let top = j.admit("@invoices").expect("the lent root itself was refused");
    assert_eq!(top.joined, "D:\\paperwork\\invoices");
    assert!(top.is_root());

    // Case does not matter on Windows, and it does not matter here either.
    assert!(j.admit("@Invoices/march.pdf").is_ok());
}

#[test]
fn a_lent_folder_cannot_be_used_to_climb_out_of_itself_or_into_anything_else() {
    let j = with_a_lent_folder();
    for (path, kind) in [
        ("@invoices/../../etc/passwd", RefusalKind::ParentEscape),
        ("@invoices/directory/../../..", RefusalKind::ParentEscape),
        ("@invoices/C:\\Windows\\win.ini", RefusalKind::DriveLetter),
        ("@invoices//Windows", RefusalKind::Rooted),
        ("@invoices/CON", RefusalKind::ReservedName),
        ("@invoices/file.txt:stream", RefusalKind::AlternateStream),
        ("@other/march.pdf", RefusalKind::UnknownLend),
        ("@", RefusalKind::UnknownLend),
    ] {
        assert_eq!(j.admit(path).unwrap_err().code(), kind.code(), "{}", path);
    }
}

#[test]
fn without_a_lend_the_at_sign_names_nothing_and_an_at_sign_later_is_ordinary() {
    let plain = jail();
    assert_eq!(plain.admit("@invoices/march.pdf").unwrap_err().code(), "px1.jail.unknown_lend");
    // Inside the workspace, an at sign in the middle of a name is just a character.
    assert!(plain.admit("notes/@home.txt").is_ok());
}

#[test]
fn the_workspace_ignore_list_does_not_reach_into_a_lent_folder() {
    // The list is written in workspace terms (src/keys, node_modules), so applying it to somebody else's folder would
    // hide a file nobody asked to hide.
    let j = with_a_lent_folder().with_ignores(vec!["src".to_string()]);
    assert!(j.admit("@invoices/src/readme.txt").is_ok());
}

#[test]
fn the_real_path_check_accepts_the_workspace_and_the_lent_folder_and_nothing_else() {
    let j = with_a_lent_folder();
    assert!(j.contains_final("C:\\Users\\owner\\proxtrace-workspace\\src\\main.rs"));
    assert!(j.contains_final("D:\\paperwork\\invoices\\march.pdf"));
    assert!(!j.contains_final("D:\\paperwork\\other\\march.pdf"));
    assert!(!j.contains_final("C:\\Users\\owner\\elsewhere\\x"));
}
