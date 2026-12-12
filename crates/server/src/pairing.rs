//! The room a stranger waits in.
//!
//! A public address means anyone who learns it can knock. The knock is not the problem; the problem would be
//! letting a knock in. So the sequence is built so that the human holds the only thing that opens the door:
//!
//! 1. An agent asks, proving it holds the private half of the key it names.
//! 2. The app makes a twelve symbol code and puts it on the screen, where the agent cannot see it.
//! 3. The human reads that code to the agent they are talking to.
//! 4. The agent sends the code back, and only then is it admitted.
//!
//! The code is never returned in an HTTP response. If it were, the agent could approve itself and the human would
//! be decoration. This is the whole reason the room exists.
//!
//! One request at a time, a few minutes to act, and a cooldown after a wrong guess, all of which live in the core
//! pairing desk rather than here.

use proxtrace_core::pairing::{PairError, PairingDesk};
use proxtrace_core::rng::OsRng;
use proxtrace_core::time::{Clock, SystemClock};

/// What the screen needs to know. Only the app ever sees these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Someone asked, and this is the code to read out to them.
    Asking { name: String, code: String },
    /// The code was wrong. The wait is deliberate and the screen should say so.
    Refused { name: String, code: &'static str },
    /// Admitted. From here the agent can make calls.
    Paired { name: String, public: [u8; 32] },
    /// An act that happened, with the facts the record deliberately does not keep.
    ///
    /// The record holds a summary — `notes.md (18 bytes)` — because a record that kept what was written would be a
    /// second copy of the folder. But a person looking at the Session tab and pressing Enter on a line wants the
    /// parameters, and the summary is not them. So the server says what it just did, here, once: `read.done`,
    /// `write.done`, `tool.done` and the rest, with label/value pairs the window can draw.
    ///
    /// This is not evidence and is not written down anywhere. It exists in the window's memory for as long as the
    /// window lives, and the pane that shows it says so.
    Act { kind: String, facts: Vec<(String, String)> },
}

#[derive(Clone, Debug)]
struct Candidate {
    name: String,
    public: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairedAgent {
    pub name: String,
    pub public: [u8; 32],
}

pub struct PairingRoom {
    desk: PairingDesk,
    candidate: Option<Candidate>,
    paired: Option<PairedAgent>,
    clock: Box<dyn Clock>,
}

impl PairingRoom {
    pub fn new() -> Self {
        PairingRoom { desk: PairingDesk::new(), candidate: None, paired: None, clock: Box::new(SystemClock) }
    }

    /// For a machine that was paired on a previous run, so the agent does not have to be let in every morning.
    pub fn already_paired(name: String, public: [u8; 32]) -> Self {
        let mut room = PairingRoom::new();
        room.paired = Some(PairedAgent { name, public });
        room
    }

    pub fn paired_public(&self) -> Option<[u8; 32]> {
        self.paired.as_ref().map(|p| p.public)
    }

    pub fn paired(&self) -> Option<&PairedAgent> {
        self.paired.as_ref()
    }

    /// The key an ongoing conversation is with, if there is one. This is what a proof must be signed by.
    pub fn candidate_public(&self) -> Option<[u8; 32]> {
        self.candidate.as_ref().map(|c| c.public)
    }

    pub fn candidate_name(&self) -> Option<&str> {
        self.candidate.as_ref().map(|c| c.name.as_str())
    }

    /// A stranger asked. Returns the code for the screen, and never for the wire.
    pub fn begin(&mut self, name: &str, public: [u8; 32]) -> Result<String, PairError> {
        if self.paired.is_some() {
            // One agent per session. A second one is refused rather than queued, because a queue is a list of
            // people waiting for a door that will not open for them.
            return Err(PairError::PendingExists);
        }
        self.desk.expire(self.clock.as_ref());
        // A new asker replaces a stale candidate, so an abandoned request cannot hold the room forever.
        self.candidate = Some(Candidate { name: name.trim().to_string(), public });
        let code = self.desk.issue(self.clock.as_ref(), &OsRng)?;
        Ok(code)
    }

    /// The code came back. Only then does anyone get in.
    pub fn prove(&mut self, code: &str) -> Result<PairedAgent, PairError> {
        let candidate = self.candidate.clone().ok_or(PairError::NoCode)?;
        self.desk.expire(self.clock.as_ref());
        self.desk.present(&candidate.name, code, self.clock.as_ref())?;
        let approved = self.desk.approve(self.clock.as_ref())?;
        let agent = PairedAgent { name: approved.name, public: candidate.public };
        self.paired = Some(agent.clone());
        self.candidate = None;
        Ok(agent)
    }

    /// Forget the pairing, so the next stranger has to start again. The human's own door.
    pub fn forget(&mut self) {
        self.paired = None;
        self.candidate = None;
    }

    /// Give up on a request nobody answered. Called on a timer so a code does not sit open.
    pub fn expire(&mut self) {
        self.desk.expire(self.clock.as_ref());
        if !self.desk.has_code() {
            self.candidate = None;
        }
    }
}

impl Default for PairingRoom {
    fn default() -> Self {
        PairingRoom::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room() -> PairingRoom {
        PairingRoom::new()
    }

    #[test]
    fn an_asker_gets_a_code_and_does_not_get_in() {
        let mut desk = room();
        let code = desk.begin("laptop", [1u8; 32]).unwrap();
        assert_eq!(code.chars().count(), proxtrace_core::pairing::CODE_LEN);
        assert!(desk.paired().is_none());
        assert_eq!(desk.candidate_name(), Some("laptop"));
    }

    #[test]
    fn the_code_lets_that_one_agent_in_and_only_once() {
        let mut desk = room();
        let code = desk.begin("laptop", [2u8; 32]).unwrap();
        let agent = desk.prove(&code).unwrap();
        assert_eq!(agent.name, "laptop");
        assert_eq!(agent.public, [2u8; 32]);
        assert!(desk.prove(&code).is_err(), "a used code let someone in twice");
    }

    #[test]
    fn a_wrong_code_is_refused_and_costs_the_asker_time() {
        let mut desk = room();
        let code = desk.begin("laptop", [3u8; 32]).unwrap();
        assert_eq!(desk.prove("ZZZZZZZZZZZZ").unwrap_err(), PairError::CodeMismatch);
        // The cooldown is the point: even the right code fails immediately afterwards.
        assert!(matches!(desk.prove(&code).unwrap_err(), PairError::Cooldown(_)));
        assert!(desk.paired().is_none());
    }

    #[test]
    fn a_second_agent_is_refused_once_one_is_in() {
        let mut desk = room();
        let code = desk.begin("laptop", [4u8; 32]).unwrap();
        desk.prove(&code).unwrap();
        assert_eq!(desk.begin("other", [5u8; 32]).unwrap_err(), PairError::PendingExists);
    }

    #[test]
    fn proving_when_nobody_asked_is_refused() {
        let mut desk = room();
        assert_eq!(desk.prove("AAAAAAAAAAAA").unwrap_err(), PairError::NoCode);
    }

    #[test]
    fn a_machine_paired_before_starts_paired() {
        let mut desk = PairingRoom::already_paired("desktop".to_string(), [6u8; 32]);
        assert_eq!(desk.paired_public(), Some([6u8; 32]));
        assert!(desk.begin("other", [7u8; 32]).is_err());
    }

    #[test]
    fn forgetting_lets_a_new_agent_ask_again() {
        let mut desk = room();
        let code = desk.begin("laptop", [8u8; 32]).unwrap();
        desk.prove(&code).unwrap();
        desk.forget();
        // A new code, a new asker, and no inherited permission.
        let code = desk.begin("phone", [9u8; 32]).unwrap();
        assert_eq!(desk.prove(&code).unwrap().name, "phone");
    }
}
