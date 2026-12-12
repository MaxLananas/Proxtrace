//! Putting the tunnel helper where the app can run it, and only if it is the file we asked for.
//!
//! Two documents are involved and they are not the same document.
//!
//! A pin is a claim: this version has these bytes, and here is a signature over both. A pin arrives as a file and
//! can arrive from anywhere, because where it came from does not matter. What makes it worth acting on is the key
//! it is checked against, and that key is compiled into the app.
//!
//! So the order is fixed: read the pin, check that the release key signed it, hash the downloaded bytes, check
//! that they are the bytes the pin describes, and only then write anything. Nothing is installed on the strength of
//! one check, and nothing is installed into a place the app would run it from before both have passed.
//!
//! What installing a helper does not promise, said here rather than in a footnote: a verified helper is the file
//! we chose, not a file that behaves. It runs with the user's rights, and the pin says nothing about that.

use proxtrace_tunnel::verify::{hash, verify, Pin, VerifyError};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The name the helper is stored under. The suffix is what Windows needs to run it and what Unix does not mind.
pub fn binary_name() -> &'static str {
    if cfg!(windows) {
        "cloudflared.exe"
    } else {
        "cloudflared"
    }
}

pub fn helper_dir(app_dir: &Path) -> PathBuf {
    app_dir.join("helper")
}

pub fn dest(app_dir: &Path) -> PathBuf {
    helper_dir(app_dir).join(binary_name())
}

/// The pin the app last installed against, next to what it installed. Kept so `helper` can say which version is
/// there without running it, because running a helper to ask its version is how you get a surprise.
pub fn record_path(app_dir: &Path) -> PathBuf {
    helper_dir(app_dir).join("installed.json")
}

/// A claim read from a pin file: what the release key says about one version and one set of bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub version: String,
    pub blake3_hex: String,
    pub signature_b64: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub version: String,
    pub blake3_hex: String,
    pub bytes: usize,
    pub at_ms: u64,
}

/// Read a pin file. Unknown shape is refused with the field named, because a pin is written by whoever builds a
/// release and will have to fix it.
pub fn parse_claim(text: &str) -> Result<Claim, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("this pin is not readable: {}", e))?;
    let schema = value.get("schema").and_then(|v| v.as_u64()).unwrap_or(0);
    if schema != 1 {
        return Err(format!("this pin is version {}, and this build reads version 1", schema));
    }
    let field = |name: &str| -> Result<String, String> {
        value
            .get(name)
            .and_then(|v| v.as_str())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("this pin has no {}", name))
    };
    Ok(Claim { version: field("version")?, blake3_hex: field("blake3")?, signature_b64: field("signature")? })
}

/// The pin, built from a claim and the key the app carries. The pin file never names a key: if it did, a swapped
/// pin file could bring its own signer and the check would be decoration.
pub fn pin_for(claim: &Claim, key: [u8; 32]) -> Pin {
    Pin {
        blake3_hex: claim.blake3_hex.clone(),
        signature_b64: claim.signature_b64.clone(),
        public: key,
        version: claim.version.clone(),
    }
}

/// One sentence a person can act on, for each way a check can fail.
pub fn explain(error: VerifyError) -> String {
    match error {
        VerifyError::HashMismatch => "the file is not the one the pin describes. nothing was installed.".to_string(),
        VerifyError::BadSignature => {
            "the pin itself was not signed by the key this build carries. nothing was installed.".to_string()
        }
        VerifyError::Unreadable => "the pin could not be read. nothing was installed.".to_string(),
    }
}

/// Check, then write, then move into place, in that order.
/// Where the helper comes from when nobody names a file: Cloudflare's own release for this platform, over https.
///
/// This is an address rather than a hash, and the difference is worth knowing. What it proves is that the bytes came
/// from github.com over a connection nobody broke into. What it does not prove is that they are the bytes anybody
/// expected: GitHub, the certificate authorities and Cloudflare's release process are all in that chain. So the hash
/// of what arrived is printed, written beside the file and put in the record, which is what makes the download
/// checkable afterwards. `--expect` and `--pin` turn it into something checked beforehand.
pub fn official_source() -> String {
    format!(
        "https://github.com/cloudflare/cloudflared/releases/latest/download/{}",
        if cfg!(windows) {
            "cloudflared-windows-amd64.exe"
        } else if cfg!(target_os = "macos") {
            "cloudflared-darwin-amd64.tgz"
        } else {
            "cloudflared-linux-amd64"
        }
    )
}

/// Put a file in place as the helper and write down what it was.
///
/// Nothing is verified here on purpose: this is the part both paths share, and the checking belongs to whichever path
/// called it. A pinned install has been checked against a signature before it arrives; a download has been fetched
/// over https and nothing more, which the caller says out loud.
pub fn place(bytes: &[u8], version: &str, app_dir: &Path, at_ms: u64) -> Result<Installed, String> {
    let dir = helper_dir(app_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("could not create {}: {}", dir.display(), e))?;

    // Written beside the destination and moved, so a half written file is never a file the app would run.
    let part = dir.join(format!("{}.part", binary_name()));
    {
        let mut file =
            std::fs::File::create(&part).map_err(|e| format!("could not write {}: {}", part.display(), e))?;
        file.write_all(bytes).map_err(|e| format!("could not write {}: {}", part.display(), e))?;
        file.sync_all().map_err(|e| format!("could not flush {}: {}", part.display(), e))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("could not make {} runnable: {}", part.display(), e))?;
    }

    let target = dest(app_dir);
    std::fs::rename(&part, &target).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!(
            "could not put the helper at {}: {}. if a tunnel is running, stop the app and try again.",
            target.display(),
            e
        )
    })?;

    let installed = Installed {
        version: version.to_string(),
        blake3_hex: hash(bytes),
        bytes: bytes.len(),
        at_ms,
    };
    let record = serde_json::json!({
        "version": installed.version,
        "blake3": installed.blake3_hex,
        "bytes": installed.bytes,
        "at_ms": installed.at_ms,
    });
    std::fs::write(record_path(app_dir), record.to_string())
        .map_err(|e| format!("the helper was installed but the record of it was not written: {}", e))?;
    Ok(installed)
}

/// What is installed, according to the record rather than according to the file.
/// Check a file against a pin, then put it in place.
pub fn install(
    bytes: &[u8],
    claim: &Claim,
    key: [u8; 32],
    app_dir: &Path,
    at_ms: u64,
) -> Result<Installed, String> {
    let pin = pin_for(claim, key);
    verify(bytes, &pin).map_err(explain)?;
    place(bytes, &claim.version, app_dir, at_ms)
}

pub fn read_record(app_dir: &Path) -> Option<Installed> {
    let text = std::fs::read_to_string(record_path(app_dir)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(Installed {
        version: value.get("version")?.as_str()?.to_string(),
        blake3_hex: value.get("blake3")?.as_str()?.to_string(),
        bytes: value.get("bytes")?.as_u64()? as usize,
        at_ms: value.get("at_ms")?.as_u64()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use proxtrace_core::auth::b64_encode;
    use proxtrace_tunnel::verify::statement;

    const HELPER: &[u8] = b"pretend this is a forty megabyte tunnel helper";

    fn claim_signed_by(seed: u8, bytes: &[u8], version: &str) -> (Claim, [u8; 32]) {
        let signing = SigningKey::from_bytes(&[seed; 32]);
        let digest = hash(bytes);
        let signature = signing.sign(statement(version, &digest).as_bytes());
        (
            Claim {
                version: version.to_string(),
                blake3_hex: digest,
                signature_b64: b64_encode(&signature.to_bytes()),
            },
            signing.verifying_key().to_bytes(),
        )
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proxtrace-install-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_pin_is_read_and_a_missing_field_is_named() {
        let text = r#"{"schema":1,"version":"1.0.0","blake3":"abc","signature":"def"}"#;
        let claim = parse_claim(text).unwrap();
        assert_eq!(claim.version, "1.0.0");
        assert_eq!(claim.blake3_hex, "abc");

        let missing = r#"{"schema":1,"version":"1.0.0","blake3":"abc"}"#;
        assert!(parse_claim(missing).unwrap_err().contains("signature"));
    }

    #[test]
    fn a_newer_pin_format_is_refused_rather_than_half_read() {
        let text = r#"{"schema":2,"version":"1.0.0","blake3":"abc","signature":"def"}"#;
        assert!(parse_claim(text).unwrap_err().contains("version 2"));
    }

    #[test]
    fn the_right_bytes_are_installed_and_recorded() {
        let dir = scratch("right");
        let (claim, key) = claim_signed_by(7, HELPER, "2026.12.0");
        let installed = install(HELPER, &claim, key, &dir, 1000).unwrap();
        assert_eq!(installed.bytes, HELPER.len());
        assert_eq!(std::fs::read(dest(&dir)).unwrap(), HELPER);
        assert_eq!(read_record(&dir).unwrap().version, "2026.12.0");
        // Nothing half written is left where the app might pick it up.
        assert!(!helper_dir(&dir).join(format!("{}.part", binary_name())).exists());
    }

    #[test]
    fn a_file_that_is_not_the_one_pinned_is_not_installed_and_leaves_nothing_behind() {
        let dir = scratch("wrongbytes");
        let (claim, key) = claim_signed_by(7, HELPER, "2026.12.0");
        let reason = install(b"a different file entirely", &claim, key, &dir, 1000).unwrap_err();
        assert!(reason.contains("not the one the pin describes"), "{}", reason);
        assert!(!dest(&dir).exists());
        assert!(read_record(&dir).is_none());
    }

    #[test]
    fn a_pin_signed_by_another_key_installs_nothing() {
        let dir = scratch("wrongkey");
        let (claim, _) = claim_signed_by(7, HELPER, "2026.12.0");
        let other = SigningKey::from_bytes(&[9u8; 32]).verifying_key().to_bytes();
        let reason = install(HELPER, &claim, other, &dir, 1000).unwrap_err();
        assert!(reason.contains("not signed by the key"), "{}", reason);
        assert!(!dest(&dir).exists());
    }

    #[test]
    fn installing_again_replaces_what_was_there() {
        let dir = scratch("again");
        let (first, key) = claim_signed_by(7, b"version one", "2026.1.0");
        install(b"version one", &first, key, &dir, 1).unwrap();
        let (second, _) = claim_signed_by(7, b"version two", "2026.2.0");
        install(b"version two", &second, key, &dir, 2).unwrap();
        assert_eq!(std::fs::read(dest(&dir)).unwrap(), b"version two");
        assert_eq!(read_record(&dir).unwrap().version, "2026.2.0");
    }

    /// The address is a promise to a reader as much as to a fetch, so it is written down and checked. If Cloudflare
    /// moves its release assets, this fails here rather than as a 404 somebody finds while trying to use the app.
    #[test]
    fn the_official_source_is_cloudflares_own_release_for_this_platform() {
        let source = official_source();
        assert!(source.starts_with("https://github.com/cloudflare/cloudflared/releases/latest/download/"), "{}", source);
        if cfg!(windows) {
            assert!(source.ends_with("cloudflared-windows-amd64.exe"), "{}", source);
            assert_eq!(binary_name(), "cloudflared.exe");
        } else if cfg!(target_os = "macos") {
            assert!(source.ends_with("cloudflared-darwin-amd64.tgz"), "{}", source);
        } else {
            assert!(source.ends_with("cloudflared-linux-amd64"), "{}", source);
            assert_eq!(binary_name(), "cloudflared");
        }
    }

    #[test]
    fn a_file_is_put_in_place_with_the_version_it_was_given_and_a_record_beside_it() {
        let dir = scratch("place");
        let installed = place(b"a helper that is only bytes", "downloaded abc123", &dir, 7).unwrap();
        assert_eq!(installed.version, "downloaded abc123");
        assert_eq!(installed.bytes, b"a helper that is only bytes".len());
        assert_eq!(std::fs::read(dest(&dir)).unwrap(), b"a helper that is only bytes");
        let record = read_record(&dir).expect("a record beside the file");
        assert_eq!(record.blake3_hex, installed.blake3_hex);
        assert_eq!(record.at_ms, 7);
        // The half written file is gone, not left behind for the next install to trip over.
        assert!(!helper_dir(&dir).join(format!("{}.part", binary_name())).exists());
    }

    #[test]
    fn the_installed_helper_is_runnable_on_this_platform() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = scratch("mode");
            let (claim, key) = claim_signed_by(7, HELPER, "2026.12.0");
            install(HELPER, &claim, key, &dir, 1).unwrap();
            let mode = std::fs::metadata(dest(&dir)).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "mode was {:o}", mode);
        }
        #[cfg(not(unix))]
        {
            // On Windows there is no execute bit to set. Saying so is better than a test that looks like it ran.
            let _ = binary_name();
        }
    }
}
