//! Boundary five: the states a session can be in, and the inputs that move it.
//!
//! Written as an explicit table so an illegal move is an error rather than a bug found later. The interesting
//! refusals all live here: a second agent while one is admitted, a code presented twice, anything after revoke.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Unpaired,
    PairingIssued,
    PendingApproval,
    Admitted,
    Paused,
    Revoked,
    Ended,
}

impl State {
    pub fn as_str(&self) -> &'static str {
        match self {
            State::Unpaired => "unpaired",
            State::PairingIssued => "pairing_issued",
            State::PendingApproval => "pending_approval",
            State::Admitted => "admitted",
            State::Paused => "paused",
            State::Revoked => "revoked",
            State::Ended => "ended",
        }
    }

    pub fn holds_agent(&self) -> bool {
        matches!(self, State::Admitted | State::Paused)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    IssueCode,
    AgentPresented,
    ClockExpired,
    HumanApproved,
    HumanDenied,
    Pause,
    Resume,
    Revoke,
    End,
}

impl Transition {
    pub fn as_str(&self) -> &'static str {
        match self {
            Transition::IssueCode => "issue_code",
            Transition::AgentPresented => "agent_presented",
            Transition::ClockExpired => "clock_expired",
            Transition::HumanApproved => "human_approved",
            Transition::HumanDenied => "human_denied",
            Transition::Pause => "pause",
            Transition::Resume => "resume",
            Transition::Revoke => "revoke",
            Transition::End => "end",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionError {
    AlreadyActive,
    NotPending,
    NotAdmitted,
    NotIssued,
    Terminal,
    Illegal,
}

impl SessionError {
    pub fn code(&self) -> &'static str {
        match self {
            SessionError::AlreadyActive => "px1.session.already_active",
            SessionError::NotPending => "px1.session.not_pending",
            SessionError::NotAdmitted => "px1.session.not_admitted",
            SessionError::NotIssued => "px1.session.not_issued",
            SessionError::Terminal => "px1.session.ended",
            SessionError::Illegal => "px1.session.illegal",
        }
    }

    /// Every refusal says the same thing about who is already here, because the reason is not the agent's
    /// business and the difference is a probe the app should not answer.
    pub fn message(&self) -> &'static str {
        match self {
            SessionError::AlreadyActive => "a session is already active",
            SessionError::NotPending => "nothing is waiting for approval",
            SessionError::NotAdmitted => "no agent is admitted",
            SessionError::NotIssued => "no pairing code is open",
            SessionError::Terminal => "this session has ended",
            SessionError::Illegal => "that is not possible here",
        }
    }
}

pub fn next(state: State, t: Transition) -> Result<State, SessionError> {
    use State::*;
    use Transition::*;

    if state == Ended {
        return Err(SessionError::Terminal);
    }
    if state == Revoked && t != End {
        return Err(SessionError::Terminal);
    }

    match (state, t) {
        (Unpaired, IssueCode) | (PairingIssued, IssueCode) => Ok(PairingIssued),
        (PairingIssued, AgentPresented) => Ok(PendingApproval),
        (PairingIssued, ClockExpired) => Ok(Unpaired),
        (PendingApproval, ClockExpired) => Ok(PairingIssued),
        (PendingApproval, HumanApproved) => Ok(Admitted),
        (PendingApproval, HumanDenied) => Ok(PairingIssued),
        (Admitted, Pause) => Ok(Paused),
        (Paused, Resume) => Ok(Admitted),
        (Admitted, Revoke) | (Paused, Revoke) => Ok(Revoked),
        (_, End) => Ok(Ended),

        // The refusals that matter.
        (Admitted, IssueCode) | (Paused, IssueCode) => Err(SessionError::AlreadyActive),
        (Admitted, AgentPresented) | (Paused, AgentPresented) => Err(SessionError::AlreadyActive),
        (PendingApproval, AgentPresented) => Err(SessionError::NotPending),
        (PendingApproval, IssueCode) => Err(SessionError::NotPending),
        (Unpaired, AgentPresented) => Err(SessionError::NotIssued),
        (Unpaired, HumanApproved) | (Unpaired, HumanDenied) => Err(SessionError::NotPending),
        (PairingIssued, HumanApproved) | (PairingIssued, HumanDenied) => Err(SessionError::NotPending),
        (Admitted, Resume) | (Paused, Pause) => Err(SessionError::Illegal),
        (Unpaired, Pause) | (Unpaired, Resume) | (Unpaired, Revoke) => Err(SessionError::NotAdmitted),
        (PairingIssued, Pause) | (PairingIssued, Resume) | (PairingIssued, Revoke) => Err(SessionError::NotAdmitted),
        (PendingApproval, Pause) | (PendingApproval, Resume) => Err(SessionError::NotAdmitted),
        (PendingApproval, Revoke) => Ok(Revoked),
        _ => Err(SessionError::Illegal),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATES: [State; 7] =
        [State::Unpaired, State::PairingIssued, State::PendingApproval, State::Admitted, State::Paused, State::Revoked, State::Ended];
    const INPUTS: [Transition; 9] = [
        Transition::IssueCode,
        Transition::AgentPresented,
        Transition::ClockExpired,
        Transition::HumanApproved,
        Transition::HumanDenied,
        Transition::Pause,
        Transition::Resume,
        Transition::Revoke,
        Transition::End,
    ];

    /// Every pair is defined. Silence would mean a state nobody thought about.
    #[test]
    fn every_pair_has_an_answer() {
        for s in STATES {
            for t in INPUTS {
                let _ = next(s, t);
            }
        }
    }

    #[test]
    fn second_agent_is_refused_while_one_is_admitted() {
        assert_eq!(next(State::Admitted, Transition::AgentPresented), Err(SessionError::AlreadyActive));
        assert_eq!(next(State::Admitted, Transition::IssueCode), Err(SessionError::AlreadyActive));
        assert_eq!(next(State::Paused, Transition::AgentPresented), Err(SessionError::AlreadyActive));
    }

    #[test]
    fn two_pending_requests_are_refused() {
        assert_eq!(next(State::PendingApproval, Transition::AgentPresented), Err(SessionError::NotPending));
    }

    #[test]
    fn ended_is_terminal() {
        for t in INPUTS {
            if t == Transition::End {
                assert_eq!(next(State::Ended, t), Err(SessionError::Terminal));
            } else {
                assert_eq!(next(State::Ended, t), Err(SessionError::Terminal));
            }
        }
    }

    #[test]
    fn deny_returns_to_issued_not_to_approved() {
        assert_eq!(next(State::PendingApproval, Transition::HumanDenied), Ok(State::PairingIssued));
    }
}
