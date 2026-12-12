//! Boundary one: the folder line.
//!
//! One function takes the name an agent gave and returns a real path inside the workspace, or a refusal. It is
//! the only way a path becomes a file operation. Two halves, both required:
//!
//! 1. Lexical. Refuse anything that names a place outside the workspace: rooted paths, drive letters, UNC,
//!    parent escapes, device names, alternate streams, and the Windows habit of ignoring a trailing dot.
//! 2. Real. After the platform opens the file, ask it for the final path and check again. A symlink or a
//!    junction can pass the lexical half and still land outside. That second check needs Win32 on Windows and
//!    lives behind `kernel::Platform::canonical`.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefusalKind {
    Empty,
    ControlCharacter,
    IllegalCharacter,
    Rooted,
    DriveLetter,
    UncPath,
    ParentEscape,
    ReservedName,
    AlternateStream,
    TrailingDotOrSpace,
    ComponentTooLong,
}

impl RefusalKind {
    /// Stable, documented, safe to show a person and safe to hand an agent.
    pub fn code(&self) -> &'static str {
        match self {
            RefusalKind::Empty => "px1.jail.empty",
            RefusalKind::ControlCharacter => "px1.jail.control_character",
            RefusalKind::IllegalCharacter => "px1.jail.illegal_character",
            RefusalKind::Rooted => "px1.jail.rooted",
            RefusalKind::DriveLetter => "px1.jail.drive_letter",
            RefusalKind::UncPath => "px1.jail.unc_path",
            RefusalKind::ParentEscape => "px1.jail.parent_escape",
            RefusalKind::ReservedName => "px1.jail.reserved_name",
            RefusalKind::AlternateStream => "px1.jail.alternate_stream",
            RefusalKind::TrailingDotOrSpace => "px1.jail.trailing_dot_or_space",
            RefusalKind::ComponentTooLong => "px1.jail.component_too_long",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub kind: RefusalKind,
    pub detail: String,
}

impl Refusal {
    fn new(kind: RefusalKind, detail: impl Into<String>) -> Self {
        Refusal { kind, detail: detail.into() }
    }
    pub fn code(&self) -> &'static str {
        self.kind.code()
    }
}

/// A path that has passed the lexical half and is expressed inside the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Admitted {
    /// Normalised, backslash separated, relative to the root. Empty means the root itself.
    pub relative: String,
    /// What the platform is given.
    pub joined: String,
}

impl Admitted {
    pub fn is_root(&self) -> bool {
        self.relative.is_empty()
    }
}

pub struct Jail {
    root: String,
    case_insensitive: bool,
}

impl Jail {
    /// `root` must already be absolute and canonical. The caller resolves it once, at startup.
    pub fn new(root: impl Into<String>, case_insensitive: bool) -> Self {
        let mut root = root.into();
        while root.ends_with('\\') || root.ends_with('/') {
            root.pop();
        }
        Jail { root, case_insensitive }
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    /// Boundary one, lexical half.
    pub fn admit(&self, requested: &str) -> Result<Admitted, Refusal> {
        if requested.is_empty() {
            return Err(Refusal::new(RefusalKind::Empty, "the path is empty"));
        }
        if requested.chars().any(|c| (c as u32) < 0x20) {
            return Err(Refusal::new(RefusalKind::ControlCharacter, "the path contains a control character"));
        }
        if requested.starts_with("\\\\?\\") || requested.starts_with("\\\\.\\") {
            return Err(Refusal::new(RefusalKind::Rooted, "verbatim and device prefixes are not a path"));
        }
        if requested.starts_with("\\\\") {
            return Err(Refusal::new(RefusalKind::UncPath, "network paths are outside the workspace"));
        }
        if requested.starts_with('\\') || requested.starts_with('/') {
            return Err(Refusal::new(RefusalKind::Rooted, "paths are relative to the workspace root"));
        }
        let bytes = requested.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            return Err(Refusal::new(RefusalKind::DriveLetter, "a drive letter is outside the workspace"));
        }
        if requested.contains(':') {
            return Err(Refusal::new(RefusalKind::AlternateStream, "a colon names an alternate stream"));
        }
        if requested.chars().any(|c| matches!(c, '*' | '?' | '"' | '<' | '>' | '|')) {
            return Err(Refusal::new(RefusalKind::IllegalCharacter, "that character is not allowed in a path"));
        }

        let mut parts: Vec<&str> = Vec::new();
        for part in requested.split(|c| c == '\\' || c == '/') {
            if part.is_empty() || part == "." {
                continue;
            }
            if part == ".." {
                if parts.pop().is_none() {
                    return Err(Refusal::new(RefusalKind::ParentEscape, "that path climbs above the workspace"));
                }
                continue;
            }
            if part.ends_with('.') || part.ends_with(' ') {
                return Err(Refusal::new(
                    RefusalKind::TrailingDotOrSpace,
                    "Windows ignores a trailing dot or space, so the name is ambiguous",
                ));
            }
            if is_reserved_name(part) {
                return Err(Refusal::new(RefusalKind::ReservedName, "that is a Windows device name"));
            }
            if part.chars().count() > 255 {
                return Err(Refusal::new(RefusalKind::ComponentTooLong, "that name is longer than Windows allows"));
            }
            parts.push(part);
        }

        let relative = parts.join("\\");
        let joined = if relative.is_empty() {
            self.root.clone()
        } else {
            format!("{}\\{}", self.root, relative)
        };
        Ok(Admitted { relative, joined })
    }

    /// Boundary one, real half. The platform reports where a file actually ended up and we check it again.
    pub fn contains_final(&self, final_absolute: &str) -> bool {
        let root = self.components(&self.root);
        let target = self.components(final_absolute);
        if target.len() < root.len() {
            return false;
        }
        root.iter().zip(target.iter()).all(|(a, b)| a == b)
    }

    fn components(&self, path: &str) -> Vec<String> {
        let trimmed = path
            .strip_prefix("\\\\?\\")
            .or_else(|| path.strip_prefix("\\\\.\\"))
            .unwrap_or(path);
        trimmed
            .split(|c| c == '\\' || c == '/')
            .filter(|s| !s.is_empty())
            .map(|s| {
                if self.case_insensitive {
                    s.to_lowercase()
                } else {
                    s.to_string()
                }
            })
            .collect()
    }
}

/// Device names, with or without an extension, including the superscript digit forms Windows also reserves.
/// Written with escapes so this file stays pure ASCII.
fn is_reserved_name(part: &str) -> bool {
    let stem = match part.find('.') {
        Some(i) => &part[..i],
        None => part,
    };
    let upper = stem.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    // COM1..COM9 and LPT1..LPT9, plus the superscript forms \u{00b9} \u{00b2} \u{00b3}
    let (head, tail) = match upper.char_indices().nth(3) {
        Some((i, _)) => (&upper[..i], &upper[i..]),
        None => return false,
    };
    if head != "COM" && head != "LPT" {
        return false;
    }
    matches!(tail, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{00b9}" | "\u{00b2}" | "\u{00b3}")
}
