//! The clock is a trait so a test can move time forward without sleeping.

use std::sync::atomic::{AtomicU64, Ordering};

pub type Millis = u64;

/// The clock travels with the server onto its own thread, so it has to be able to get there.
pub trait Clock: Send {
    fn now_ms(&self) -> Millis;
}

/// Real time, milliseconds since the unix epoch.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> Millis {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// Deterministic clock. Starts where the test says and only moves when told.
pub struct FakeClock {
    now: AtomicU64,
}

impl FakeClock {
    pub fn new(start: Millis) -> Self {
        FakeClock { now: AtomicU64::new(start) }
    }
    pub fn advance(&self, ms: Millis) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now_ms(&self) -> Millis {
        self.now.load(Ordering::SeqCst)
    }
}
