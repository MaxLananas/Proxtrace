//! Who the app believes when it is told that a download is the real thing.
//!
//! One key, compiled in rather than fetched. A key that can be replaced by a download is not a key: whoever can
//! answer for the update address could hand over a new key and then anything at all. The cost of that choice is
//! stated where it is paid: rotating the key needs a new app version, and a person who cannot install the new
//! version is stuck on the old key until they can.
//!
//! **As of 2.0.0 there is a release key**, and it is `RELEASE_KEY` below. Its private half is not in this source and
//! never has been: it lives with the person who publishes, in a file this repository does not contain, and the release
//! workflow cannot reach it. That split is the point — a build machine that can sign is a build machine that can be
//! made to sign anything, so signing happens after CI has finished and produced only bytes. The cost, said in the
//! place it is paid: a release whose manifest nobody signed cannot be installed by 2.0.0, and a lost private key
//! means a new release key, which means a rotation (see `ROOT_KEY`).
//!
//! Development builds also accept the key whose seed is printed below, so the install path can be walked without a
//! real signature. Such a build says so in its own output rather than trusting the reader to know it.

/// The seed for the development key. It is in the source, in the clear, on purpose.
///
/// Only a development build uses it, and only to walk the install path before there is a release key: a release
/// build is compiled without this constant and without the command that uses it, because a program that can sign
/// its own pins no longer has to check anybody else's.
#[cfg(debug_assertions)]
pub const DEV_SEED: [u8; 32] = [0x50; 32];

/// The public half of [`DEV_SEED`]. Written out so a release build does not have to carry a signing library.
#[cfg(debug_assertions)]
pub const DEV_PUBLIC: [u8; 32] = [
    62, 240, 137, 89, 3, 48, 40, 200, 252, 111, 198, 212, 145, 161, 37, 72, 231, 141, 246, 174, 251, 45,
    124, 44, 25, 12, 63, 120, 206, 243, 245, 11,
];

/// The public half of the release key. Its fingerprint is `04A9 0356`, which is what `proxtrace key` prints, what the
/// Settings screen shows, and what a person is asked to compare against the project's own channel.
///
/// Written out as bytes rather than base64 because it is compiled in and read by a program, not pasted into anything.
/// The test below checks that this constant is a real curve point, because a public key that is not one fails every
/// signature and would look exactly like a broken release.
pub const RELEASE_KEY: Option<[u8; 32]> = Some([
    4, 169, 3, 86, 214, 52, 57, 0, 39, 38, 107, 99, 195, 180, 230, 72, 170, 246, 81, 138, 61, 138, 156, 223, 255,
    66, 217, 90, 71, 147, 242, 48,
]);

/// The second key, the one that would sign a new release key rather than a release.
///
/// It is a separate key on purpose and it is not the same type of thing: the release key signs manifests and lives
/// next to whatever builds them, and this one is for the single act of naming a successor. Keeping them apart means the
/// machine that signs releases cannot bless its own replacement, which is the difference between one key being stolen
/// and the update path being taken over.
///
/// `None` in both kinds of build today. There is no rotation to verify until there is a root key, and a development
/// build has nothing to rotate either.
pub const ROOT_KEY: Option<[u8; 32]> = None;

/// The key a build checks downloads against, if it has one. One path for both kinds of build now: the release key is
/// present, so a development build checks against the same key a release does and additionally against its own.
pub fn release_key() -> Option<[u8; 32]> {
    RELEASE_KEY
}

/// Every key this build will accept a signed manifest from, strongest first.
///
/// A release build carries one. A development build carries the release key and the development key, in that order,
/// so the code that ships is the code that runs and the walking-through path still works. Which key actually signed
/// something is always reported rather than assumed, so a development build cannot quietly pass off its own signature
/// as the publisher's.
pub fn accepted_keys() -> Vec<[u8; 32]> {
    let mut keys = Vec::new();
    if let Some(key) = RELEASE_KEY {
        keys.push(key);
    }
    #[cfg(debug_assertions)]
    keys.push(DEV_PUBLIC);
    keys
}

/// The public half of a development root key, when there is one. Nothing reads it yet: it exists so the `key`
/// command can say "two keys, one of them real" instead of leaving a person to guess how many there are.
#[cfg(debug_assertions)]
pub fn root_key() -> Option<[u8; 32]> {
    ROOT_KEY
}

#[cfg(not(debug_assertions))]
pub fn root_key() -> Option<[u8; 32]> {
    ROOT_KEY
}

/// One line for the operator, so a development build never looks like a release build, and so nobody believes a
/// download was signed when it was merely fetched.
pub fn note() -> &'static str {
    if is_development() {
        "trust: a development build. it accepts the release key and, after it, the development key printed in this source, so a signature here proves the checking works and not who made the file"
    } else if release_key().is_some() {
        "trust: this build carries the release key, so an update is checked against something signed rather than something fetched"
    } else {
        "trust: this build carries no key, so an install is a download over https rather than something signed. --expect or --pin make it checkable"
    }
}

#[cfg(debug_assertions)]
pub fn is_development() -> bool {
    true
}

#[cfg(not(debug_assertions))]
pub fn is_development() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;

    /// The seed and the public key are written down separately, so they can drift. This is the test that stops
    /// that from being discovered by a stranger.
    #[test]
    fn the_development_key_in_the_source_matches_the_one_it_names() {
        let derived = SigningKey::from_bytes(&DEV_SEED).verifying_key().to_bytes();
        assert_eq!(derived, DEV_PUBLIC, "DEV_PUBLIC is {:?}", derived);
    }

    #[test]
    fn a_development_build_says_it_is_one() {
        assert!(is_development());
        assert!(note().contains("key"));
    }

    /// The constant is bytes in a source file, so the two ways it can be wrong are "not a curve point" and "not the
    /// key the releases are signed with". The first is caught here; the second is caught the first time a signed
    /// manifest is checked, which is why the release step verifies its own output before it publishes.
    #[test]
    fn the_release_key_is_a_real_key_and_has_the_fingerprint_the_notes_name() {
        let key = RELEASE_KEY.expect("2.0.0 carries a release key");
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&key).is_ok(), "the constant is not a point on the curve");
        assert_eq!(crate::keys::fingerprint(&key), "04A9 0356");
        // And the release key is not the development one: if it were, every development build could sign a release.
        assert_ne!(key, DEV_PUBLIC);
    }

    /// The order matters: a release build is checked against the release key first, and a development build cannot
    /// put its own key in front of it.
    #[test]
    fn the_release_key_comes_before_the_development_one() {
        let keys = accepted_keys();
        assert_eq!(keys.first().copied(), RELEASE_KEY);
        assert_eq!(keys.last().copied(), Some(DEV_PUBLIC), "the development key is not the fallback: {:?}", keys.len());
    }
}
