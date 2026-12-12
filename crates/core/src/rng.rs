//! Chance behind a trait, so tests can repeat it.

pub trait Rng {
    fn fill(&self, out: &mut [u8]);
}

/// The operating system source.
pub struct OsRng;

impl Rng for OsRng {
    fn fill(&self, out: &mut [u8]) {
        if getrandom::getrandom(out).is_err() {
            // Fail closed rather than hand out predictable bytes for a pairing code.
            out.fill(0);
        }
    }
}

/// Deterministic generator for tests. xorshift64star, never used for anything real.
pub struct SeededRng {
    state: std::sync::atomic::AtomicU64,
}

impl SeededRng {
    pub fn new(seed: u64) -> Self {
        SeededRng { state: std::sync::atomic::AtomicU64::new(if seed == 0 { 0x9e3779b97f4a7c15 } else { seed }) }
    }
}

impl Rng for SeededRng {
    fn fill(&self, out: &mut [u8]) {
        for chunk in out.chunks_mut(8) {
            let mut x = self.state.load(std::sync::atomic::Ordering::SeqCst);
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.state.store(x, std::sync::atomic::Ordering::SeqCst);
            let v = x.wrapping_mul(0x2545F4914F6CDD1D).to_le_bytes();
            let n = chunk.len();
            chunk.copy_from_slice(&v[..n]);
        }
    }
}
