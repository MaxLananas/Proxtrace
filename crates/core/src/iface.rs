//! Boundary nine: intents in, events out.
//!
//! The screens and the HTTP layer both talk to this and to nothing else. It is a pure reduction over the session
//! state and the pairing desk, so the same intents replay to the same events, which is what makes the whole
//! flow testable without a terminal or a socket.

use crate::pairing::PairingDesk;
use crate::rng::Rng;
use crate::session::{next, State, Transition};
use crate::time::Clock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    IssueCode,
    Present { name: String, code: String },
    Approve,
    Deny,
    Pause,
    Resume,
    Revoke,
    End,
    Tick,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    CodeIssued { code: String },
    Pending { name: String },
    Admitted { agent_id: String },
    Paused,
    Resumed,
    Revoked,
    Ended,
    Refused { code: &'static str, message: String },
    Nothing,
}

pub struct View {
    pub state: State,
    pub pending: Option<String>,
    pub session_id: String,
    pub agent_id: Option<String>,
}

impl View {
    pub fn new(session_id: impl Into<String>) -> Self {
        View { state: State::Unpaired, pending: None, session_id: session_id.into(), agent_id: None }
    }
}

pub fn reduce(view: &mut View, desk: &mut PairingDesk, intent: Intent, clock: &dyn Clock, rng: &dyn Rng) -> Vec<Event> {
    match intent {
        Intent::IssueCode => {
            if let Err(e) = next(view.state, Transition::IssueCode) {
                return refused(e.code(), e.message());
            }
            desk.expire(clock);
            match desk.issue(clock, rng) {
                Ok(code) => {
                    view.state = State::PairingIssued;
                    vec![Event::CodeIssued { code }]
                }
                Err(e) => refused(e.code(), &e.to_error().message),
            }
        }

        Intent::Present { name, code } => {
            if let Err(e) = next(view.state, Transition::AgentPresented) {
                return refused(e.code(), e.message());
            }
            match desk.present(&name, &code, clock) {
                Ok(()) => {
                    view.state = State::PendingApproval;
                    view.pending = Some(name.clone());
                    vec![Event::Pending { name }]
                }
                Err(e) => refused(e.code(), &e.to_error().message),
            }
        }

        Intent::Approve => match desk.approve(clock) {
            Ok(_) => match next(view.state, Transition::HumanApproved) {
                Ok(state) => {
                    view.state = state;
                    view.pending = None;
                    // The agent id is issued by the caller that verified the key; here it echoes what it was given.
                    let agent = view.agent_id.clone().unwrap_or_else(|| "agt_pending".to_string());
                    vec![Event::Admitted { agent_id: agent }]
                }
                Err(e) => refused(e.code(), e.message()),
            },
            Err(e) => refused(e.code(), &e.to_error().message),
        },

        Intent::Deny => match next(view.state, Transition::HumanDenied) {
            Ok(state) => {
                view.state = state;
                view.pending = None;
                let _ = desk.deny(clock);
                vec![Event::Refused { code: "px1.session.human_denied", message: "the human refused".to_string() }]
            }
            Err(e) => refused(e.code(), e.message()),
        },

        Intent::Pause => shift(view, Transition::Pause, Event::Paused),
        Intent::Resume => shift(view, Transition::Resume, Event::Resumed),
        Intent::Revoke => shift(view, Transition::Revoke, Event::Revoked),
        Intent::End => shift(view, Transition::End, Event::Ended),

        Intent::Tick => {
            desk.expire(clock);
            if desk.has_pending() {
                vec![Event::Nothing]
            } else if view.state == State::PendingApproval {
                if let Ok(state) = next(view.state, Transition::ClockExpired) {
                    view.state = state;
                    view.pending = None;
                }
                vec![Event::Nothing]
            } else {
                vec![Event::Nothing]
            }
        }
    }
}

fn shift(view: &mut View, t: Transition, ok: Event) -> Vec<Event> {
    match next(view.state, t) {
        Ok(state) => {
            view.state = state;
            vec![ok]
        }
        Err(e) => refused(e.code(), e.message()),
    }
}

fn refused(code: &'static str, message: &str) -> Vec<Event> {
    vec![Event::Refused { code, message: message.to_string() }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::SeededRng;
    use crate::time::FakeClock;

    fn harness() -> (View, PairingDesk, FakeClock, SeededRng) {
        (View::new("ses_test"), PairingDesk::new(), FakeClock::new(1_000), SeededRng::new(7))
    }

    #[test]
    fn the_happy_path_runs_in_order() {
        let (mut view, mut desk, clock, rng) = harness();
        let issued = reduce(&mut view, &mut desk, Intent::IssueCode, &clock, &rng);
        let code = match &issued[0] {
            Event::CodeIssued { code } => code.clone(),
            other => panic!("expected a code, got {:?}", other),
        };
        assert_eq!(view.state, State::PairingIssued);

        reduce(&mut view, &mut desk, Intent::Present { name: "shard".into(), code }, &clock, &rng);
        assert_eq!(view.state, State::PendingApproval);
        assert_eq!(view.pending.as_deref(), Some("shard"));

        let done = reduce(&mut view, &mut desk, Intent::Approve, &clock, &rng);
        assert!(matches!(done[0], Event::Admitted { .. }));
        assert_eq!(view.state, State::Admitted);
    }

    #[test]
    fn a_second_agent_is_refused_while_one_is_admitted() {
        let (mut view, mut desk, clock, rng) = harness();
        let code = match &reduce(&mut view, &mut desk, Intent::IssueCode, &clock, &rng)[0] {
            Event::CodeIssued { code } => code.clone(),
            _ => unreachable!(),
        };
        reduce(&mut view, &mut desk, Intent::Present { name: "first".into(), code: code.clone() }, &clock, &rng);
        reduce(&mut view, &mut desk, Intent::Approve, &clock, &rng);

        let out = reduce(&mut view, &mut desk, Intent::Present { name: "second".into(), code }, &clock, &rng);
        match &out[0] {
            Event::Refused { code, .. } => assert_eq!(*code, "px1.session.already_active"),
            other => panic!("second agent was not refused: {:?}", other),
        }
        assert_eq!(view.state, State::Admitted);
    }

    #[test]
    fn pause_does_not_admit_again() {
        let (mut view, mut desk, clock, rng) = harness();
        view.state = State::Paused;
        let out = reduce(&mut view, &mut desk, Intent::Resume, &clock, &rng);
        assert_eq!(out[0], Event::Resumed);
        assert_eq!(view.state, State::Admitted);
    }

    /// Same inputs, same events. Nothing here reads the wall clock or the real generator.
    #[test]
    fn replaying_the_same_intents_gives_the_same_events() {
        let run = || {
            let (mut view, mut desk, clock, rng) = harness();
            let mut log = Vec::new();
            log.extend(reduce(&mut view, &mut desk, Intent::IssueCode, &clock, &rng));
            let code = match &log[0] {
                Event::CodeIssued { code } => code.clone(),
                _ => unreachable!(),
            };
            clock.advance(10);
            log.extend(reduce(&mut view, &mut desk, Intent::Present { name: "shard".into(), code }, &clock, &rng));
            log.extend(reduce(&mut view, &mut desk, Intent::Approve, &clock, &rng));
            log.extend(reduce(&mut view, &mut desk, Intent::Pause, &clock, &rng));
            log.extend(reduce(&mut view, &mut desk, Intent::Revoke, &clock, &rng));
            (log, view.state)
        };
        assert_eq!(run(), run());
    }
}
