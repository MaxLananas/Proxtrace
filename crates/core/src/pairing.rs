//! Pairing: a short code, one pending request, and a human.
//!
//! The code is guessable in principle because the address is public, so the defence is length plus attention:
//! twelve symbols, single use, a few minutes, one request at a time, and a cooldown after a refusal so the
//! dialog cannot be worn down.

use crate::errors::ToolError;
use crate::ids;
use crate::rng::Rng;
use crate::time::{Clock, Millis};

pub const CODE_LEN: usize = 12;
pub const DEFAULT_TTL_MS: Millis = 300_000;
pub const COOLDOWN_MS: Millis = 30_000;
pub const MAX_NAME_LEN: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairError {
    CodeOpen,
    NoCode,
    CodeExpired,
    CodeMismatch,
    AlreadyUsed,
    PendingExists,
    NothingPending,
    Cooldown(u64),
    BadName(&'static str),
}

impl PairError {
    pub fn code(&self) -> &'static str {
        match self {
            PairError::CodeOpen => "px1.pair.code_open",
            PairError::NoCode => "px1.pair.no_code",
            PairError::CodeExpired => "px1.pair.expired",
            PairError::CodeMismatch => "px1.auth.bad_signature",
            PairError::AlreadyUsed => "px1.pair.already_used",
            PairError::PendingExists => "px1.session.already_active",
            PairError::NothingPending => "px1.session.not_pending",
            PairError::Cooldown(_) => "px1.pair.cooldown",
            PairError::BadName(_) => "px1.pair.bad_name",
        }
    }

    pub fn to_error(&self) -> ToolError {
        match self {
            PairError::Cooldown(ms) => ToolError::new(self.code(), "refused too recently")
                .hint(format!("wait {} seconds and ask the human again", ms / 1000)),
            PairError::CodeMismatch => ToolError::new(self.code(), "the pairing code was not accepted")
                .hint("ask the human for the code shown in the app; it changes every few minutes"),
            PairError::BadName(why) => ToolError::new(self.code(), format!("that name is not usable: {}", why))
                .hint("use plain text, one line, under 64 characters"),
            other => ToolError::new(other.code(), other.message()),
        }
    }

    fn message(&self) -> &'static str {
        match self {
            PairError::CodeOpen => "a code is already open",
            PairError::NoCode => "no code has been issued",
            PairError::CodeExpired => "the code has expired",
            PairError::CodeMismatch => "the code was not accepted",
            PairError::AlreadyUsed => "the code has been used",
            PairError::PendingExists => "a request is already waiting",
            PairError::NothingPending => "nothing is waiting",
            PairError::Cooldown(_) => "refused too recently",
            PairError::BadName(_) => "the name is not usable",
        }
    }
}

struct Code {
    text: String,
    expires_at: Millis,
}

pub struct Pending {
    pub name: String,
    pub presented_at: Millis,
}

#[derive(Default)]
pub struct PairingDesk {
    code: Option<Code>,
    used: bool,
    pending: Option<Pending>,
    cooldown_until: Millis,
    denials: u32,
}

impl PairingDesk {
    pub fn new() -> Self {
        PairingDesk::default()
    }

    pub fn issue(&mut self, clock: &dyn Clock, rng: &dyn Rng) -> Result<String, PairError> {
        if self.pending.is_some() {
            return Err(PairError::PendingExists);
        }
        let now = clock.now_ms();
        if now < self.cooldown_until {
            return Err(PairError::Cooldown(self.cooldown_until - now));
        }
        let mut bytes = [0u8; 8];
        rng.fill(&mut bytes);
        let text = ids::encode(&bytes, CODE_LEN);
        self.code = Some(Code { text: text.clone(), expires_at: now + DEFAULT_TTL_MS });
        self.used = false;
        Ok(text)
    }

    pub fn present(&mut self, name: &str, code: &str, clock: &dyn Clock) -> Result<(), PairError> {
        check_name(name)?;
        if self.pending.is_some() {
            return Err(PairError::PendingExists);
        }
        let now = clock.now_ms();
        if now < self.cooldown_until {
            return Err(PairError::Cooldown(self.cooldown_until - now));
        }
        let open = self.code.as_ref().ok_or(PairError::NoCode)?;
        if now > open.expires_at {
            return Err(PairError::CodeExpired);
        }
        if self.used {
            return Err(PairError::AlreadyUsed);
        }
        if normalise(code) != normalise(&open.text) {
            // A wrong guess starts the cooldown, so the dialog cannot be flooded.
            self.cooldown_until = now + COOLDOWN_MS;
            return Err(PairError::CodeMismatch);
        }
        self.pending = Some(Pending { name: name.trim().to_string(), presented_at: now });
        Ok(())
    }

    /// The human said yes. The code dies here.
    pub fn approve(&mut self, clock: &dyn Clock) -> Result<Pending, PairError> {
        let pending = self.pending.take().ok_or(PairError::NothingPending)?;
        self.used = true;
        self.code = None;
        let _ = clock.now_ms();
        Ok(pending)
    }

    /// The human said no. A cooldown follows, and the code stays open but unused so a real agent can retry.
    pub fn deny(&mut self, clock: &dyn Clock) -> Result<(), PairError> {
        if self.pending.take().is_none() {
            return Err(PairError::NothingPending);
        }
        self.denials += 1;
        self.cooldown_until = clock.now_ms() + COOLDOWN_MS;
        Ok(())
    }

    pub fn expire(&mut self, clock: &dyn Clock) {
        let now = clock.now_ms();
        if let Some(code) = &self.code {
            if now > code.expires_at {
                self.code = None;
            }
        }
        if let Some(p) = &self.pending {
            if now > p.presented_at + DEFAULT_TTL_MS {
                self.pending = None;
            }
        }
    }

    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Whether a code is open right now. The room uses this to drop a candidate whose code has expired.
    pub fn has_code(&self) -> bool {
        self.code.is_some()
    }

    pub fn denials(&self) -> u32 {
        self.denials
    }
}

/// Names arrive from a stranger, so they are checked for length, control characters, and the bidi overrides that
/// can make one name render as another.
fn check_name(name: &str) -> Result<(), PairError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(PairError::BadName("empty"));
    }
    if trimmed.chars().count() > MAX_NAME_LEN {
        return Err(PairError::BadName("too long"));
    }
    if trimmed.chars().any(|c| (c as u32) < 0x20 || (c as u32) == 0x7f) {
        return Err(PairError::BadName("control character"));
    }
    if trimmed.chars().any(|c| matches!(c,
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{061c}'))
    {
        return Err(PairError::BadName("direction override"));
    }
    Ok(())
}

fn normalise(code: &str) -> String {
    code.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::SeededRng;
    use crate::time::FakeClock;

    fn setup() -> (FakeClock, SeededRng, PairingDesk) {
        (FakeClock::new(1_000), SeededRng::new(42), PairingDesk::new())
    }

    #[test]
    fn code_is_twelve_symbols_and_verifies_once() {
        let (clock, rng, mut desk) = setup();
        let code = desk.issue(&clock, &rng).unwrap();
        assert_eq!(code.chars().count(), CODE_LEN);
        desk.present("shard", &code, &clock).unwrap();
        assert!(desk.has_pending());
        desk.approve(&clock).unwrap();
        // The same code cannot be used again.
        assert_eq!(desk.present("other", &code, &clock).unwrap_err(), PairError::NoCode);
    }

    #[test]
    fn a_wrong_code_starts_a_cooldown() {
        let (clock, rng, mut desk) = setup();
        desk.issue(&clock, &rng).unwrap();
        assert_eq!(desk.present("shard", "000000000000", &clock).unwrap_err(), PairError::CodeMismatch);
        assert!(matches!(desk.present("shard", "000000000000", &clock).unwrap_err(), PairError::Cooldown(_)));
    }

    #[test]
    fn only_one_request_waits_at_a_time() {
        let (clock, rng, mut desk) = setup();
        let code = desk.issue(&clock, &rng).unwrap();
        desk.present("first", &code, &clock).unwrap();
        assert_eq!(desk.present("second", &code, &clock).unwrap_err(), PairError::PendingExists);
    }

    #[test]
    fn code_expires() {
        let (clock, rng, mut desk) = setup();
        let code = desk.issue(&clock, &rng).unwrap();
        clock.advance(DEFAULT_TTL_MS + 1);
        assert_eq!(desk.present("shard", &code, &clock).unwrap_err(), PairError::CodeExpired);
    }

    #[test]
    fn lower_case_and_confusable_characters_still_work() {
        let (clock, rng, mut desk) = setup();
        let code = desk.issue(&clock, &rng).unwrap();
        let typed = code.to_lowercase().replace('0', "o").replace('1', "l");
        desk.present("shard", &typed, &clock).unwrap();
    }

    #[test]
    fn names_with_direction_overrides_are_refused() {
        let (clock, rng, mut desk) = setup();
        let code = desk.issue(&clock, &rng).unwrap();
        let evil = format!("{}\u{202e}gnp.exe", "shard");
        assert!(matches!(desk.present(&evil, &code, &clock).unwrap_err(), PairError::BadName(_)));
    }
}
