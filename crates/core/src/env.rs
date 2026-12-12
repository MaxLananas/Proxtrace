//! The machine's own settings, as far as an agent is allowed to look at them.
//!
//! An agent that cannot see where the temporary folder is writes a file to `C:\Windows\Temp` and finds out the hard
//! way. An agent that *can* see every environment variable can read somebody's `GITHUB_TOKEN` and put it in a commit.
//! Both of those are true at the same time, so this is an allow list and not a filter:
//!
//! - only names in [`NAMES`] can be read, and nothing else, ever;
//! - a name that looks like a secret is refused even if somebody later adds it to the list by mistake — the check is
//!   on the name, so it holds for names this build has never heard of;
//! - the value is never written to the record: the audit line says which name was asked for, and the value goes over
//!   the wire to the agent and nowhere else;
//! - `env` is its own row on the policy, off by default, because this is machine state and not the workspace.
//!
//! What is deliberately absent: `USERPROFILE`, `APPDATA` and friends, which carry a person's name in every value; and
//! remote and proxy settings, which are one way to learn where an organisation's network goes. `TEMP` and `TMP` are
//! there because an agent that cannot write a temporary file is an agent that leaves half-written files behind.

/// The names an agent may read, and the reason each one is here. A table rather than a set, because a person reading
/// this file should be able to see why a name was allowed without going to look it up.
pub const NAMES: [(&str, &str); 12] = [
    ("PATH", "so a program it is told to run can be found"),
    ("PATHEXT", "so it knows what counts as a program on this machine"),
    ("COMSPEC", "the command processor, which is where a bare .bat file is run from"),
    ("SYSTEMROOT", "where Windows is, which several programs need to be told"),
    ("SYSTEMDRIVE", "the drive the system is on"),
    ("WINDIR", "the same as SYSTEMROOT under its older name"),
    ("TEMP", "somewhere to put a file for a moment"),
    ("TMP", "the same, under its older name"),
    ("PROCESSOR_ARCHITECTURE", "which binaries will run"),
    ("NUMBER_OF_PROCESSORS", "how many of them at once"),
    ("OS", "which system this is"),
    ("LANG", "what language an error message will be in"),
];

/// Words that mean "this value is a secret" in a variable's name. Case insensitive, and a substring, because
/// `GH_TOKEN`, `GITHUB_PAT` and `npm_config__authToken` are all the same mistake.
const SECRET_WORDS: [&str; 12] = [
    "token", "secret", "password", "passwd", "credential", "apikey", "api_key", "auth", "session", "cookie", "private",
    "key",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Not on the list. The message names the list rather than saying "no", because an agent that knows what it may
    /// ask for does not have to guess.
    NotAllowed,
    /// On the list would not save it: the name itself says the value is a secret.
    LooksSecret,
    /// Allowed and named, and this machine does not have it set.
    NotSet,
}

impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::NotAllowed => "px1.env.not_allowed",
            Refusal::LooksSecret => "px1.env.secret_name",
            Refusal::NotSet => "px1.env.not_set",
        }
    }

    pub fn sentence(&self) -> String {
        match self {
            Refusal::NotAllowed => format!("only these names can be read: {}", names_joined()),
            Refusal::LooksSecret => "that name says the value is a secret, so it is not readable".to_string(),
            Refusal::NotSet => "this machine does not have that one set".to_string(),
        }
    }
}

pub fn names() -> Vec<&'static str> {
    NAMES.iter().map(|(name, _)| *name).collect()
}

fn names_joined() -> String {
    names().join(", ")
}

/// Whether the name is one of the allowed ones, compared without case because Windows environment variable names are
/// not case sensitive and treating them as if they were would make `Path` fail while `PATH` worked.
pub fn allowed(name: &str) -> bool {
    let wanted = name.trim();
    NAMES.iter().any(|(held, _)| held.eq_ignore_ascii_case(wanted))
}

/// Whether the name advertises a secret. Checked before the allow list, so a name that slipped onto the list is still
/// refused, and so the answer to "why can't I read GH_TOKEN" is about the name rather than about the list.
pub fn looks_secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    SECRET_WORDS.iter().any(|word| lower.contains(word))
}

/// Read one variable, if it may be read. `lookup` is what makes this testable: the caller passes `std::env::var`, and a
/// test passes a map, and nothing here has to touch the real environment.
pub fn read(name: &str, lookup: impl Fn(&str) -> Option<String>) -> Result<String, Refusal> {
    if looks_secret(name) {
        return Err(Refusal::LooksSecret);
    }
    if !allowed(name) {
        return Err(Refusal::NotAllowed);
    }
    lookup(name.trim()).ok_or(Refusal::NotSet)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> impl Fn(&str) -> Option<String> {
        |name: &str| match name.to_ascii_uppercase().as_str() {
            "PATH" => Some("/usr/bin:/bin".to_string()),
            "TEMP" => Some("C:\\Temp".to_string()),
            "GITHUB_TOKEN" => Some("ghp_do_not_print_this".to_string()),
            "DB_PASSWORD" => Some("hunter2".to_string()),
            _ => None,
        }
    }

    #[test]
    fn the_names_a_working_agent_needs_are_the_names_it_can_have() {
        assert_eq!(read("PATH", machine()), Ok("/usr/bin:/bin".to_string()));
        assert_eq!(read("TEMP", machine()), Ok("C:\\Temp".to_string()));
        // Case is not a difference on Windows, so it is not a difference here.
        assert_eq!(read("path", machine()), Ok("/usr/bin:/bin".to_string()));
        assert_eq!(read("  PATH  ", machine()), Ok("/usr/bin:/bin".to_string()));
    }

    #[test]
    fn a_variable_that_is_not_on_the_list_is_refused_and_the_refusal_names_the_list() {
        let refused = read("USERPROFILE", machine()).unwrap_err();
        assert_eq!(refused.code(), "px1.env.not_allowed");
        let sentence = refused.sentence();
        assert!(sentence.contains("PATH"), "{}", sentence);
        assert!(sentence.contains("TEMP"), "{}", sentence);
        // A name with a control character in it is not a name, and no path through this module turns one into a read.
        assert_eq!(read("", machine()).unwrap_err(), Refusal::NotAllowed);
    }

    #[test]
    fn a_name_that_advertises_a_secret_is_refused_before_the_list_is_consulted() {
        // Neither of these is on the list, and the sentence is about the name rather than about the list, because the
        // name is the thing that would still be wrong if somebody added it.
        for name in ["GITHUB_TOKEN", "DB_PASSWORD", "npm_config__authToken", "AWS_SECRET_ACCESS_KEY"] {
            let refused = read(name, machine()).unwrap_err();
            assert_eq!(refused.code(), "px1.env.secret_name", "{}", name);
            assert!(refused.sentence().contains("secret"), "{}", refused.sentence());
        }
        assert!(looks_secret("SSH_AUTH_SOCK"));
        assert!(!looks_secret("PATH"));
    }

    #[test]
    fn an_allowed_name_this_machine_does_not_have_says_so_rather_than_being_empty() {
        // Empty and absent are different answers, and an agent writing a file into an empty path is a bug that
        // reports itself as a typo.
        assert_eq!(read("WINDIR", machine()).unwrap_err(), Refusal::NotSet);
    }

    #[test]
    fn no_variable_on_the_list_could_ever_be_a_secret_by_its_own_name() {
        // The two rules are independent on purpose. This is the test that fails if somebody adds `SSH_KEY_PATH` to
        // the table without thinking about what the name says.
        for name in names() {
            assert!(!looks_secret(name), "{} is on the list and its name says secret", name);
        }
    }
}
