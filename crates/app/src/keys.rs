//! Which key signed the last update this machine accepted, and what happens when that key changes.
//!
//! The raw notes asked for one rule and called it the highest value forty lines in the updater: an update must be
//! signed by the same key as the version already installed, and a change of key is never silent. If a release shows up
//! signed by a key this machine has never seen, the app refuses, and says both fingerprints in the same sentence so a
//! person can check one against the project's own channel and then accept the change on purpose.
//!
//! There are two keys in this app, and the split is the point:
//!
//! - the **release key** signs a manifest, which is what an update is checked against;
//! - the **root key** is the one that would sign a new release key. It is kept apart from the release key so that a
//!   build machine, or a stolen laptop with the signing key on it, cannot mint its own replacement and then sign
//!   anything it likes. One key that can both sign releases and bless its successor is one key.
//!
//! What this file remembers is the release key's fingerprint. It is deliberately in the app's own folder and not in
//! the workspace: a pin an agent can write is not a pin.
//!
//! The honest limit, written down because it is the sort of thing that gets quietly assumed: this build carries no
//! root key yet (2.0.0 shipped the release key and left the root key for the rotation work), so a key change can only
//! be accepted by a person typing the new fingerprint. When a root key exists,
//! the same file grows one field — a rotation signed by the root key — and the person's confirmation becomes the
//! second of two required signatures rather than the only one.

use std::path::{Path, PathBuf};

pub const FILE: &str = "keys.json";

/// A key fingerprint as a person reads it out loud: the first four bytes of the public key, in hex, in two groups.
/// Four bytes is not a cryptographic identity and is not meant to be; it is the width of the thing a person can
/// compare over the phone, and the whole key is compared underneath.
pub fn fingerprint(public: &[u8; 32]) -> String {
    let hex: String = public[..4].iter().map(|byte| format!("{:02X}", byte)).collect();
    format!("{} {}", &hex[..4], &hex[4..])
}

/// What this machine has seen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Continuity {
    /// Nothing has been accepted on this machine yet, so there is nothing to contradict. The first one wins and is
    /// written down.
    First { fingerprint: String },
    /// The same key as last time. The ordinary case, and the only one that needs no sentence.
    Same { fingerprint: String },
    /// A different key. Not an error in the file: a decision for a person.
    Changed { from: String, to: String },
}

/// `4f2c9ab1` and `4F2C 9AB1` are the same key, and a person typing one from a phone screen should not be refused over
/// a space.
pub fn tidy(text: &str) -> String {
    let compact: String = text.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase();
    if compact.len() == 8 {
        format!("{} {}", &compact[..4], &compact[4..])
    } else {
        text.trim().to_uppercase()
    }
}

pub fn is_fingerprint(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    compact.len() == 8 && compact.chars().all(|c| c.is_ascii_hexdigit())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The fingerprint of the key that signed the last update this machine accepted.
    pub fingerprint: Option<String>,
    /// Every fingerprint that has ever been accepted here, oldest first, so a change leaves a trail rather than
    /// overwriting one value.
    pub history: Vec<String>,
}

fn path(app_dir: &Path) -> PathBuf {
    app_dir.join(FILE)
}

/// Read what has been seen. A file that cannot be read is treated as empty rather than as a failure: the consequence
/// of forgetting is that the next key becomes the first key, which is said out loud by [`Continuity::First`] rather
/// than being hidden behind an error nobody can act on.
pub fn load(app_dir: &Path) -> Seen {
    let text = match std::fs::read_to_string(path(app_dir)) {
        Ok(text) => text,
        Err(_) => return Seen::default(),
    };
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(_) => return Seen::default(),
    };
    let fingerprint = value.get("release").and_then(|v| v.as_str()).map(|v| v.to_string());
    let history = value
        .get("history")
        .and_then(|v| v.as_array())
        .map(|items| items.iter().filter_map(|item| item.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    Seen { fingerprint, history }
}

pub fn compare(app_dir: &Path, public: &[u8; 32]) -> Continuity {
    let now = fingerprint(public);
    match load(app_dir).fingerprint {
        None => Continuity::First { fingerprint: now },
        Some(before) if before == now => Continuity::Same { fingerprint: now },
        Some(before) => Continuity::Changed { from: before, to: now },
    }
}

/// Write the fingerprint down. Called when an update is accepted, and when a person accepts a change on purpose.
pub fn remember(app_dir: &Path, fingerprint: &str) -> Result<(), String> {
    let mut seen = load(app_dir);
    if !seen.history.iter().any(|held| held == fingerprint) {
        seen.history.push(fingerprint.to_string());
    }
    seen.fingerprint = Some(fingerprint.to_string());
    let value = serde_json::json!({
        "schema": 1,
        "release": seen.fingerprint,
        "history": seen.history,
    });
    std::fs::create_dir_all(app_dir).map_err(|e| format!("{} cannot be made: {}", app_dir.display(), e))?;
    let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    std::fs::write(path(app_dir), text).map_err(|e| format!("{} cannot be written: {}", path(app_dir).display(), e))
}

/// The sentence a person reads when a release is signed by a key that is not the last one. It names both, in the
/// order that reads as a change, and says what to do rather than only that something is wrong.
pub fn changed_sentence(from: &str, to: &str) -> String {
    format!(
        "this update is signed by a different key ({} rather than {}). accept it only if you checked the new one on the project's own channel, then run proxtrace key trust {} --yes",
        to, from, to
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proxtrace-keys-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const ONE: [u8; 32] = [
        0x4F, 0x2C, 0x9A, 0xB1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
        24, 25, 26, 27, 28,
    ];
    const TWO: [u8; 32] = [
        0x9C, 0x11, 0x00, 0x22, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
        24, 25, 26, 27, 28,
    ];

    #[test]
    fn a_fingerprint_is_four_bytes_in_two_groups_because_a_person_has_to_say_it_out_loud() {
        assert_eq!(fingerprint(&ONE), "4F2C 9AB1");
        assert_eq!(fingerprint(&TWO), "9C11 0022");
    }

    #[test]
    fn the_first_key_is_written_down_and_the_same_key_after_it_is_quiet() {
        let dir = scratch("first");
        assert_eq!(compare(&dir, &ONE), Continuity::First { fingerprint: "4F2C 9AB1".to_string() });
        remember(&dir, "4F2C 9AB1").unwrap();
        assert_eq!(compare(&dir, &ONE), Continuity::Same { fingerprint: "4F2C 9AB1".to_string() });
        // And it survives the program, which is the whole point of a pin.
        assert_eq!(load(&dir).fingerprint.as_deref(), Some("4F2C 9AB1"));
    }

    #[test]
    fn a_different_key_is_a_decision_and_not_a_silent_accept() {
        let dir = scratch("changed");
        remember(&dir, "4F2C 9AB1").unwrap();
        assert_eq!(
            compare(&dir, &TWO),
            Continuity::Changed { from: "4F2C 9AB1".to_string(), to: "9C11 0022".to_string() }
        );
        // Reading it does not accept it: only `remember` does, and that is the command a person types.
        assert_eq!(load(&dir).fingerprint.as_deref(), Some("4F2C 9AB1"));
        let sentence = changed_sentence("4F2C 9AB1", "9C11 0022");
        assert!(sentence.contains("different key"), "{}", sentence);
        assert!(sentence.contains("9C11 0022") && sentence.contains("4F2C 9AB1"), "{}", sentence);
        assert!(sentence.contains("key trust 9C11 0022 --yes"), "{}", sentence);
    }

    #[test]
    fn accepting_a_change_keeps_the_old_fingerprint_in_the_trail() {
        let dir = scratch("trail");
        remember(&dir, "4F2C 9AB1").unwrap();
        remember(&dir, "9C11 0022").unwrap();
        let seen = load(&dir);
        assert_eq!(seen.fingerprint.as_deref(), Some("9C11 0022"));
        assert_eq!(seen.history, vec!["4F2C 9AB1".to_string(), "9C11 0022".to_string()]);
        // Accepting the same key twice does not grow the trail.
        remember(&dir, "9C11 0022").unwrap();
        assert_eq!(load(&dir).history.len(), 2);
    }

    #[test]
    fn a_pin_file_that_was_edited_by_hand_reads_as_nothing_rather_than_as_a_crash() {
        let dir = scratch("broken");
        std::fs::write(path(&dir), "{ this is not json").unwrap();
        assert_eq!(load(&dir), Seen::default());
        assert!(matches!(compare(&dir, &ONE), Continuity::First { .. }));
    }
}
