//! Who the app believes when it is told that a download is the real thing.
//!
//! One key, compiled in rather than fetched. A key that can be replaced by a download is not a key: whoever can
//! answer for the update address could hand over a new key and then anything at all. The cost of that choice is
//! stated where it is paid: rotating the key needs a new app version, and a person who cannot install the new
//! version is stuck on the old key until they can.
//!
//! There is no release yet, so there is no release key. Builds made from this source are development builds: they
//! verify against a key whose seed is printed below, which means their verification proves the checking code works
//! and proves nothing about who made a file. `proxtrace helper` says so in its own output rather than trusting the
//! reader to know it.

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

/// What a release build ships with. `None` until there is a release, so a build made by hand cannot pretend to
/// vouch for a download.
#[cfg(not(debug_assertions))]
pub const RELEASE_KEY: Option<[u8; 32]> = None;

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

/// The key a build checks downloads against, if it has one.
#[cfg(debug_assertions)]
pub fn release_key() -> Option<[u8; 32]> {
    Some(DEV_PUBLIC)
}

#[cfg(not(debug_assertions))]
pub fn release_key() -> Option<[u8; 32]> {
    RELEASE_KEY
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
    if release_key().is_some() {
        "trust: this build carries a key, so a pin can be checked"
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
}
