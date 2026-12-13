//! Boundary six: the shapes that cross the boundary.
//!
//! One envelope for every answer, one error shape, jobs with cursors. Kept here rather than in the server so a
//! test can assert a shape without starting a listener.

use serde_json::{json, Value};

// Unchanged by 1.10.0, deliberately. Two routes were withdrawn (O-14), and the tempting move is to bump this so an
// agent that still calls `/px1/fs/delete_tree` is refused by the version rather than by a 404 — but a bump refuses *every*
// agent, including the ones that only ever call `fs.read`, on the strength of a header they cannot negotiate. A 404 with
// a sentence is a smaller lie than locking out a working session over a route it does not use.
pub const PROTOCOL: &str = "px1";

pub mod codes {
    pub const AUTH_BAD_SIGNATURE: &str = "px1.auth.bad_signature";
    pub const AUTH_EXPIRED: &str = "px1.auth.expired";
    pub const AUTH_REVOKED: &str = "px1.auth.revoked";
    pub const POLICY_DENIED: &str = "px1.policy.denied";
    pub const POLICY_NEEDS_APPROVAL: &str = "px1.policy.needs_approval";
    pub const SESSION_PAUSED: &str = "px1.session.paused";
    pub const SESSION_ALREADY_ACTIVE: &str = "px1.session.already_active";
    pub const PROTO_VERSION_UNSUPPORTED: &str = "px1.proto.version_unsupported";
    // There is no generic `px1.jail`: a refused path is answered with the reason, `px1.jail.<kind>`, and the list of
    // kinds is `jail::RefusalKind`. The constant that used to sit here was never sent by anything, and the note handed
    // to an agent went on to name a code built from it that nothing sends either (O-21).
    pub const BUDGET_EXHAUSTED: &str = "px1.budget.exhausted";
    /// Transport level. These are answered before the gate runs, because the request never became a job.
    pub const BAD_REQUEST: &str = "px1.request.bad_request";
    pub const TOO_LARGE: &str = "px1.request.too_large";
    pub const NOT_FOUND: &str = "px1.request.not_found";
    pub const WRONG_METHOD: &str = "px1.request.wrong_method";
    pub const UNKNOWN_TOOL: &str = "px1.tool.unknown_tool";
    pub const UNKNOWN_COMMAND: &str = "px1.tool.unknown_command";

    /// Every code above, in one list, because two documents tell an agent to act on these codes and a document that
    /// names a code nothing sends is a document that sends an agent looking for a refusal that never comes (O-21).
    /// A code added to this module and not to this list fails the tests that check the documents.
    pub const ALL: [&str; 15] = [
        AUTH_BAD_SIGNATURE,
        AUTH_EXPIRED,
        AUTH_REVOKED,
        POLICY_DENIED,
        POLICY_NEEDS_APPROVAL,
        SESSION_PAUSED,
        SESSION_ALREADY_ACTIVE,
        PROTO_VERSION_UNSUPPORTED,
        BUDGET_EXHAUSTED,
        BAD_REQUEST,
        TOO_LARGE,
        NOT_FOUND,
        WRONG_METHOD,
        UNKNOWN_TOOL,
        UNKNOWN_COMMAND,
    ];
}

pub fn ok(id: &str, at_ms: u64, result: Value) -> Value {
    json!({ "v": PROTOCOL, "ok": true, "id": id, "ts": at_ms, "result": result })
}

pub fn err(id: &str, at_ms: u64, error: Value) -> Value {
    json!({ "v": PROTOCOL, "ok": false, "id": id, "ts": at_ms, "error": error })
}

/// Every long operation is a job. The agent polls the cursor and never holds a connection open, because the
/// tunnel caps in flight requests and does not stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobView {
    pub job_id: String,
    pub cursor: u64,
    pub poll_after_ms: u64,
    pub truncated_before: Option<u64>,
    pub done: bool,
}

impl JobView {
    pub fn to_json(&self) -> Value {
        json!({
            "job_id": self.job_id,
            "cursor": self.cursor,
            "poll_after_ms": self.poll_after_ms,
            "truncated_before": self.truncated_before,
            "done": self.done,
        })
    }
}
