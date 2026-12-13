//! Replacing the app with a newer one, and every way that can be refused.
//!
//! An update is the one operation where the app agrees to be replaced by a stranger's file, so it is the operation
//! worth being slow about. Four things happen in a fixed order, and any of them can end it:
//!
//! 1. The manifest is read and its signature is checked against the key this build carries. A manifest nobody
//!    signed is not a lower grade of update, it is not an update.
//! 2. The version in it is compared with this one. Older or equal ends here, so a mistake at the mirror cannot walk
//!    a person backwards.
//! 3. The file it names is downloaded and hashed, and the hash must be the one the signed manifest named. This is
//!    the check that matters: step 1 vouched for a sentence, step 3 vouches for the bytes.
//! 4. Only then is the running program moved aside and the new one put in its place.
//!
//! What "never unrecognisable" means in practice: the new file is not patched in, not renamed to look new, and not
//! a slightly different shape of program. It is a whole binary from the same publisher, and the old one is kept
//! beside it until the new one has actually started. A person who ends up with something they do not want can put
//! the old file back by hand, because it is still there.

use crate::install::{explain, Claim};
use proxtrace_tunnel::verify::verify_update_claim;
use std::io::Write;
use std::path::{Path, PathBuf};

/// What a release publishes: a claim about one file, where that file lives, and what changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub claim: Claim,
    pub payload: String,
    pub notes: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// This build is the same version or newer. Nothing to do, and nothing will be done.
    UpToDate,
    /// A newer version exists, and the sentence naming it is signed by the key this build carries.
    Newer { version: String },
}

/// Read a manifest. It reuses the pin shape so there is one claim format in the app rather than two that drift.
pub fn parse(text: &str) -> Result<Manifest, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("this update file is not readable: {}", e))?;
    let schema = value.get("schema").and_then(|v| v.as_u64()).unwrap_or(0);
    if schema != 1 {
        return Err(format!("this update file is version {}, and this build reads version 1", schema));
    }
    let claim_text = format!(
        r#"{{"schema":1,"version":{},"blake3":{},"signature":{}}}"#,
        field(&value, "version")?,
        field(&value, "blake3")?,
        field(&value, "signature")?
    );
    let claim = crate::install::parse_claim(&claim_text)?;
    let payload = value
        .get("payload")
        .and_then(|v| v.as_str())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "this update file does not say which file it is about".to_string())?;
    let notes = value.get("notes").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    Ok(Manifest { claim, payload, notes })
}

/// The value as json, so the claim parser sees an honest object rather than a hand built string.
fn field(value: &serde_json::Value, name: &str) -> Result<String, String> {
    let found = value.get(name).ok_or_else(|| format!("this update file has no {}", name))?;
    Ok(found.to_string())
}

/// Decide, without touching anything.
pub fn check(manifest: &Manifest, key: [u8; 32], current: &str) -> Result<Decision, String> {
    verify_update_claim(
        &manifest.claim.version,
        &manifest.claim.blake3_hex,
        &manifest.claim.signature_b64,
        &key,
    )
    .map_err(explain)?;
    if newer(&manifest.claim.version, current) {
        Ok(Decision::Newer { version: manifest.claim.version.clone() })
    } else {
        Ok(Decision::UpToDate)
    }
}

/// Which of the keys this build carries signed the manifest, or a sentence saying none of them did.
///
/// The order is the order in [`crate::trust::accepted_keys`], so a release build has one candidate and a development
/// build puts the release key first. Which key won is returned rather than swallowed: it is what gets pinned, what
/// the Settings screen shows, and what a person compares against the project's own channel.
pub fn key_that_signed(manifest: &Manifest) -> Result<[u8; 32], String> {
    let keys = crate::trust::accepted_keys();
    if keys.is_empty() {
        return Err("this build carries no key, so a signed manifest cannot be checked. run proxtrace update with no --from to fetch the newest release instead.".to_string());
    }
    for key in &keys {
        if verify_update_claim(&manifest.claim.version, &manifest.claim.blake3_hex, &manifest.claim.signature_b64, key)
            .is_ok()
        {
            return Ok(*key);
        }
    }
    Err(explain(
        verify_update_claim(
            &manifest.claim.version,
            &manifest.claim.blake3_hex,
            &manifest.claim.signature_b64,
            &keys[0],
        )
        .unwrap_err(),
    ))
}

/// Dotted numbers, compared as numbers. `2026.10.0` is newer than `2026.9.0`, which string comparison gets wrong.
pub fn newer(candidate: &str, current: &str) -> bool {
    let candidate = parts(candidate);
    let current = parts(current);
    for at in 0..candidate.len().max(current.len()) {
        let a = *candidate.get(at).unwrap_or(&0);
        let b = *current.get(at).unwrap_or(&0);
        if a != b {
            return a > b;
        }
    }
    false
}

fn parts(text: &str) -> Vec<u64> {
    text.trim()
        .trim_start_matches('v')
        .split('.')
        .map(|part| {
            part.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse::<u64>().unwrap_or(0)
        })
        .collect()
}

/// The names used beside the running program. Spelled out once so nothing has to guess them.
pub fn staging_path(current: &Path) -> PathBuf {
    beside(current, "new")
}

pub fn previous_path(current: &Path) -> PathBuf {
    beside(current, "old")
}

fn beside(current: &Path, suffix: &str) -> PathBuf {
    let name = current.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "proxtrace".to_string());
    let dir = current.parent().map(PathBuf::from).unwrap_or_default();
    dir.join(format!("{}.{}", name, suffix))
}

/// Write the new file beside the old one, then swap them, keeping the old one until the new one has started.
///
/// The old file is renamed rather than deleted because a program cannot replace itself on every platform at once,
/// and because the old one is the only way back if the new one does not start.
pub fn swap(current: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    let staging = staging_path(current);
    {
        let mut file = std::fs::File::create(&staging)
            .map_err(|e| format!("could not write beside the program at {}: {}", staging.display(), e))?;
        file.write_all(bytes).map_err(|e| format!("could not finish {}: {}", staging.display(), e))?;
        file.sync_all().map_err(|e| format!("could not flush {}: {}", staging.display(), e))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("could not make {} runnable: {}", staging.display(), e))?;
    }

    let previous = previous_path(current);
    let _ = std::fs::remove_file(&previous);
    std::fs::rename(current, &previous)
        .map_err(|e| format!("could not move the old program aside: {}. nothing changed.", e))?;
    if let Err(e) = std::fs::rename(&staging, current) {
        // Put it back rather than leaving the machine without a program.
        let _ = std::fs::rename(&previous, current);
        let _ = std::fs::remove_file(&staging);
        return Err(format!("could not put the new program in place: {}. the old one was put back.", e));
    }
    Ok(previous)
}

/// Called at start. If this runs, the new file started, which is the only proof worth having before the old one is
/// thrown away.
pub fn clean(current: &Path) {
    let _ = std::fs::remove_file(staging_path(current));
    let _ = std::fs::remove_file(previous_path(current));
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use proxtrace_core::auth::b64_encode;
    use proxtrace_tunnel::verify::{hash, update_statement};

    fn manifest_signed_by(seed: u8, version: &str, payload_bytes: &[u8]) -> (Manifest, [u8; 32]) {
        let signing = SigningKey::from_bytes(&[seed; 32]);
        let digest = hash(payload_bytes);
        let signature = signing.sign(update_statement(version, &digest).as_bytes());
        let claim = Claim {
            version: version.to_string(),
            blake3_hex: digest,
            signature_b64: b64_encode(&signature.to_bytes()),
        };
        (
            Manifest {
                claim,
                payload: "proxtrace-new".to_string(),
                notes: "a fixed thing".to_string(),
            },
            signing.verifying_key().to_bytes(),
        )
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proxtrace-update-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_manifest_is_read_from_a_document() {
        let text = r#"{"schema":1,"version":"2026.12.1","blake3":"aa","signature":"bb","payload":"p.bin","notes":"faster"}"#;
        let manifest = parse(text).unwrap();
        assert_eq!(manifest.claim.version, "2026.12.1");
        assert_eq!(manifest.payload, "p.bin");
        assert_eq!(manifest.notes, "faster");
    }

    #[test]
    fn a_manifest_that_does_not_name_its_file_is_refused() {
        let text = r#"{"schema":1,"version":"2026.12.1","blake3":"aa","signature":"bb"}"#;
        assert!(parse(text).unwrap_err().contains("which file"));
    }

    #[test]
    fn versions_are_compared_as_numbers_and_not_as_text() {
        assert!(newer("2026.10.0", "2026.9.0"));
        assert!(!newer("2026.9.0", "2026.10.0"));
        assert!(!newer("2026.12.0", "2026.12.0"));
        assert!(newer("0.0.2", "0.0.1"));
        assert!(newer("1.0", "0.9.9"));
        assert!(!newer("0.0.1", "1.0"));
    }

    #[test]
    fn a_newer_signed_manifest_is_offered() {
        let (manifest, key) = manifest_signed_by(3, "0.0.2", b"the new program");
        assert_eq!(check(&manifest, key, "0.0.1"), Ok(Decision::Newer { version: "0.0.2".to_string() }));
    }

    #[test]
    fn the_same_version_is_not_an_update() {
        let (manifest, key) = manifest_signed_by(3, "0.0.1", b"the same program");
        assert_eq!(check(&manifest, key, "0.0.1"), Ok(Decision::UpToDate));
    }

    #[test]
    fn an_older_version_cannot_walk_a_person_backwards() {
        let (manifest, key) = manifest_signed_by(3, "0.0.1", b"an old program");
        assert_eq!(check(&manifest, key, "0.0.2"), Ok(Decision::UpToDate));
    }

    #[test]
    fn a_manifest_nobody_signed_is_not_an_update() {
        let (mut manifest, key) = manifest_signed_by(3, "0.0.2", b"the new program");
        manifest.claim.version = "0.0.3".to_string();
        let reason = check(&manifest, key, "0.0.1").unwrap_err();
        assert!(reason.contains("not signed by the key"), "{}", reason);
    }

    #[test]
    fn swapping_keeps_the_old_program_until_something_starts() {
        let dir = scratch("swap");
        let current = dir.join("proxtrace");
        std::fs::write(&current, b"the old program").unwrap();

        let previous = swap(&current, b"the new program").unwrap();
        assert_eq!(std::fs::read(&current).unwrap(), b"the new program");
        assert_eq!(std::fs::read(&previous).unwrap(), b"the old program");
        assert!(!staging_path(&current).exists());

        // Starting the new one is what makes the old one disposable.
        clean(&current);
        assert!(!previous.exists());
    }

    #[test]
    fn swapping_over_something_missing_says_so_and_changes_nothing() {
        let dir = scratch("noswap");
        let current = dir.join("proxtrace");
        assert!(swap(&current, b"the new program").is_err());
        assert!(!current.exists());
    }
}
