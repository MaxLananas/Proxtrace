//! Signed requests. The agent holds the private key and never sends it.
//!
//! What the signature covers: method, path, the hash of the body, the timestamp, the nonce, and the session id.
//! Anything left out is a field an attacker may edit. What it does not cover: the tunnel address, because the
//! address is public and authorization may never depend on it.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use std::collections::BTreeMap;

pub const SIGNING_SCHEME: &str = "px1sig-v1";
pub const DEFAULT_SKEW_MS: u64 = 30_000;
pub const NONCE_TTL_MS: u64 = 120_000;

pub struct AgentKey {
    signing: SigningKey,
}

impl AgentKey {
    /// Built from a seed the caller obtained from the random source, so this module needs no generator of its own.
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        AgentKey { signing: SigningKey::from_bytes(seed) }
    }

    pub fn public(&self) -> VerifyingKey {
        self.signing.verifying_key()
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    pub fn sign(&self, req: &mut SignedRequest) {
        let msg = canonical(req);
        let sig = self.signing.sign(msg.as_bytes());
        req.sig = b64_encode(&sig.to_bytes());
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedRequest {
    pub method: String,
    pub path: String,
    pub body: Vec<u8>,
    pub ts_ms: u64,
    pub nonce: String,
    pub session_id: String,
    pub sig: String,
}

impl SignedRequest {
    pub fn new(method: &str, path: &str, body: &[u8], ts_ms: u64, nonce: &str, session_id: &str) -> Self {
        SignedRequest {
            method: method.to_string(),
            path: path.to_string(),
            body: body.to_vec(),
            ts_ms,
            nonce: nonce.to_string(),
            session_id: session_id.to_string(),
            sig: String::new(),
        }
    }
}

pub fn canonical(req: &SignedRequest) -> String {
    let body_hash = blake3::hash(&req.body).to_hex().to_string();
    format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}",
        SIGNING_SCHEME, req.method, req.path, body_hash, req.ts_ms, req.nonce, req.session_id
    )
}

/// One refusal, for every reason. The caller is told nothing about which part was wrong, because the difference
/// between "wrong key" and "wrong session" is a probe the app should not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthError {
    reason: &'static str,
}

impl AuthError {
    pub fn code(&self) -> &'static str {
        crate::wire::codes::AUTH_BAD_SIGNATURE
    }
    /// Local only. Goes in the audit log, never on the wire.
    pub fn reason(&self) -> &'static str {
        self.reason
    }
    fn new(reason: &'static str) -> Self {
        AuthError { reason }
    }
}

pub fn verify(
    public: &VerifyingKey,
    expected_session: &str,
    req: &SignedRequest,
    now_ms: u64,
    skew_ms: u64,
    nonces: &mut NonceCache,
) -> Result<(), AuthError> {
    if req.session_id != expected_session {
        return Err(AuthError::new("wrong session"));
    }
    if now_ms.saturating_sub(req.ts_ms) > skew_ms || req.ts_ms.saturating_sub(now_ms) > skew_ms {
        return Err(AuthError::new("timestamp outside the window"));
    }
    if nonces.seen(&req.nonce, now_ms) {
        return Err(AuthError::new("nonce reused"));
    }
    if req.sig.is_empty() {
        return Err(AuthError::new("unsigned"));
    }
    let sig_bytes = match b64_decode(&req.sig) {
        Some(b) if b.len() == 64 => b,
        _ => return Err(AuthError::new("signature not readable")),
    };
    let mut arr = [0u8; 64];
    arr.copy_from_slice(&sig_bytes);
    let signature = Signature::from_bytes(&arr);
    let msg = canonical(req);
    if public.verify(msg.as_bytes(), &signature).is_err() {
        return Err(AuthError::new("signature invalid"));
    }
    // Only remembered after the signature holds, so a forged nonce cannot fill the cache.
    nonces.remember(&req.nonce, now_ms);
    Ok(())
}

/// Replay protection. A nonce is remembered for longer than the timestamp window is wide.
#[derive(Default)]
pub struct NonceCache {
    seen: BTreeMap<String, u64>,
}

impl NonceCache {
    pub fn new() -> Self {
        NonceCache { seen: BTreeMap::new() }
    }

    fn evict(&mut self, now_ms: u64) {
        self.seen.retain(|_, expires| *expires >= now_ms);
    }

    pub fn seen(&mut self, nonce: &str, now_ms: u64) -> bool {
        self.evict(now_ms);
        self.seen.contains_key(nonce)
    }

    pub fn remember(&mut self, nonce: &str, now_ms: u64) {
        self.seen.insert(nonce.to_string(), now_ms + NONCE_TTL_MS);
    }

    pub fn len(&self) -> usize {
        self.seen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[((n >> 18) & 63) as usize] as char);
        out.push(B64[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { B64[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[(n & 63) as usize] as char } else { '=' });
    }
    out
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::new();
    for ch in s.bytes() {
        if ch == b'=' {
            continue;
        }
        let idx = B64.iter().position(|c| *c == ch)? as u32;
        acc = (acc << 6) | idx;
        bits += 6;
        if bits >= 8 {
            out.push((acc >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> AgentKey {
        AgentKey::from_seed(&[7u8; 32])
    }

    #[test]
    fn round_trip_base64() {
        let data = b"the quick brown fox jumps over the lazy dog, and then keeps going".to_vec();
        assert_eq!(b64_decode(&b64_encode(&data)).unwrap(), data);
    }

    #[test]
    fn a_good_signature_verifies_once() {
        let k = key();
        let mut req = SignedRequest::new("POST", "/v1/call", b"{}", 1_000, "N1", "ses_x");
        k.sign(&mut req);
        let mut cache = NonceCache::new();
        assert!(verify(&k.public(), "ses_x", &req, 1_000, DEFAULT_SKEW_MS, &mut cache).is_ok());
        // Same nonce again is a replay.
        assert!(verify(&k.public(), "ses_x", &req, 1_000, DEFAULT_SKEW_MS, &mut cache).is_err());
    }

    #[test]
    fn an_edited_body_fails() {
        let k = key();
        let mut req = SignedRequest::new("POST", "/v1/call", b"{}", 1_000, "N2", "ses_x");
        k.sign(&mut req);
        req.body = b"{ \"path\": \"../../etc/passwd\" }".to_vec();
        let mut cache = NonceCache::new();
        assert_eq!(verify(&k.public(), "ses_x", &req, 1_000, DEFAULT_SKEW_MS, &mut cache).unwrap_err().reason(), "signature invalid");
    }

    #[test]
    fn an_old_timestamp_fails() {
        let k = key();
        let mut req = SignedRequest::new("GET", "/v1/tools", b"", 1_000, "N3", "ses_x");
        k.sign(&mut req);
        let mut cache = NonceCache::new();
        assert!(verify(&k.public(), "ses_x", &req, 60_000, DEFAULT_SKEW_MS, &mut cache).is_err());
    }

    #[test]
    fn another_session_fails() {
        let k = key();
        let mut req = SignedRequest::new("GET", "/v1/tools", b"", 1_000, "N4", "ses_old");
        k.sign(&mut req);
        let mut cache = NonceCache::new();
        assert_eq!(verify(&k.public(), "ses_new", &req, 1_000, DEFAULT_SKEW_MS, &mut cache).unwrap_err().reason(), "wrong session");
    }

    #[test]
    fn a_different_key_fails() {
        let k = key();
        let other = AgentKey::from_seed(&[9u8; 32]);
        let mut req = SignedRequest::new("GET", "/v1/tools", b"", 1_000, "N5", "ses_x");
        k.sign(&mut req);
        let mut cache = NonceCache::new();
        assert!(verify(&other.public(), "ses_x", &req, 1_000, DEFAULT_SKEW_MS, &mut cache).is_err());
    }

    /// Every refusal reports the same code, so the wire never says which part was wrong.
    #[test]
    fn every_refusal_looks_the_same_on_the_wire() {
        let k = key();
        let mut cache = NonceCache::new();
        let mut good = SignedRequest::new("GET", "/v1/x", b"", 1_000, "N6", "ses_x");
        k.sign(&mut good);

        let mut bad_sig = good.clone();
        bad_sig.sig = b64_encode(&[0u8; 64]);
        let mut cross = good.clone();
        cross.session_id = "ses_other".to_string();

        let a = verify(&k.public(), "ses_x", &bad_sig, 1_000, DEFAULT_SKEW_MS, &mut cache).unwrap_err();
        let b = verify(&k.public(), "ses_x", &cross, 1_000, DEFAULT_SKEW_MS, &mut cache).unwrap_err();
        assert_eq!(a.code(), b.code());
    }
}
