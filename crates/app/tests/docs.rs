//! The documents, checked by a machine.
//!
//! A document is a claim about code, and a claim nobody checks is a claim that is wrong within a year. The three things
//! checked here are the three that were actually wrong at some point in this project's history:
//!
//! 1. **A link that goes nowhere.** Half of a documentation set is cross-references, and a rename breaks them silently.
//! 2. **A code named that nothing sends.** O-21: the note handed to an agent said a path escape answers `px1.jail.escape`,
//!    which no build has ever sent. It sent an agent looking for a refusal that never arrived. This test reads every
//!    `px1.` token out of every document and fails unless the source contains it.
//! 3. **A tool or a file the documents describe that is not there.** The seven programs are named in `docs/TOOLS.md`;
//!    the binary list is in `crates/tools/Cargo.toml`; the two are allowed to differ only in the direction of the
//!    document naming fewer, never more.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|crates| crates.parent())
        .expect("the test crate is inside the repository")
        .to_path_buf()
}

/// Every document this check owns: the root pages a newcomer reads first, and the folder of them.
fn documents() -> Vec<PathBuf> {
    let root = repo();
    let mut found = Vec::new();
    for name in ["README.md", "SECURITY.md", "TRADEMARK.md", "CONTRIBUTING.md", "CODE_OF_CONDUCT.md"] {
        let path = root.join(name);
        if path.exists() {
            found.push(path);
        }
    }
    if let Ok(entries) = std::fs::read_dir(root.join("docs")) {
        let mut docs: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().map(|ext| ext == "md").unwrap_or(false))
            .collect();
        docs.sort();
        found.extend(docs);
    }
    assert!(found.len() >= 10, "the documentation set is not where this test expects it: {:?}", found);
    found
}

fn text_of(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{} cannot be read: {}", path.display(), e))
}

/// A document quotes markdown sometimes — `` `](…)` `` in a sentence about links is not a link. Fenced blocks and
/// inline code spans are removed before anything is scanned, or the check reports the documentation for describing
/// itself.
fn without_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        // Inline spans, which never cross a line here.
        let mut rest = line;
        let mut keep = String::new();
        while let Some(open) = rest.find('`') {
            keep.push_str(&rest[..open]);
            let after = &rest[open + 1..];
            match after.find('`') {
                Some(close) => rest = &after[close + 1..],
                None => {
                    keep.push_str(&rest[open..]);
                    rest = "";
                    break;
                }
            }
        }
        keep.push_str(rest);
        out.push_str(&keep);
        out.push('\n');
    }
    out
}

/// Every `[text](target)` in a markdown file, ignoring the ones that leave the repository.
fn links(text: &str) -> Vec<String> {
    let text = without_code(text);
    let mut out = Vec::new();
    let mut rest = text.as_str();
    while let Some(open) = rest.find("](") {
        rest = &rest[open + 2..];
        let Some(close) = rest.find(')') else { break };
        let target = rest[..close].trim().to_string();
        rest = &rest[close + 1..];
        if target.starts_with("http://") || target.starts_with("https://") || target.starts_with('#') {
            continue;
        }
        // A link may carry an anchor; the file is what has to exist.
        let file = target.split('#').next().unwrap_or("").to_string();
        if file.is_empty() {
            continue;
        }
        out.push(file);
    }
    out
}

/// Every markdown file in the repository, not only the ones this file owns: `spec/` and `notes/` now travel in the
/// release archive, so a link in them that goes nowhere is a link a downloader will click.
fn every_markdown_in_the_repository(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if name != ".git" && name != "target" {
                every_markdown_in_the_repository(&path, found);
            }
        } else if path.extension().map(|e| e == "md").unwrap_or(false) {
            found.push(path);
        }
    }
}

#[test]
fn every_link_in_the_documents_resolves_to_a_file_that_is_there() {
    let mut broken = Vec::new();
    let mut all = Vec::new();
    every_markdown_in_the_repository(&repo(), &mut all);
    for document in all {
        let folder = document.parent().unwrap().to_path_buf();
        for link in links(&text_of(&document)) {
            let target = folder.join(&link);
            if !target.exists() {
                broken.push(format!("{} → {}", document.display(), link));
            }
        }
    }
    assert!(broken.is_empty(), "these links go nowhere:\n{}", broken.join("\n"));
}

/// Every `crates/...`, `clients/...`, `spec/...` or `notes/...` path a document names as code.
#[test]
fn every_path_a_document_points_at_is_a_path_that_exists() {
    let root = repo();
    let mut missing = Vec::new();
    for document in documents() {
        for line in text_of(&document).lines() {
            for word in line.split(|c: char| c.is_whitespace() || c == '`' || c == '(' || c == ')' || c == ',') {
                let names_a_path = ["crates/", "clients/", "spec/", "notes/", ".github/", "assets/"]
                    .iter()
                    .any(|prefix| word.starts_with(prefix));
                if !names_a_path || word.contains('*') || word.contains('…') {
                    continue;
                }
                let path = word.trim_end_matches(['.', ';', ':', ')']);
                if path.is_empty() {
                    continue;
                }
                // A document may name a directory's contents as a pattern, e.g. `crates/core/src/jail.rs` — that has to
                // exist; a bare folder has to exist too.
                if !root.join(path).exists() {
                    missing.push(format!("{} → {}", document.display(), path));
                }
            }
        }
    }
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "these documents point at code that is not there:\n{}", missing.join("\n"));
}

/// O-21's rule, now covering every document rather than one generated note.
#[test]
fn every_refusal_code_the_documents_name_is_one_this_build_can_send() {
    let root = repo();
    // The source is the list: every string literal that starts `px1.`, gathered from the code itself rather than copied
    // into a table that could drift from it.
    let mut known: BTreeSet<String> = BTreeSet::new();
    fn walk(dir: &Path, known: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, known);
            } else if path.extension().map(|e| e == "rs").unwrap_or(false) {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let bytes = text.as_bytes();
                let mut at = 0;
                while let Some(open) = text[at..].find('"') {
                    let start = at + open + 1;
                    let Some(close) = text[start..].find('"') else { break };
                    let literal = &text[start..start + close];
                    if literal.starts_with("px1.") && literal.len() > 4 && !literal.ends_with('.') {
                        known.insert(literal.to_string());
                    }
                    at = start + close + 1;
                    let _ = bytes;
                }
            }
        }
    }
    walk(&root.join("crates"), &mut known);
    assert!(known.len() > 80, "the source scan found only {} codes, so it is not reading the source", known.len());

    let mut named = 0;
    let mut unknown = Vec::new();
    for document in documents() {
        let text = text_of(&document);
        for word in text.split(|c: char| {
            c.is_whitespace() || c == ',' || c == ';' || c == ')' || c == '(' || c == '`' || c == '|'
        }) {
            let word = word.trim_end_matches(['.', ',', ';', ':', ')', '"', '\'', '}', '{', ']', '[']);
            let Some(at) = word.find("px1.") else { continue };
            let token = &word[at..];
            // A document is allowed to write `px1.jail.<kind>` or `px1.auth.*` when it is talking about a family.
            if token.contains('<') || token.contains('*') || token.contains('…') {
                continue;
            }
            // `px1.` on its own is the protocol's namespace, not a code.
            if token == "px1." || token.ends_with('.') {
                continue;
            }
            named += 1;
            // A document may name a namespace rather than a code — "the twelve `px1.jail` reasons" — and that is
            // allowed only when the namespace really has codes under it.
            let namespace = known.iter().any(|code| code.starts_with(&format!("{}.", token)));
            if !known.contains(token) && !namespace {
                unknown.push(format!("{} → {}", document.display(), token));
            }
        }
    }
    unknown.sort();
    unknown.dedup();
    assert!(unknown.is_empty(), "these documents name codes this build never sends:\n{}", unknown.join("\n"));
    assert!(named >= 20, "the documents stopped naming codes at all: {}", named);
}

/// The issue chooser is the first thing a stranger sees, and the one thing it must never do is invite a security
/// report into a public tracker. Two checks: every form warns and points at the private channel, and the chooser
/// itself offers it as a link.
#[test]
fn the_issue_templates_send_a_security_report_away_from_the_tracker() {
    let folder = repo().join(".github/ISSUE_TEMPLATE");
    let mut forms = 0;
    for entry in std::fs::read_dir(&folder)
        .unwrap_or_else(|e| panic!("no issue templates at {}: {}", folder.display(), e))
        .flatten()
    {
        let path = entry.path();
        if path.extension().map(|e| e == "yml" || e == "yaml").unwrap_or(false) {
            let text = text_of(&path);
            assert!(text.contains("SECURITY.md"), "{} does not point a security report at SECURITY.md", path.display());
            if path.file_name().map(|n| n == "config.yml").unwrap_or(false) {
                assert!(
                    text.contains("security/advisories/new"),
                    "the issue chooser does not link the private advisory"
                );
            } else {
                forms += 1;
            }
        }
    }
    assert!(forms >= 3, "the issue forms went missing: {}", forms);
}

/// The tool pack is described in one place, and the place it is described has to match the workspace.
#[test]
fn every_tool_that_is_built_is_described_in_the_tools_document() {
    let manifest = text_of(&repo().join("crates/tools/Cargo.toml"));
    let tools = text_of(&repo().join("docs/TOOLS.md"));
    let mut named = 0;
    for line in manifest.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("name = \"px-") {
            let name = format!("px-{}", rest.trim_end_matches('"'));
            named += 1;
            assert!(tools.contains(&name), "{} is built but not described in docs/TOOLS.md", name);
        }
    }
    assert_eq!(named, 7, "the tool pack is not seven programs any more, and the documents say it is");
}

/// The fingerprint the documents tell a person to read out loud is the one the program carries.
#[test]
fn the_release_key_fingerprint_in_the_documents_is_the_one_in_the_binary() {
    let carried = proxtrace_app_trust::fingerprint_here();
    let mut wrong = Vec::new();
    for document in documents() {
        let text = text_of(&document);
        if text.contains("04A9") && !text.contains(&carried) {
            wrong.push(document.display().to_string());
        }
    }
    assert!(wrong.is_empty(), "these documents name a fingerprint the binary does not carry ({}): {:?}", carried, wrong);
}

/// A small shim so the test can ask the binary's own answer without the crate being a library. The fingerprint is
/// printed by `proxtrace key`, so the test runs it — one process, for one line, and it cannot drift from the code.
mod proxtrace_app_trust {
    pub fn fingerprint_here() -> String {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_proxtrace"))
            .arg("key")
            .output()
            .expect("proxtrace key should run");
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        // The line reads `release key: 04A9 0356 ...`; the fingerprint is the two groups of four hex digits.
        for line in text.lines() {
            if line.to_lowercase().contains("release") && line.contains(char::is_alphanumeric) {
                for (index, word) in line.split_whitespace().enumerate() {
                    if word.len() == 4 && word.chars().all(|c| c.is_ascii_hexdigit()) {
                        if let Some(second) = line.split_whitespace().nth(index + 1) {
                            if second.len() == 4 && second.chars().all(|c| c.is_ascii_hexdigit()) {
                                return format!("{} {}", word, second);
                            }
                        }
                    }
                }
            }
        }
        panic!("`proxtrace key` printed no fingerprint:\n{}", text);
    }
}
