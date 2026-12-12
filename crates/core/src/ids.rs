//! Identifiers. Crockford base32 so a human can read one aloud without ambiguity.

use crate::rng::Rng;

pub const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Encode the first `chars` symbols of the bit stream. Missing bits read as zero.
pub fn encode(bytes: &[u8], chars: usize) -> String {
    let mut out = String::with_capacity(chars);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut i = 0usize;
    while out.len() < chars {
        if bits < 5 {
            let b = if i < bytes.len() { bytes[i] } else { 0 };
            acc = (acc << 8) | b as u32;
            bits += 8;
            i += 1;
        }
        let shift = bits - 5;
        let idx = ((acc >> shift) & 0x1f) as usize;
        out.push(ALPHABET[idx] as char);
        bits = shift;
    }
    out
}

/// Accepts lower case and the usual confusions, because a human types this.
pub fn decode(s: &str) -> Option<Vec<u8>> {
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::new();
    for ch in s.chars() {
        let up = ch.to_ascii_uppercase();
        let idx = match up {
            '0' | 'O' => 0u8,
            '1' | 'I' | 'L' => 1,
            '2' => 2, '3' => 3, '4' => 4, '5' => 5, '6' => 6, '7' => 7, '8' => 8, '9' => 9,
            'A' => 10, 'B' => 11, 'C' => 12, 'D' => 13, 'E' => 14, 'F' => 15, 'G' => 16,
            'H' => 17, 'J' => 18, 'K' => 19, 'M' => 20, 'N' => 21, 'P' => 22, 'Q' => 23,
            'R' => 24, 'S' => 25, 'T' => 26, 'V' => 27, 'W' => 28, 'X' => 29, 'Y' => 30, 'Z' => 31,
            _ => return None,
        };
        acc = (acc << 5) | idx as u32;
        bits += 5;
        if bits >= 8 {
            out.push((acc >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    Some(out)
}

/// `ses_` plus base32 of blake3 over boot nonce, hostname and epoch.
pub fn session_id(boot_nonce: &[u8; 32], hostname: &str, epoch: u64) -> String {
    let mut h = blake3::Hasher::new();
    h.update(boot_nonce);
    h.update(b"|");
    h.update(hostname.as_bytes());
    h.update(b"|");
    h.update(&epoch.to_le_bytes());
    format!("ses_{}", encode(h.finalize().as_bytes(), 26))
}

pub fn agent_id(public_key: &[u8; 32]) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"agent|");
    h.update(public_key);
    format!("agt_{}", encode(h.finalize().as_bytes(), 20))
}

pub fn fresh_nonce(rng: &dyn Rng) -> String {
    let mut buf = [0u8; 16];
    rng.fill(&mut buf);
    encode(&buf, 26)
}
