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
    Ignored,
}

impl RefusalKind {
    /// Every kind there is, for the tests and the documents that name them. A refusal an agent was told about and a
    /// refusal the program sends are the same list or the note is a lie, so the list is here rather than in the note.
    pub const ALL: [RefusalKind; 12] = [
        RefusalKind::Empty,
        RefusalKind::ControlCharacter,
        RefusalKind::IllegalCharacter,
        RefusalKind::Rooted,
        RefusalKind::DriveLetter,
        RefusalKind::UncPath,
        RefusalKind::ParentEscape,
        RefusalKind::ReservedName,
        RefusalKind::AlternateStream,
        RefusalKind::TrailingDotOrSpace,
        RefusalKind::ComponentTooLong,
        RefusalKind::Ignored,
    ];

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
            RefusalKind::Ignored => "px1.jail.ignored",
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
    /// Whether this path is the folder itself rather than something inside it.
    pub fn is_root(&self) -> bool {
        self.relative.is_empty()
    }
}

pub struct Jail {
    root: String,
    case_insensitive: bool,
    /// Patterns the workspace policy keeps out of reach. Empty means nothing is kept out, which is the default
    /// because an ignore list that quietly exists is worse than one that was chosen.
    ignores: Vec<String>,
}

impl Jail {
    /// `root` must already be absolute and canonical. The caller resolves it once, at startup.
    pub fn new(root: impl Into<String>, case_insensitive: bool) -> Self {
        let mut root = root.into();
        while root.ends_with('\\') || root.ends_with('/') {
            root.pop();
        }
        Jail { root, case_insensitive, ignores: Vec::new() }
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    pub fn ignores(&self) -> &[String] {
        &self.ignores
    }

    /// The patterns come from the workspace policy, which a human edits. They are matched against the path after it
    /// has been admitted, so an ignored path is refused with its own code rather than being confused with a path
    /// that tried to leave the workspace.
    pub fn with_ignores(mut self, patterns: Vec<String>) -> Self {
        self.set_ignores(patterns);
        self
    }

    /// Replace the patterns on a jail that is already in use. The kernel calls this when a person edits the policy
    /// while the app is open, which is the only way an ignore list ever changes.
    pub fn set_ignores(&mut self, patterns: Vec<String>) {
        let case_insensitive = self.case_insensitive;
        self.ignores = patterns
            .into_iter()
            .map(|pattern| {
                let mut pattern = pattern.trim().replace('\\', "/");
                while pattern.ends_with('/') {
                    pattern.pop();
                }
                if pattern.is_empty() {
                    return String::new();
                }
                // A pattern written without a separator means "at any depth", which is what a person means when
                // they type .git or node_modules. One with a separator is relative to the workspace root, because a
                // person who writes src/keys means src at the top. The check reads the pattern as written, before
                // anything is appended to it.
                let any_depth = !pattern.contains('/');
                // A folder pattern means the folder and everything under it, said once rather than implied.
                if !pattern.contains('*') {
                    pattern.push_str("/**");
                }
                if any_depth {
                    pattern = format!("**/{}", pattern);
                }
                if case_insensitive {
                    pattern.to_lowercase()
                } else {
                    pattern
                }
            })
            .filter(|pattern| !pattern.is_empty())
            .collect();
    }

    /// Boundary one, lexical half.
    ///
    /// One kind of root, which is the whole of 1.9.0's change here: there is no second folder a path can name, no `@`
    /// prefix that reaches outside, and no branch that has to be kept true beside this one. A leading `@` is an
    /// ordinary character in an ordinary name now, which is what it was before lending existed.
    pub fn admit(&self, requested: &str) -> Result<Admitted, Refusal> {
        let relative = self.lexical(requested, true)?;
        let joined = self.join(&self.root, &relative);
        Ok(Admitted { relative, joined })
    }

    fn join(&self, root: &str, relative: &str) -> String {
        if relative.is_empty() {
            root.to_string()
        } else {
            format!("{}\\{}", root, relative)
        }
    }

    fn lexical(&self, requested: &str, check_ignores: bool) -> Result<String, Refusal> {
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
        let comparable = if self.case_insensitive {
            relative.replace('\\', "/").to_lowercase()
        } else {
            relative.replace('\\', "/")
        };
        if check_ignores {
            for pattern in &self.ignores {
                if matches_pattern(pattern, &comparable) {
                    return Err(Refusal::new(
                        RefusalKind::Ignored,
                        "the workspace policy keeps this path out of reach",
                    ));
                }
            }
        }
        Ok(relative)
    }

    /// Boundary one, real half. The platform reports where a file actually ended up and we check it again. There is one
    /// root after 1.9.0, so this is a single comparison: a path that resolved anywhere else is outside.
    pub fn contains_final(&self, final_absolute: &str) -> bool {
        let target = self.components(final_absolute);
        let roots: Vec<Vec<String>> = vec![self.components(&self.root)];
        roots.iter().any(|root| {
            if target.len() < root.len() {
                return false;
            }
            root.iter().zip(target.iter()).all(|(a, b)| a == b)
        })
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

/// One glob against one relative path, both with forward slashes.
///
/// `**` matches any number of segments, `*` and `?` match inside a segment and never across a separator. That is
/// the whole language: a bigger one would need a document, and a document is how a rule gets a loophole.
fn matches_pattern(pattern: &str, path: &str) -> bool {
    let pattern: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let path: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    matches_segments(&pattern, &path)
}

fn matches_segments(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((segment, rest)) if *segment == "**" => (0..=path.len()).any(|skip| matches_segments(rest, &path[skip..])),
        Some((segment, rest)) => match path.split_first() {
            None => false,
            Some((first, remaining)) => matches_segment(segment, first) && matches_segments(rest, remaining),
        },
    }
}

fn matches_segment(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    fn walk(pattern: &[char], name: &[char]) -> bool {
        match pattern.split_first() {
            None => name.is_empty(),
            Some(('*', rest)) => (0..=name.len()).any(|skip| walk(rest, &name[skip..])),
            Some(('?', rest)) => !name.is_empty() && walk(rest, &name[1..]),
            Some((wanted, rest)) => name.split_first().is_some_and(|(first, remaining)| first == wanted && walk(rest, remaining)),
        }
    }
    walk(&pattern, &name)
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
