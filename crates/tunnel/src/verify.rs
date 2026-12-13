//! Deciding whether a downloaded helper is the one we asked for.
//!
//! The helper is a third party binary that the app runs on the user's machine, so a tampered download is the most
//! valuable thing an attacker could hand us. Two checks, and both must pass:
//!
//! - A hash of the exact bytes, pinned in the app at release time. This is what catches a substituted file.
//! - A signature over a statement naming the hash and the version, made with the release key. This is what keeps
//!   the pin itself honest, because a pinned hash alone only tells us the file matches whatever the builder put
//!   there.
//!
//! What this cannot do, stated plainly: it says nothing about whether the helper behaves well once it runs. The
//! hash says "this is the file we chose", not "this file is safe". Cloudflare's own publisher signature would be
//! the stronger statement and is deliberately not relied on, because it does not verify the same way on every
//! platform we ship.

use ed25519_dalek::{Signature, Verifier, VerifyingKey};

/// What the app ships with: the bytes it expects, and who says so.
#[derive(Clone, Debug)]
pub struct Pin {
    pub blake3_hex: String,
    pub signature_b64: String,
    pub public: [u8; 32],
    pub version: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum VerifyError {
    /// The file on disk is not the file that was signed.
    HashMismatch,
    /// The statement naming the hash was not signed by the release key.
    BadSignature,
    /// A pin that cannot be read at all, which is a packaging mistake rather than an attack.
    Unreadable,
}

impl VerifyError {
    pub fn code(&self) -> &'static str {
        match self {
            VerifyError::HashMismatch => "px1.tunnel.hash_mismatch",
            VerifyError::BadSignature => "px1.tunnel.bad_signature",
            VerifyError::Unreadable => "px1.tunnel.pin_unreadable",
        }
    }
}

/// The exact bytes that get signed: what the hash is of, said in one line so there is no room for a second reading.
///
/// The first line is a domain, not decoration. A signature is about a sentence, and two different kinds of sentence
/// that happen to be shaped the same way are a signature that can be replayed as the other kind. This one is about a
/// tunnel helper; [`update_statement`] is about the program itself.
pub fn statement(version: &str, blake3_hex: &str) -> String {
    format!("proxtrace-tunnel-v1\n{}\n{}", version, blake3_hex)
}

/// The bytes a release manifest signs: the program's version and the hash of the program. Separate domain from
/// [`statement`], so a signature over a cloudflared release can never be read as an update to Proxtrace, or the
/// reverse, however similar the two sentences look.
pub fn update_statement(version: &str, blake3_hex: &str) -> String {
    format!("proxtrace-update-v1\n{}\n{}", version, blake3_hex)
}

pub fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// The signature half on its own, for a claim about a file whose bytes are not in hand yet.
///
/// An update manifest names a version and a hash before anything has been downloaded, so there is nothing to hash
/// and only the signature can be checked. That is still worth checking, because it is what makes the claim worth
/// acting on: the release key said this version has these bytes, and the same key will be checked again against
/// the bytes after they arrive. Nothing trusts a claim on its own.
pub fn verify_claim(version: &str, blake3_hex: &str, signature_b64: &str, public: &[u8; 32]) -> Result<(), VerifyError> {
    check(statement(version, blake3_hex).as_bytes(), signature_b64, public)
}

/// The same check for a release of the program itself.
pub fn verify_update_claim(
    version: &str,
    blake3_hex: &str,
    signature_b64: &str,
    public: &[u8; 32],
) -> Result<(), VerifyError> {
    check(update_statement(version, blake3_hex).as_bytes(), signature_b64, public)
}

fn check(signed: &[u8], signature_b64: &str, public: &[u8; 32]) -> Result<(), VerifyError> {
    let key = VerifyingKey::from_bytes(public).map_err(|_| VerifyError::Unreadable)?;
    let raw = proxtrace_core::auth::b64_decode(signature_b64).ok_or(VerifyError::Unreadable)?;
    if raw.len() != 64 {
        return Err(VerifyError::Unreadable);
    }
    let mut array = [0u8; 64];
    array.copy_from_slice(&raw);
    let signature = Signature::from_bytes(&array);
    key.verify(signed, &signature).map_err(|_| VerifyError::BadSignature)
}

/// Both checks, hash first. A mismatched file is never parsed, executed, or reported by version, because the
/// version it claims is part of what is being doubted.
pub fn verify(bytes: &[u8], pin: &Pin) -> Result<(), VerifyError> {
    let actual = hash(bytes);
    if !actual.eq_ignore_ascii_case(&pin.blake3_hex) {
        return Err(VerifyError::HashMismatch);
    }
    verify_claim(&pin.version, &pin.blake3_hex, &pin.signature_b64, &pin.public)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use proxtrace_core::auth::b64_encode;

    /// The reason the two statements have different first lines. A signature over a helper's release and one over
    /// the program's are both `version` and `hash` in a sentence; without a domain one would be the other.
    #[test]
    fn a_helper_signature_is_not_an_update_signature() {
        let signing = SigningKey::from_bytes(&[9u8; 32]);
        let public = signing.verifying_key().to_bytes();
        let helper = signing.sign(statement("2026.12.1", "aa").as_bytes());
        let encoded = b64_encode(&helper.to_bytes());
        assert!(verify_claim("2026.12.1", "aa", &encoded, &public).is_ok());
        assert_eq!(
            verify_update_claim("2026.12.1", "aa", &encoded, &public),
            Err(VerifyError::BadSignature),
            "a helper's signature was accepted as an update to the program"
        );
        let update = signing.sign(update_statement("2026.12.1", "aa").as_bytes());
        let encoded = b64_encode(&update.to_bytes());
        assert!(verify_update_claim("2026.12.1", "aa", &encoded, &public).is_ok());
        assert_eq!(verify_claim("2026.12.1", "aa", &encoded, &public), Err(VerifyError::BadSignature));
    }

    /// What a release tool does: hash the file, sign the sentence that names the hash, ship both with the app.
    fn signed_pin(version: &str, bytes: &[u8], seed: u8) -> Pin {
        let signing = SigningKey::from_bytes(&[seed; 32]);
        let digest = hash(bytes);
        let signature = signing.sign(statement(version, &digest).as_bytes());
        Pin {
            blake3_hex: digest,
            signature_b64: b64_encode(&signature.to_bytes()),
            public: signing.verifying_key().to_bytes(),
            version: version.to_string(),
        }
    }

    #[test]
    fn a_file_that_matches_its_pin_passes() {
        let bytes = b"pretend this is a 40 megabyte executable";
        let pin = signed_pin("2026.12.0", bytes, 7);
        assert_eq!(verify(bytes, &pin), Ok(()));
    }

    #[test]
    fn one_flipped_byte_is_refused() {
        let bytes = b"pretend this is a 40 megabyte executable";
        let pin = signed_pin("2026.12.0", bytes, 7);
        let mut tampered = bytes.to_vec();
        tampered[3] ^= 0xff;
        assert_eq!(verify(&tampered, &pin), Err(VerifyError::HashMismatch));
    }

    #[test]
    fn a_pin_signed_by_a_different_key_is_refused() {
        let bytes = b"the real one";
        let mut pin = signed_pin("2026.12.0", bytes, 7);
        let other = SigningKey::from_bytes(&[9u8; 32]);
        pin.public = other.verifying_key().to_bytes();
        assert_eq!(verify(bytes, &pin), Err(VerifyError::BadSignature));
    }

    #[test]
    fn a_pin_that_names_a_different_version_is_refused() {
        let bytes = b"version games";
        let mut pin = signed_pin("2026.12.0", bytes, 7);
        pin.version = "2026.99.0".to_string();
        assert_eq!(verify(bytes, &pin), Err(VerifyError::BadSignature));
    }

    #[test]
    fn a_pin_with_an_unreadable_signature_is_refused_rather_than_crashing() {
        let bytes = b"anything";
        let mut pin = signed_pin("2026.12.0", bytes, 7);
        pin.signature_b64 = "not base64 at all!!".to_string();
        assert_eq!(verify(bytes, &pin), Err(VerifyError::Unreadable));
    }

    #[test]
    fn the_statement_names_both_the_version_and_the_hash() {
        let text = statement("1.2.3", "abc");
        assert!(text.contains("1.2.3") && text.contains("abc") && text.starts_with("proxtrace-tunnel-v1"));
        let _ = b64_encode(b"unused, keeps the import honest in this module");
    }

    #[test]
    fn a_claim_can_be_checked_before_the_file_it_is_about_exists() {
        let signing = SigningKey::from_bytes(&[4u8; 32]);
        let digest = hash(b"a helper nobody has downloaded yet");
        let signature = signing.sign(statement("2026.12.0", &digest).as_bytes());
        let public = signing.verifying_key().to_bytes();
        assert_eq!(
            verify_claim("2026.12.0", &digest, &b64_encode(&signature.to_bytes()), &public),
            Ok(())
        );
    }

    #[test]
    fn a_claim_that_names_a_different_hash_than_the_one_signed_is_refused() {
        let signing = SigningKey::from_bytes(&[4u8; 32]);
        let signed_about = hash(b"the file we meant");
        let signature = signing.sign(statement("2026.12.0", &signed_about).as_bytes());
        let public = signing.verifying_key().to_bytes();
        // Same version, same key, different hash: the one thing a swapped manifest would change.
        let other = hash(b"a file we did not mean");
        assert_eq!(
            verify_claim("2026.12.0", &other, &b64_encode(&signature.to_bytes()), &public),
            Err(VerifyError::BadSignature)
        );
    }
}
