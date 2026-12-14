//! The local server behind the tunnel.
//!
//! The tunnel is a public front door, so every request is treated as hostile until the signature proves
//! otherwise. The order is fixed and cannot be rearranged without weakening something:
//!
//! 1. Parse. Bounded, because reading an unbounded body is the cheapest attack available.
//! 2. Check the protocol version, so an old or invented client is told plainly rather than misread.
//! 3. Authenticate. All five signed headers, one signature, one refusal code for every reason.
//! 4. Route. Unknown paths are answered only after the gate, so an unauthenticated scanner learns nothing.
//! 5. Act through the kernel, which is where the session, the policy, the folder line and the audit log live.
//!
//! What this layer must never do is decide anything about files. It parses, it authenticates, it translates.
//! Every judgement belongs to the kernel, so there is one place where a refusal can be reasoned about.

pub mod ask;
pub mod accessibility;
pub mod chat;
pub mod desktop;
pub mod host;
pub mod mission;
pub mod http1;
pub mod pairing;
pub mod tools;

use ask::{Answer, AskDesk};
use http1::{ParseError, Parsed, Response};
use proxtrace_core::auth::{self, NonceCache, SignedRequest};
use proxtrace_core::kernel::{Kernel, KernelError};
use proxtrace_core::perm::{Admission, Mode, ToolPerms};
use pairing::{Notice, PairingRoom};
use tools::{capability, ToolHost};
use proxtrace_core::errors::ToolError;
use proxtrace_core::tool::Access;
use proxtrace_core::wire::{codes, err, ok, PROTOCOL};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// The header that carries the protocol version. Required, and checked before anything else can be believed.
pub const PROTO_HEADER: &str = "x-px-proto";
pub const AGENT_HEADER: &str = "x-px-agent";
pub const TS_HEADER: &str = "x-px-ts";
pub const NONCE_HEADER: &str = "x-px-nonce";
pub const SIG_HEADER: &str = "x-px-sig";
pub const SESSION_HEADER: &str = "x-px-session";
pub const ID_HEADER: &str = "x-px-id";

/// Pairing happens before there is a session, so these two requests are signed with this word instead of one. It
/// is a constant rather than an empty string so a missing session header is a refusal, not a coincidence.
pub const PAIR_SESSION: &str = "pair";

/// A request that has been parsed and authenticated, and is waiting only to be done.
///
/// It exists so the two halves of a request can happen with something else in between: the question, which takes as
/// long as a person takes. Everything the answer needs is in here.
pub struct Prechecked {
    parsed: Parsed,
    id: String,
    host_ticket: Option<(u64, host::Spec, bool)>,
    desktop_ticket: Option<(u64, desktop::Request, bool)>,
    input_ticket: Option<(u64, u64, String, bool)>,
}

pub struct Server {
    chat: Arc<Mutex<chat::Chat>>,
    host: Arc<Mutex<host::Host>>,
    /// Shared with the screen, because a person at the keyboard may take a write back without an agent asking.
    /// One kernel, one lock, and every entry point goes through it.
    kernel: Arc<Mutex<Kernel>>,
    room: PairingRoom,
    session_id: String,
    skew_ms: u64,
    nonces: NonceCache,
    /// Where the screen is told what happened. The app owns the other end.
    notices: Sender<Notice>,
    /// The tools this session may call. The server asks, it never starts anything itself.
    tools: Box<dyn ToolHost>,
    /// Which tools run unasked, wait for a person, or do not run at all. Shared with the window, so a change made on
    /// the Policy tab is in force for the next request rather than the next launch.
    perms: Arc<Mutex<ToolPerms>>,
    /// Where an ask waits for its answer. Shared with the window for the same reason.
    desk: AskDesk,
    /// Whether a correct code is the whole door, or only half of it.
    admission: Arc<Mutex<Admission>>,
}

/// Turning thirty two bytes into a key that can check a signature, and back into bytes that can be compared.
/// Both directions in one place, because a mismatch between them is a hole that nothing else would notice.
pub mod ed25519_key {
    pub fn verifying(bytes: &[u8; 32]) -> Option<ed25519_dalek::VerifyingKey> {
        ed25519_dalek::VerifyingKey::from_bytes(bytes).ok()
    }
}

impl Server {
    /// `room` starts either empty or already paired from a previous run, and it is the only thing that decides
    /// who may call. Nothing here admits anyone.
    pub fn new(
        kernel: Kernel,
        room: PairingRoom,
        session_id: &str,
        notices: Sender<Notice>,
        tools: Box<dyn ToolHost>,
    ) -> Self {
        Server::new_shared(Arc::new(Mutex::new(kernel)), room, session_id, notices, tools)
    }

    /// For an app that keeps its own handle on the kernel, so the screen and the wire share one history.
    pub fn new_shared(
        kernel: Arc<Mutex<Kernel>>,
        room: PairingRoom,
        session_id: &str,
        notices: Sender<Notice>,
        tools: Box<dyn ToolHost>,
    ) -> Server {
        let admitted = room.paired().is_some();
        let server = Server {
            chat: Arc::new(Mutex::new(chat::Chat::default())),
            host: Arc::new(Mutex::new(host::Host::default())),
            kernel,
            room,
            session_id: session_id.to_string(),
            skew_ms: auth::DEFAULT_SKEW_MS,
            nonces: NonceCache::new(),
            notices,
            tools,
            perms: Arc::new(Mutex::new(ToolPerms::new())),
            desk: AskDesk::nobody(
                "nobody is at the window to answer this, so it was refused rather than allowed",
            ),
            admission: Arc::new(Mutex::new(Admission::Manual)),
        };
        if admitted {
            // A machine paired yesterday is paired today: the kernel comes up in the state the room is in.
            server.kernel().set_state(proxtrace_core::session::State::Admitted);
        }
        server
    }

    pub fn host(&self) -> Arc<Mutex<host::Host>> { self.host.clone() }

    pub fn chat(&self) -> Arc<Mutex<chat::Chat>> { self.chat.clone() }

    pub fn room(&self) -> &PairingRoom {
        &self.room
    }

    /// Where asks wait, so the window (or a terminal) can answer them. Cloning it is how the other end of the question
    /// gets hold of it.
    pub fn desk(&self) -> AskDesk {
        self.desk.clone()
    }

    /// Which tools run unasked. The value is shared, not copied: the window keeps the same `Arc`.
    pub fn perms(&self) -> Arc<Mutex<ToolPerms>> {
        self.perms.clone()
    }

    /// Whether a correct code is enough. Shared with the window, which is where a person changes it.
    pub fn admission(&self) -> Arc<Mutex<Admission>> {
        self.admission.clone()
    }

    pub fn admitting(mut self, admission: Arc<Mutex<Admission>>) -> Server {
        self.admission = admission;
        self
    }

    /// Point this server at a desk and a permission list. Both are shared with whoever built them.
    pub fn answering_to(mut self, desk: AskDesk, perms: Arc<Mutex<ToolPerms>>) -> Server {
        self.desk = desk;
        self.perms = perms;
        self
    }

    /// The human's own exit: forget the agent, and drop the kernel back to unpaired.
    pub fn forget_agent(&mut self) {
        self.room.forget();
        self.kernel().set_state(proxtrace_core::session::State::Unpaired);
    }

    /// The kernel, borrowed. A guard rather than a reference, because the same kernel is reachable from the screen
    /// and from the wire, and two borrows of one history is exactly the bug this type exists to prevent.
    pub fn kernel(&self) -> MutexGuard<'_, Kernel> {
        self.kernel.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// One request in, one response out. Pure apart from the kernel call, so every test below can drive it
    /// without a socket.
    ///
    /// This is the whole of it in one call, question included: it parses, authenticates, asks a person if the
    /// permission list says to, and answers. A socket uses the two halves separately — see [`Server::precheck`] and
    /// [`Server::answer`] — so that the waiting can happen without this lock held.
    pub fn handle(&mut self, raw: &[u8], now_ms: u64) -> Response {
        let checked = match self.precheck(raw, now_ms) {
            Ok(checked) => checked,
            Err(refusal) => return refusal,
        };
        if let Some(refusal) = self.gate(&checked, now_ms) {
            return refusal;
        }
        self.answer(checked, now_ms)
    }

    /// The half that decides whether the request is even a request: parse, version, pairing, signature.
    ///
    /// Everything here is cheap and finishes. It returns what the answer needs, so the caller can go away and hold a
    /// question without this server — or its lock — being held too.
    pub fn precheck(&mut self, raw: &[u8], now_ms: u64) -> Result<Prechecked, Response> {
        let parsed = match http1::parse(raw) {
            Ok(p) => p,
            Err(ParseError::Malformed) => return Err(plain(400, "Bad Request", codes::BAD_REQUEST, now_ms)),
            Err(ParseError::TooLarge) => return Err(plain(413, "Payload Too Large", codes::TOO_LARGE, now_ms)),
        };

        // The version first. A client that speaks something else may format everything else in a way the rest
        // of this file would misread, so no other header is trusted until this one is right.
        if parsed.header(PROTO_HEADER) != Some(PROTOCOL) {
            return Err(plain(400, "Bad Request", codes::PROTO_VERSION_UNSUPPORTED, now_ms));
        }

        let id = parsed.header(ID_HEADER).unwrap_or("-").to_string();

        // The door, answered before the gate, because someone has to be able to knock before they can be let in.
        if parsed.target.starts_with("/px1/pair/") {
            return Err(self.pairing_route(&parsed, &id, now_ms));
        }

        if let Err(refusal) = self.authenticate(&parsed, now_ms) {
            return Err(refusal);
        }

        let host_ticket = if parsed.method == "POST" && parsed.target == "/px1/host/exec" {
            // Never hold Host while taking Kernel: activation/execution use Kernel -> Host.
            if self.kernel().state() != proxtrace_core::session::State::Admitted { return Err(plain(403, "Forbidden", codes::POLICY_DENIED, now_ms)); }
            let (generation, automatic) = {
                let authority = self.host.lock().unwrap_or_else(|p| p.into_inner());
                (authority.ticket(), authority.rule() == proxtrace_core::access::Rule::Auto)
            }; // Filesystem canonicalization below must not hold the revoke lock.
            match generation {
                Some(generation) => {
                    let spec = match host::Spec::parse(&parsed.body) {
                        Ok(spec) => spec,
                        Err(_) => return Err(plain(400, "Bad Request", codes::BAD_REQUEST, now_ms)),
                    };
                    Some((generation, spec, automatic))
                }
                _ => return Err(plain(403, "Forbidden", codes::POLICY_DENIED, now_ms)),
            }
        } else { None };
        let desktop_ticket = if parsed.method == "POST" && parsed.target == "/px1/host/desktop" {
            let request = desktop::Request::parse(&parsed.body).map_err(|_| plain(400, "Bad Request", codes::BAD_REQUEST, now_ms))?;
            if self.kernel().state() != proxtrace_core::session::State::Admitted { return Err(plain(403, "Forbidden", codes::POLICY_DENIED, now_ms)); }
            let authority = self.host.lock().unwrap_or_else(|p| p.into_inner());
            let ticket = authority.ticket_for(request.capability).ok_or_else(|| plain(403, "Forbidden", codes::POLICY_DENIED, now_ms))?;
            let automatic = authority.rule_for(request.capability) == proxtrace_core::access::Rule::Auto;
            Some((ticket, request, automatic))
        } else { None };
        let input_ticket = if parsed.method == "POST" && parsed.target == "/px1/host/input" {
            if self.kernel().state() != proxtrace_core::session::State::Admitted { return Err(plain(403, "Forbidden", codes::POLICY_DENIED, now_ms)); }
            let value: Value = serde_json::from_slice(&parsed.body).map_err(|_| plain(400, "Bad Request", codes::BAD_REQUEST, now_ms))?;
            let job = value.get("job").and_then(Value::as_u64).ok_or_else(|| plain(400, "Bad Request", codes::BAD_REQUEST, now_ms))?;
            let text = value.get("text").and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 8192 && !s.contains(['\n', '\r', '\0'])).ok_or_else(|| plain(400, "Bad Request", codes::BAD_REQUEST, now_ms))?;
            let host = self.host.lock().unwrap_or_else(|p| p.into_inner());
            let ticket = host.ticket().ok_or_else(|| plain(403, "Forbidden", codes::POLICY_DENIED, now_ms))?;
            Some((ticket, job, text.to_owned(), host.rule() == proxtrace_core::access::Rule::Auto))
        } else { None };
        Ok(Prechecked { parsed, id, host_ticket, desktop_ticket, input_ticket })
    }

    /// The second half: do the thing. It trusts the request, because it was checked in [`Server::precheck`] and the
    /// gate has already been asked about it.
    pub fn answer(&mut self, checked: Prechecked, now_ms: u64) -> Response {
        if let Some((ticket, job, text, _)) = checked.input_ticket {
            let mut kernel = self.kernel();
            if let Err(error) = kernel.begin_host_execution(now_ms) { return kernel_refusal(error, &checked.id, now_ms); }
            return match self.host.lock().unwrap_or_else(|p| p.into_inner()).send_input(ticket, job, &text) {
                Ok(()) => json_response(202, "Accepted", ok(&checked.id, now_ms, json!({"job":job,"state":"queued","application_effect_verified":false}))),
                Err(reason) => permission_refusal("host.input", &reason, "inspect job id, interactive flag and lease; never blindly retry a state-changing request", now_ms, &checked.id),
            };
        }
        if let Some((ticket, spec, _)) = checked.host_ticket {
            let mut kernel = self.kernel();
            if let Err(error) = kernel.begin_host_execution(now_ms) { return kernel_refusal(error, &checked.id, now_ms); }
            let result = self.host.lock().unwrap_or_else(|p| p.into_inner()).start(ticket, spec, self.kernel.clone());
            return match result {
                Ok(job) => json_response(200, "OK", ok(&checked.id, now_ms, json!({"job":job,"state":"running"}))),
                Err(reason) => permission_refusal("host.exec", &reason, "check /access and the current process privilege", now_ms, &checked.id),
            };
        }
        if let Some((ticket, request, _)) = checked.desktop_ticket {
            let mut kernel = self.kernel();
            if let Err(error) = kernel.begin_host_execution(now_ms) { return kernel_refusal(error, &checked.id, now_ms); }
            let uia = match &request.action {
                proxtrace_platform::desktop::Action::Accessibility(window) => Some((*window, None)),
                proxtrace_platform::desktop::Action::AccessibilityInvoke(window, ids) => Some((*window, Some(ids.as_slice()))),
                _ => None,
            };
            if let Some((window, target)) = uia {
                let spec = match accessibility::specification(window, target) { Ok(spec) => spec, Err(reason) => return json_response(409, "Conflict", err(&checked.id, now_ms, json!({"code":"px1.uia.unavailable","detail":reason}))) };
                if kernel.note(now_ms, "host.uia.intent", "bounded worker; values omitted").is_err() { return plain(503, "Unavailable", codes::POLICY_DENIED, now_ms); }
                return match self.host.lock().unwrap_or_else(|p| p.into_inner()).start_capability(ticket, request.capability, spec, self.kernel.clone()) {
                    Ok(job) => json_response(200, "OK", ok(&checked.id, now_ms, json!({"job":job,"state":"running","kind":if target.is_some() { "uia-invoke" } else { "uia-observation" },"application_effect_verified":false}))),
                    Err(reason) => permission_refusal("host.uia", &reason, "check observation lease, token and current job", now_ms, &checked.id),
                };
            }
            let authority = self.host.lock().unwrap_or_else(|p| p.into_inner());
            if authority.ticket_for(request.capability) != Some(ticket) || proxtrace_platform::controlled::elevated() != Ok(false) {
                return permission_refusal("host.desktop", "revoked, expired or elevated process", "check /access", now_ms, &checked.id);
            }
            if kernel.note(now_ms, "host.desktop.intent", request.summary()).is_err() { return plain(503, "Unavailable", codes::POLICY_DENIED, now_ms); }
            let result = proxtrace_platform::desktop::perform_checked(&request.action, request.expected_window);
            authority.record(request.summary(), if result.is_ok() { "os-completed" } else { "os-failed" }, result.as_ref().is_ok_and(|r| r.verified), None);
            let audit_ok = kernel.note(now_ms, "host.desktop.finished", if result.is_ok() { "OS call completed; application effect unverified" } else { "OS call failed" }).is_ok();
            return match result {
                Ok(report) => {
                    let windows: Vec<_> = report.windows.iter().map(|w| json!({"id":w.id,"title":w.title,"pid":w.pid,"active":w.active,"bounds":w.bounds,"dpi":w.dpi})).collect();
                    let image = report.capture.map(|c| json!({"format":"bmp","base64":proxtrace_core::auth::b64_encode(&c.bmp),"width":c.width,"height":c.height,"left":c.left,"top":c.top,"screen_width":c.screen_width,"screen_height":c.screen_height}));
                    json_response(200, "OK", ok(&checked.id, now_ms, json!({"state":"completed","application_effect_verified":report.verified,"verification":if report.verified { "window-state-readback" } else { "application-effect-unverified" },"window_list_may_be_truncated":windows.len() == 128,"windows":windows,"coordinate_space":"physical-pixels","audit_completion":audit_ok,"capture":image})))
                }
                Err(reason) => json_response(409, "Conflict", err(&checked.id, now_ms, json!({"code":"px1.desktop.unavailable","detail":reason,"audit_completion":audit_ok}))),
            };
        }
        self.route(&checked.parsed, &checked.id, now_ms)
    }

    /// The permission gate, for callers that hold this lock anyway.
    ///
    /// A socket does not use this: it takes the two shared halves with [`Server::ask_desk`] and [`Server::modes`],
    /// lets go of the lock, and calls [`gate`] directly, so a question costs a thread rather than the whole server.
    pub fn gate(&self, checked: &Prechecked, now_ms: u64) -> Option<Response> {
        gate(checked, &self.perms, &self.desk, now_ms)
    }

    /// Where questions wait, and what each tool does unasked. Cloned rather than borrowed, which is the point: the
    /// question outlives the lock.
    pub fn ask_desk(&self) -> AskDesk {
        self.desk.clone()
    }

    pub fn modes(&self) -> Arc<Mutex<ToolPerms>> {
        self.perms.clone()
    }

    /// Every way of being unauthenticated ends in the same response. The reason goes to the caller of this
    /// function, which writes it to the audit log and nowhere else.
    fn authenticate(&mut self, parsed: &Parsed, now_ms: u64) -> Result<(), Response> {
        let refusal = || plain(401, "Unauthorized", codes::AUTH_BAD_SIGNATURE, now_ms);

        let (Some(agent), Some(ts), Some(nonce), Some(sig), Some(session)) = (
            parsed.header(AGENT_HEADER),
            parsed.header(TS_HEADER),
            parsed.header(NONCE_HEADER),
            parsed.header(SIG_HEADER),
            parsed.header(SESSION_HEADER),
        ) else {
            return Err(refusal());
        };

        let expected = match self.room.paired_public() {
            Some(key) => key,
            // Nobody has been admitted, so there is nothing to authenticate against and no reason to say why.
            None => return Err(refusal()),
        };
        let Some(claimed) = auth::b64_decode(agent) else { return Err(refusal()) };
        if claimed.len() != 32 || claimed != expected {
            return Err(refusal());
        }
        let Some(verifying) = ed25519_key::verifying(&expected) else { return Err(refusal()) };
        let Ok(ts_ms) = ts.parse::<u64>() else { return Err(refusal()) };

        let mut request = SignedRequest::new(&parsed.method, &parsed.target, &parsed.body, ts_ms, nonce, session);
        request.sig = sig.to_string();

        match auth::verify(&verifying, &self.session_id, &request, now_ms, self.skew_ms, &mut self.nonces) {
            Ok(()) => Ok(()),
            Err(_) => Err(refusal()),
        }
    }

    /// Everything a stranger may say before they are anyone.
    fn pairing_route(&mut self, parsed: &Parsed, id: &str, now_ms: u64) -> Response {
        let path = parsed.target.split('?').next().unwrap_or("");
        match (parsed.method.as_str(), path) {
            ("POST", "/px1/pair/begin") | ("POST", "/px1/pair/prove") => {}
            (_, "/px1/pair/begin") | (_, "/px1/pair/prove") => {
                return plain(405, "Method Not Allowed", codes::WRONG_METHOD, now_ms)
            }
            _ => return plain(404, "Not Found", codes::NOT_FOUND, now_ms),
        }

        // Both requests are signed by the key they name. A stranger who has not got the private half cannot make
        // the app show a code, and cannot redeem one.
        let Some(public) = self.signed_by_pair_key(parsed, now_ms) else {
            return plain(401, "Unauthorized", codes::AUTH_BAD_SIGNATURE, now_ms);
        };

        if path == "/px1/pair/begin" {
            let body: Value = match serde_json::from_slice(&parsed.body) {
                Ok(v) => v,
                Err(_) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
            };
            let name = string_field(&body, "name").unwrap_or_else(|| "an agent".to_string());
            return match self.room.begin(&name, public) {
                Ok(code) => {
                    // The code goes to the screen and nowhere else. Returning it here would let an agent approve
                    // itself, which would make the human decorative.
                    let _ = self.notices.send(Notice::Asking { name, code });
                    json_response(200, "OK", ok(id, now_ms, json!({ "state": "asking" })))
                }
                Err(error) => pairing_refusal(error, id, now_ms),
            };
        }

        let body: Value = match serde_json::from_slice(&parsed.body) {
            Ok(v) => v,
            Err(_) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
        };
        let Some(code) = string_field(&body, "code") else {
            return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms);
        };
        // The code is only one half. It must be redeemed by the key that asked, because otherwise anyone who
        // learns a code could hand the pairing to somebody else.
        if self.room.candidate_public() != Some(public) {
            return plain(401, "Unauthorized", codes::AUTH_BAD_SIGNATURE, now_ms);
        }
        match self.room.prove(&code) {
            Ok(agent) => {
                // A correct code proves the agent is the one the person was talking to. It does not prove the person
                // wanted it in: that is a second question, and in the default (manual) it is asked here, after the
                // code and before anything is admitted. A no takes the pairing back off again — the code has been
                // spent either way, so the agent has to start from the beginning, which is the honest cost of
                // getting it wrong.
                let manual = {
                    let admission = self.admission.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    *admission == Admission::Manual
                };
                if manual {
                    let asked = format!("let {} in", agent.name);
                    let answer = self.desk.raise("pair", &asked, now_ms);
                    if !answer.is_accept() {
                        self.room.forget();
                        self.kernel().set_state(proxtrace_core::session::State::Unpaired);
                        let _ = self.notices.send(Notice::Refused {
                            name: agent.name.clone(),
                            code: "a person refused the admission",
                        });
                        let detail = answer.detail("pair");
                        let body = json!({
                            "code": codes::POLICY_DENIED,
                            "detail": detail,
                            "hint": "the code was right; a person at the machine said no, and the next attempt starts again",
                        });
                        return json_response(403, "Forbidden", err(id, now_ms, body));
                    }
                }
                self.kernel().set_state(proxtrace_core::session::State::Admitted);
                let _ = self.notices.send(Notice::Paired { name: agent.name.clone(), public: agent.public });
                // The session id goes back with the admission, and this is the only moment it can: every later
                // request has to be signed with it, so a handshake that withholds it leaves the agent holding a key
                // it has no way to use. It is not a secret — §6.5 binds it to the tunnel address as a staleness
                // control, not as a password — and it is only ever answered to the key that asked, because the code
                // is redeemed against `candidate_public`. Spec §5.4 has returned it here since the beginning; the
                // build stopped one field short.
                json_response(
                    200,
                    "OK",
                    ok(
                        id,
                        now_ms,
                        json!({ "state": "admitted", "name": agent.name, "session": self.session_id }),
                    ),
                )
            }
            Err(error) => {
                if let Some(name) = self.room.candidate_name().map(|n| n.to_string()) {
                    let _ = self.notices.send(Notice::Refused { name, code: error.code() });
                }
                pairing_refusal(error, id, now_ms)
            }
        }
    }

    /// The key that signed this request, if the signature holds under the key it names. Used only by pairing,
    /// where there is no admitted key to compare against yet.
    fn signed_by_pair_key(&mut self, parsed: &Parsed, now_ms: u64) -> Option<[u8; 32]> {
        let agent = parsed.header(AGENT_HEADER)?;
        let claimed = auth::b64_decode(agent)?;
        if claimed.len() != 32 {
            return None;
        }
        let mut public = [0u8; 32];
        public.copy_from_slice(&claimed);
        let verifying = ed25519_key::verifying(&public)?;

        let ts_ms = parsed.header(TS_HEADER)?.parse::<u64>().ok()?;
        let mut request = SignedRequest::new(
            &parsed.method,
            &parsed.target,
            &parsed.body,
            ts_ms,
            parsed.header(NONCE_HEADER)?,
            parsed.header(SESSION_HEADER)?,
        );
        request.sig = parsed.header(SIG_HEADER)?.to_string();

        match auth::verify(&verifying, PAIR_SESSION, &request, now_ms, self.skew_ms, &mut self.nonces) {
            Ok(()) => Some(public),
            Err(_) => None,
        }
    }

    fn route(&mut self, parsed: &Parsed, id: &str, now_ms: u64) -> Response {
        // Routing ignores the query. The signature does not: it covers the target exactly as it arrived.
        let path = parsed.target.split('?').next().unwrap_or("");
        let post = parsed.method == "POST";
        let method_only = || plain(405, "Method Not Allowed", codes::WRONG_METHOD, now_ms);


        match path {
            "/px1/host/status" | "/px1/host/cancel" | "/px1/host/mission" => {
                if ((path.ends_with("status") || path.ends_with("mission")) && parsed.method != "GET") || (path.ends_with("cancel") && !post) { return method_only(); }
                if self.kernel().state() != proxtrace_core::session::State::Admitted { return plain(403, "Forbidden", codes::POLICY_DENIED, now_ms); }
                let host = self.host.lock().unwrap_or_else(|p| p.into_inner());
                if path.ends_with("cancel") { host.cancel(); }
                json_response(200, "OK", ok(id, now_ms, if path.ends_with("mission") { host.mission() } else { host.status() }))
            }
            "/px1/chat/poll" | "/px1/chat/send" => {
                if !post { return method_only(); }
                // Authentication alone is not admission to a paused or revoked session.
                if self.kernel().state() != proxtrace_core::session::State::Admitted {
                    return plain(403, "Forbidden", codes::POLICY_DENIED, now_ms);
                }
                let body: Value = match serde_json::from_slice(&parsed.body) {
                    Ok(body) => body,
                    Err(_) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
                };
                let mut chat = self.chat.lock().unwrap_or_else(|p| p.into_inner());
                let result = if path.ends_with("/poll") {
                    match body.get("after").and_then(Value::as_u64) {
                        Some(after) => chat.poll(after).map(|messages| json!({"messages": messages.into_iter().map(|(id, text)| json!({"id": id, "text": text})).collect::<Vec<_>>()})),
                        None => Err("after doit être un entier positif ou nul."),
                    }
                } else {
                    match body.get("text").and_then(Value::as_str) {
                        Some(text) => chat.receive(text.to_string()).map(|_| json!({"received": true})),
                        None => Err("text doit être une chaîne."),
                    }
                };
                match result {
                    Ok(value) => json_response(200, "OK", ok(id, now_ms, value)),
                    Err(_) => plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
                }
            }
            "/px1/hello" => {
                if parsed.method != "GET" {
                    return method_only();
                }
                // Both facts are read under one lock. Two guards in one expression would be a deadlock, which is
                // the one mistake a mutex makes silently.
                let (state, left) = {
                    let kernel = self.kernel();
                    (kernel.state().as_str(), kernel.remaining())
                };
                let result = json!({
                    "v": PROTOCOL,
                    "session": self.session_id,
                    "state": state,
                    "left": left,
                });
                json_response(200, "OK", ok(id, now_ms, result))
            }
            "/px1/fs/read" => {
                if !post {
                    return method_only();
                }
                self.with_path(parsed, now_ms, "read", |kernel, path, now| match kernel.read(now, path) {
                    Ok(bytes) => {
                        let mut result = json!({ "path": path, "size": bytes.len() });
                        match std::str::from_utf8(&bytes) {
                            Ok(text) => result["text"] = json!(text),
                            // Bytes that are not text are handed over exactly, never guessed at.
                            Err(_) => result["base64"] = json!(auth::b64_encode(&bytes)),
                        }
                        Ok(json_response(200, "OK", ok(id, now, result)))
                    }
                    Err(error) => Err(kernel_refusal(error, id, now)),
                })
            }
            "/px1/fs/list" => {
                if !post {
                    return method_only();
                }
                self.with_path(parsed, now_ms, "list", |kernel, path, now| match kernel.list(now, path) {
                    Ok(entries) => Ok(json_response(200, "OK", ok(id, now, json!({ "path": path, "entries": entries })))),
                    Err(error) => Err(kernel_refusal(error, id, now)),
                })
            }
            "/px1/env" => {
                if parsed.method != "GET" {
                    return method_only();
                }
                match self.kernel().env_names(now_ms) {
                    Ok(names) => json_response(200, "OK", ok(id, now_ms, json!({ "names": names }))),
                    Err(error) => kernel_refusal(error, id, now_ms),
                }
            }
            "/px1/env/get" => {
                if !post {
                    return method_only();
                }
                let body: Value = match serde_json::from_slice(&parsed.body) {
                    Ok(v) => v,
                    Err(_) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
                };
                let Some(name) = string_field(&body, "name") else {
                    return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms);
                };
                match self.kernel().env_get(now_ms, &name) {
                    Ok(value) => json_response(200, "OK", ok(id, now_ms, json!({ "name": name, "value": value }))),
                    Err(error) => kernel_refusal(error, id, now_ms),
                }
            }
            "/px1/fs/move" => {
                if !post {
                    return method_only();
                }
                let body: Value = match serde_json::from_slice(&parsed.body) {
                    Ok(v) => v,
                    Err(_) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
                };
                let (Some(from), Some(to)) = (string_field(&body, "from"), string_field(&body, "to")) else {
                    return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms);
                };
                match self.kernel().move_file(now_ms, &from, &to) {
                    Ok(()) => json_response(200, "OK", ok(id, now_ms, json!({ "from": from, "to": to }))),
                    Err(error) => kernel_refusal(error, id, now_ms),
                }
            }
            "/px1/fs/search" => {
                if !post {
                    return method_only();
                }
                let body: Value = match serde_json::from_slice(&parsed.body) {
                    Ok(v) => v,
                    Err(_) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
                };
                let Some(needle) = string_field(&body, "needle") else {
                    return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms);
                };
                // No path means the top of the workspace, which is what an agent searching "the project" means.
                let path = string_field(&body, "path").unwrap_or_default();
                match self.kernel().search(now_ms, &path, &needle) {
                    Ok(found) => json_response(
                        200,
                        "OK",
                        ok(
                            id,
                            now_ms,
                            json!({
                                "hits": found.hits.iter().map(|hit| json!({
                                    "path": hit.path,
                                    "line": hit.line,
                                    "text": hit.text,
                                })).collect::<Vec<_>>(),
                                "files": found.files_looked_at,
                                "stopped_early": found.stopped_early,
                            }),
                        ),
                    ),
                    Err(error) => kernel_refusal(error, id, now_ms),
                }
            }
            "/px1/fs/stat" => {
                if !post {
                    return method_only();
                }
                self.with_path(parsed, now_ms, "stat", |kernel, path, now| match kernel.stat(now, path) {
                    Ok(stat) => Ok(json_response(
                        200,
                        "OK",
                        ok(id, now, json!({ "path": stat.path, "size": stat.size, "dir": stat.is_dir })),
                    )),
                    Err(error) => Err(kernel_refusal(error, id, now)),
                })
            }
            "/px1/fs/mkdir" => {
                if !post {
                    return method_only();
                }
                self.with_path(parsed, now_ms, "mkdir", |kernel, path, now| match kernel.make_dir(now, path) {
                    Ok(()) => Ok(json_response(200, "OK", ok(id, now, json!({ "path": path, "made": true })))),
                    Err(error) => Err(kernel_refusal(error, id, now)),
                })
            }
            // One delete act, since 1.10.0 (O-14). A file needs `path` alone. A folder needs `expect` as well: the
            // number of entries the caller believes are below it, which the walk checks before anything is removed. A
            // folder with no `expect` is a refusal from the kernel that hands back the count, not a 400 — the caller
            // has asked a reasonable question and the answer is a number.
            "/px1/fs/delete" => {
                if !post {
                    return method_only();
                }
                let body: Value = serde_json::from_slice(&parsed.body).unwrap_or(Value::Null);
                let Some(path) = string_field(&body, "path") else {
                    return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms);
                };
                let expect = body.get("expect").and_then(|v| v.as_u64());
                let outcome = self.kernel().delete(now_ms, &path, expect);
                let answer = match outcome {
                    Ok(gone) if gone.folders > 0 || gone.files != 1 => json_response(
                        200,
                        "OK",
                        ok(
                            id,
                            now_ms,
                            json!({
                                "path": path,
                                "deleted": true,
                                "files": gone.files,
                                "folders": gone.folders,
                                "bytes": gone.bytes,
                            }),
                        ),
                    ),
                    Ok(gone) => json_response(
                        200,
                        "OK",
                        ok(id, now_ms, json!({ "path": path, "deleted": true, "bytes": gone.bytes })),
                    ),
                    Err(error) => kernel_refusal(error, id, now_ms),
                };
                // The window is told what the act was, after it and before the answer: the same promise every other
                // act keeps. This arm does not go through `with_path` because it reads the body twice.
                if answer.status == 200 {
                    let facts = path_facts(&path, &answer.body);
                    self.told("delete.done".to_string(), facts);
                }
                answer
            }
            // The surgical edit. Two strings and, optionally, how many times the first one is expected to appear: an
            // edit that lands in four places when the agent meant one is the failure this endpoint exists to refuse.
            "/px1/fs/edit" => {
                if !post {
                    return method_only();
                }
                let body: Value = match serde_json::from_slice(&parsed.body) {
                    Ok(v) => v,
                    Err(_) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
                };
                let Some(path) = string_field(&body, "path") else {
                    return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms);
                };
                let Some(find) = string_field(&body, "find") else {
                    return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms);
                };
                let replace = string_field(&body, "replace").unwrap_or_default();
                let expected = body.get("count").and_then(|v| v.as_u64()).map(|v| v.min(u32::MAX as u64) as u32);
                let outcome = self.kernel().edit(now_ms, &path, &find, &replace, expected);
                match outcome {
                    Ok(edit) => {
                        self.told(
                            "edit.done".to_string(),
                            vec![
                                ("Path".to_string(), edit.path.clone()),
                                ("Places".to_string(), edit.places.to_string()),
                                ("Found".to_string(), format!("{} characters, not kept here", find.chars().count())),
                                ("Put there".to_string(), format!("{} characters, not kept here", replace.chars().count())),
                                ("Bytes now".to_string(), format!("{}", edit.bytes)),
                                ("Changed by".to_string(), format!("{} bytes", edit.delta)),
                            ],
                        );
                        json_response(
                            200,
                            "OK",
                            ok(
                                id,
                                now_ms,
                                json!({ "path": edit.path, "places": edit.places, "bytes": edit.bytes, "delta": edit.delta }),
                            ),
                        )
                    }
                    Err(error) => kernel_refusal(error, id, now_ms),
                }
            }
            // What this session is: the version, the state, what is left of the budget, the tools an agent can call and
            // the capabilities the policy allows. The spec calls this tool.self, and it is the answer to "what can I do
            // here" that an agent asks before guessing.
            "/px1/self" => {
                if parsed.method != "GET" {
                    return method_only();
                }
                let kernel = self.kernel();
                let state = kernel.state().as_str();
                let left = kernel.remaining();
                let caps = proxtrace_core::caps::all()
                    .into_iter()
                    .map(|cap| (cap.as_str().to_string(), Value::String(policy_says(kernel.policy().decide(cap)).to_string())))
                    .collect::<serde_json::Map<String, Value>>();
                let tools = self.tool_list();
                let builtin = proxtrace_core::caps::builtin_tools();
                // There is no `lent` list after 1.9.0, and no key with an empty one either: an agent that read that
                // field would be reading a promise the jail no longer keeps.
                drop(kernel);
                json_response(
                    200,
                    "OK",
                    ok(
                        id,
                        now_ms,
                        json!({
                            "version": env!("CARGO_PKG_VERSION"),
                            "protocol": PROTOCOL,
                            "extensions": ["chat-v1", "host-exec-v1", "host-desktop-v1"],
                            "session": self.session_id,
                            "state": state,
                            "left": left,
                            "caps": caps,
                            "builtin": builtin,
                            "tools": tools,
                        }),
                    ),
                )
            }
            "/px1/sys/info" => {
                if parsed.method != "GET" {
                    return method_only();
                }
                // No secrets and nothing about the person: the operating system, the architecture, how many cores,
                // and the machine's own name, which is in the tunnel address an admitted agent has already read.
                //
                // The account name used to be here. It was the one field that named a human rather than a computer,
                // the catalogue called this tool "nothing about you" while sending it, and `env.get USERNAME` was
                // refused under the `env` capability — a refusal that the same session could walk around by asking
                // this endpoint instead. Removed rather than declared: a field an answer does not need is not a
                // field an answer should offer.
                json_response(
                    200,
                    "OK",
                    ok(
                        id,
                        now_ms,
                        json!({
                            "os": std::env::consts::OS,
                            "arch": std::env::consts::ARCH,
                            "cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
                            "host": std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_default(),
                        }),
                    ),
                )
            }
            "/px1/tools" => {
                if parsed.method != "GET" {
                    return method_only();
                }
                json_response(200, "OK", ok(id, now_ms, json!({ "tools": self.tool_list() })))
            }
            "/px1/tools/call" => {
                if !post {
                    return method_only();
                }
                self.tool_call(parsed, id, now_ms)
            }
            "/px1/fs/write" => {
                if !post {
                    return method_only();
                }
                let body: Value = match serde_json::from_slice(&parsed.body) {
                    Ok(v) => v,
                    Err(_) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
                };
                let Some(path) = string_field(&body, "path") else {
                    return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms);
                };
                let text = string_field(&body, "text").unwrap_or_default();
                match self.kernel().write(now_ms, &path, text.as_bytes()) {
                    Ok(()) => {
                        self.told(
                            "write.done".to_string(),
                            vec![
                                ("Path".to_string(), path.clone()),
                                ("Size".to_string(), format!("{} bytes", text.len())),
                                ("Text".to_string(), format!("{} characters, not kept here", text.chars().count())),
                            ],
                        );
                        json_response(200, "OK", ok(id, now_ms, json!({ "path": path, "bytes": text.len() })))
                    }
                    Err(error) => kernel_refusal(error, id, now_ms),
                }
            }
            // Answered only after the gate, so a scanner without a key learns nothing about what exists here.
            _ => plain(404, "Not Found", codes::NOT_FOUND, now_ms),
        }
    }

    fn tool_list(&self) -> Vec<Value> {
        self.tools
            .list()
            .into_iter()
            .map(|manifest| serde_json::to_value(&manifest).unwrap_or(Value::Null))
            .collect()
    }

    /// The order here is the point of the whole module. Nothing reaches the tool until the session, the policy, the
    /// arguments and every path argument have been decided.
    fn tool_call(&mut self, parsed: &Parsed, id: &str, now_ms: u64) -> Response {
        let body: Value = match serde_json::from_slice(&parsed.body) {
            Ok(v) => v,
            Err(_) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
        };
        let (Some(tool), Some(command)) = (string_field(&body, "tool"), string_field(&body, "command")) else {
            return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms);
        };
        let args: Map<String, Value> = match body.get("args") {
            Some(Value::Object(map)) => map.clone(),
            None | Some(Value::Null) => Map::new(),
            Some(_) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
        };

        let Some(manifest) = self.tools.list().into_iter().find(|m| m.name == tool) else {
            return tool_refusal(&tool, codes::UNKNOWN_TOOL, &format!("there is no tool called '{}'", tool), now_ms, id);
        };
        let Some(entry) = manifest.command(&command) else {
            let names: Vec<&str> = manifest.commands.iter().map(|c| c.name.as_str()).collect();
            return tool_refusal(
                &tool,
                codes::UNKNOWN_COMMAND,
                &format!("{} has no command called '{}', it has {}", tool, command, names.join(", ")),
                now_ms,
                id,
            );
        };

        // Arguments first, because this costs nothing and a badly formed call should not spend a policy decision.
        if let Err(error) = manifest.check_args(entry, &args) {
            return tool_error_response(error, now_ms, id);
        }

        // Every path the tool is about to be given goes through the folder line now, so a tool never has to be
        // trusted to check its own paths.
        for (name, path) in manifest.path_args(entry, &args) {
            if let Err(error) = self.kernel().admit_path(path) {
                let mut refusal = ToolError::new(error.code(), format!("{}: {}: {}", tool, name, path));
                if let Some(hint) = refusal_hint(&error) {
                    refusal = refusal.hint(hint);
                }
                return tool_error_response(refusal, now_ms, id);
            }
        }

        if let Err(error) = self.kernel().begin_tool_call(now_ms, &tool, &command, capability(manifest.access)) {
            return kernel_refusal(error, id, now_ms);
        }

        // The parameters, for the pane. A tool call is the act people most want to open, because it is the one where
        // the arguments are the whole question: whether that command was the one they meant.
        let arguments = serde_json::to_string(&Value::Object(args.clone())).unwrap_or_default();
        let facts = vec![
            ("Tool".to_string(), tool.clone()),
            ("Command".to_string(), command.clone()),
            ("Arguments".to_string(), arguments),
            ("May use".to_string(), access_word(manifest.access).to_string()),
            ("Version".to_string(), manifest.version.clone()),
        ];
        match self.tools.call(&tool, &command, &args) {
            Ok(result) => {
                self.kernel().end_tool_call(now_ms, &tool, "done");
                let mut said = facts.clone();
                said.push(("Outcome".to_string(), "done".to_string()));
                self.told("tool.done".to_string(), said);
                json_response(200, "OK", ok(id, now_ms, result))
            }
            Err(error) => {
                self.kernel().end_tool_call(now_ms, &tool, "failed");
                let mut said = facts;
                said.push(("Outcome".to_string(), "failed".to_string()));
                said.push(("Reason".to_string(), error.message.clone()));
                self.told("tool.failed".to_string(), said);
                tool_error_response(error, now_ms, id)
            }
        }
    }

    /// Pull a path out of the body, then hand it to the kernel. The path is never inspected here: whether it is
    /// acceptable is the folder line's decision, and asking twice would mean two answers to one question.
    fn with_path<F>(&mut self, parsed: &Parsed, now_ms: u64, op: &'static str, act: F) -> Response
    where
        F: FnOnce(&mut Kernel, &str, u64) -> Result<Response, Response>,
    {
        let body: Value = match serde_json::from_slice(&parsed.body) {
            Ok(v) => v,
            Err(_) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
        };
        let Some(path) = string_field(&body, "path") else {
            return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms);
        };
        let outcome = act(&mut self.kernel(), &path, now_ms);
        if let Ok(response) = &outcome {
            // Said after the act and before the answer goes back, so the window has the facts by the time anybody can
            // press a key on the line they belong to.
            let facts = path_facts(&path, &response.body);
            self.told(format!("{}.done", op), facts);
        }
        match outcome {
            Ok(response) => response,
            Err(response) => response,
        }
    }

    /// Tell the window what the act was, in label and value pairs.
    ///
    /// The record keeps a summary, and a summary is not the parameters. This is the parameters, held only in the
    /// window's memory, which is why the pane that draws them says it is not the record.
    fn told(&self, kind: String, facts: Vec<(String, String)>) {
        let _ = self.notices.send(Notice::Act { kind, facts });
    }
}

/// What a response says about the act that produced it, as pairs a pane can draw.
///
/// Read out of the answer the agent was given rather than rebuilt from the request: one description of an act, in one
/// place, so the window cannot come to disagree with the wire. File text is counted and never kept — the record does
/// not hold it, and a pane that quietly became a copy of the folder would undo the reason the record is a summary.
fn access_word(access: Access) -> &'static str {
    match access {
        Access::Read => "read only",
        Access::Write => "read and write",
    }
}

fn path_facts(path: &str, body: &[u8]) -> Vec<(String, String)> {
    let mut facts = vec![("Path".to_string(), path.to_string())];
    let Ok(value) = serde_json::from_slice::<Value>(body) else { return facts };
    let Some(result) = value.get("result") else { return facts };
    if let Some(bytes) = result.get("bytes").or_else(|| result.get("size")).and_then(Value::as_u64) {
        facts.push(("Size".to_string(), format!("{} bytes", bytes)));
    }
    if let Some(removed) = result.get("deleted").and_then(Value::as_bool) {
        facts.push(("Removed".to_string(), if removed { "yes".to_string() } else { "no".to_string() }));
    }
    if let Some(made) = result.get("made").and_then(Value::as_bool) {
        facts.push(("Made".to_string(), if made { "yes".to_string() } else { "no".to_string() }));
    }
    if let Some(dir) = result.get("dir").and_then(Value::as_bool) {
        facts.push(("Kind".to_string(), if dir { "a folder".to_string() } else { "a file".to_string() }));
    }
    if let Some(entries) = result.get("entries").and_then(Value::as_array) {
        facts.push(("Entries".to_string(), entries.len().to_string()));
        let names: Vec<String> = entries.iter().take(8).filter_map(|e| e.as_str().map(str::to_string)).collect();
        if !names.is_empty() {
            let more = if entries.len() > names.len() { format!(" and {} more", entries.len() - names.len()) } else { String::new() };
            facts.push(("Names".to_string(), format!("{}{}", names.join(", "), more)));
        }
    }
    if let Some(text) = result.get("text").and_then(Value::as_str) {
        facts.push(("Text".to_string(), format!("{} characters, not kept here", text.chars().count())));
    }
    facts
}

/// How a decision reads to somebody who is not this program.
fn policy_says(decision: proxtrace_core::policy::Decision) -> &'static str {
    match decision {
        proxtrace_core::policy::Decision::Allow => "allow",
        proxtrace_core::policy::Decision::Deny(_) => "deny",
        proxtrace_core::policy::Decision::Ask(_) => "ask",
    }
}

fn pairing_refusal(error: proxtrace_core::pairing::PairError, id: &str, now_ms: u64) -> Response {
    // A wrong code is the only refusal that deliberately looks like a bad signature, so a guesser learns nothing
    // from the shape of the answer.
    let status = match &error {
        proxtrace_core::pairing::PairError::Cooldown(_) => 429,
        proxtrace_core::pairing::PairError::BadName(_) => 400,
        proxtrace_core::pairing::PairError::CodeMismatch => 401,
        _ => 403,
    };
    let reason = match status {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        _ => "Too Many Requests",
    };
    let mut body = json!({ "code": error.code() });
    if let proxtrace_core::pairing::PairError::Cooldown(ms) = &error {
        body["retry_after_ms"] = json!(ms);
    }
    json_response(status, reason, err(id, now_ms, body))
}

fn string_field(body: &Value, name: &str) -> Option<String> {
    body.get(name).and_then(|v| v.as_str()).map(|s| s.to_string())
}

/// A kernel refusal translated into a status code and the protocol's own error shape. The status code is for
/// intermediaries and logs. The code inside the body is what the agent acts on.
fn kernel_refusal(error: KernelError, id: &str, now_ms: u64) -> Response {
    let status = match &error {
        KernelError::NotAdmitted | KernelError::Paused => 403,
        KernelError::Jail(_) | KernelError::OutsideRoot => 403,
        KernelError::Denied(_) | KernelError::NeedsApproval(_) => 403,
        KernelError::BudgetExhausted => 429,
        KernelError::Audit(_) => 503,
        // The request was well formed and describes something that is not there, or is there four times. That is a
        // conflict the agent can fix by itself, which is why it is not a 500.
        KernelError::Ambiguous(_) | KernelError::WouldOverwrite => 409,
        // A name that is not on the list, or says it is a secret, or is not set: the request was understood and the
        // answer is no, and all three are the agent's to deal with.
        KernelError::Env(_) => 403,
        // The request was well formed and asked for nothing. That is the agent's to fix.
        KernelError::EmptyNeedle => 400,
        KernelError::Platform(_) => 500,
        KernelError::Missing => 404,
        // The folder deletes: well formed, understood, and true about a folder that is not what the request believed.
        // A conflict the agent can fix by itself, which is why none of these is a 500.
        KernelError::Refused { .. } => 409,
        // A link is refused for the reason a path that climbs out is refused, and gets the same shape of no.
        KernelError::LinkRefused(_) => 403,
    };
    let reason = match status {
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    };
    let detail = match &error {
        KernelError::Platform(text) | KernelError::Audit(text) => Some(text.clone()),
        KernelError::Denied(cap) | KernelError::NeedsApproval(cap) => Some(cap.to_string()),
        KernelError::Ambiguous(text) => Some(text.clone()),
        KernelError::Refused { detail, .. } => Some(detail.clone()),
        KernelError::LinkRefused(text) => Some(text.clone()),
        _ => None,
    };
    let mut body = json!({ "code": error.code() });
    if let Some(detail) = detail {
        body["detail"] = json!(detail);
    }
    json_response(status, reason, err(id, now_ms, body))
}

fn refusal_hint(error: &KernelError) -> Option<&'static str> {
    match error {
        KernelError::Jail(_) | KernelError::OutsideRoot => Some("paths are relative to the folder you were given"),
        _ => None,
    }
}

fn tool_refusal(tool: &str, code: &str, message: &str, now_ms: u64, id: &str) -> Response {
    let known = match code {
        c if c == codes::UNKNOWN_TOOL => codes::UNKNOWN_TOOL,
        c if c == codes::UNKNOWN_COMMAND => codes::UNKNOWN_COMMAND,
        _ => codes::BAD_REQUEST,
    };
    let error = ToolError::new(known, format!("{}: {}", tool, message));
    tool_error_response(error, now_ms, id)
}

/// The permission gate: what a call would do, and what a person said if they were asked.
///
/// Free rather than a method, and taking the two shared things by reference, because the whole point is that it can be
/// called with no lock held: a question takes as long as a person takes, and everything else in the program has to
/// keep working while it is up.
///
/// `None` means the request may go ahead. `Some` is the refusal that goes back to the agent, in the shape every other
/// refusal has.
pub fn gate(
    checked: &Prechecked,
    perms: &Arc<Mutex<ToolPerms>>,
    desk: &AskDesk,
    now_ms: u64,
) -> Option<Response> {
    let path = checked.parsed.target.split('?').next().unwrap_or("");
    if checked.parsed.method != "POST" {
        return None;
    }
    if path == "/px1/host/input" {
        let Some((_, _, _, automatic)) = checked.input_ticket.as_ref() else { return Some(plain(403, "Forbidden", codes::POLICY_DENIED, now_ms)); };
        if *automatic { return None; }
        let answer = desk.raise_with("host.input", "Envoyer une ligne privée au processus interactif ; effet non vérifié", None, now_ms);
        return if answer.is_accept() { None } else { Some(permission_refusal("host.input", "interactive input denied", "check exec rule", now_ms, &checked.id)) };
    }
    if path == "/px1/host/desktop" {
        let Some((_, request, automatic)) = checked.desktop_ticket.as_ref() else { return Some(plain(403, "Forbidden", codes::POLICY_DENIED, now_ms)); };
        if *automatic { return None; }
        let answer = desk.raise_with("host.desktop", request.summary(), None, now_ms);
        return if answer.is_accept() { None } else { Some(permission_refusal("host.desktop", "desktop action denied", "check the selected profile", now_ms, &checked.id)) };
    }
    if path == "/px1/host/exec" {
        let Some((_, spec, automatic)) = checked.host_ticket.as_ref() else { return Some(plain(403, "Forbidden", codes::POLICY_DENIED, now_ms)); };
        if *automatic { return None; }
        let answer = desk.raise_with("host.exec", &spec.summary(), Some(&spec.explain), now_ms);
        return if answer.is_accept() { None } else {
            Some(permission_refusal("host.exec", &answer.detail("host.exec"), "explicit human approval is required for every command", now_ms, &checked.id))
        };
    }
    let tool = tool_for(path)?;
    // A tool call is judged by the name of the tool, not by the route it arrived on. Until 2.1.0 every program shared
    // the `tools.call` row, which meant a person could not let `find` run unasked while `pwsh` still asked — and the
    // seven tools that shipped in 2.1.0 appeared nowhere on the Policy tab because nothing ever looked them up.
    let judged = if tool == proxtrace_core::perm::CATCH_ALL {
        let body: Value = serde_json::from_slice(&checked.parsed.body).unwrap_or(Value::Null);
        body.get("tool").and_then(|v| v.as_str()).map(|v| v.to_string())
    } else {
        None
    };
    let mode = {
        let perms = perms.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match &judged {
            Some(name) => perms.mode(name),
            None => perms.mode(tool),
        }
    };
    // O-14's rule, and the one thing that did not merge: a request that carries `expect` is a request to take a folder
    // and everything in it. It asks, whatever the row says. "with my consent" and "while I am out" are different
    // promises, and the row can say the first and cannot say the second.
    let folder_request = tool == "fs.delete"
        && serde_json::from_slice::<Value>(&checked.parsed.body)
            .ok()
            .and_then(|body| body.get("expect").cloned())
            .is_some();
    let mode = if folder_request { Mode::Ask } else { mode };
    match mode {
        Mode::Auto => None,
        Mode::Deny => Some(permission_refusal(
            // Named as the tool the agent called, not as the route it arrived on: "tools.call is set to deny" tells a
            // person nothing about which row to change.
            judged.as_deref().unwrap_or(tool),
            &format!("{} is set to deny, so this did not run", judged.as_deref().unwrap_or(tool)),
            "the person at the window can change this on the Policy tab",
            now_ms,
            &checked.id,
        )),
        Mode::Ask => {
            let body: Value = serde_json::from_slice(&checked.parsed.body).unwrap_or(Value::Null);
            // A shell is the one tool where a person saying yes is not being told what they are agreeing to unless the
            // agent says it in words of its own. So an unexplained `pwsh` call is refused before anybody is asked:
            // putting "run pwsh: Get-ChildItem ..\.." in front of somebody and letting them work out the consequences
            // is how an ask teaches a person to press yes without reading. The tool refuses the same thing with the
            // same code when it is called by hand; this is the copy that keeps the question from being asked at all.
            if judged.as_deref() == Some("pwsh") && explanation(&body).is_none() {
                return Some(tool_error_response(
                    proxtrace_core::errors::ToolError::new(
                        "px1.pwsh.no_explanation",
                        "pwsh: this call did not say what the command does, so nobody was asked to approve it".to_string(),
                    )
                    .hint(
                        "add \"explain\": one sentence in your own words about what the command does and why; \
                         the person reads it before saying yes",
                    ),
                    now_ms,
                    &checked.id,
                ));
            }
            let summary = what_it_wants(tool, &checked.parsed);
            let said = explanation(&body);
            let answer = match &said {
                Some(said) => desk.raise_with(tool, &summary, Some(said), now_ms),
                None => desk.raise(tool, &summary, now_ms),
            };
            if answer.is_accept() {
                return None;
            }
            let hint = match &answer {
                Answer::DenyNote(_) => "the person said why; that sentence is the whole answer",
                _ => "waiting for a person is the default for a tool that changes something",
            };
            Some(permission_refusal(tool, &answer.detail(tool), hint, now_ms, &checked.id))
        }
    }
}

/// Which tool a path belongs to, or none when the request is not a tool at all.
///
/// Pairing and `hello` are not tools: they are how an agent becomes somebody the tools can be asked about, so putting
/// them behind a permission would mean the person answering questions about an agent that has not said who it is.
fn tool_for(path: &str) -> Option<&'static str> {
    Some(match path {
        "/px1/fs/read" => "fs.read",
        "/px1/fs/list" => "fs.list",
        "/px1/fs/stat" => "fs.stat",
        "/px1/fs/search" => "fs.search",
        "/px1/fs/write" => "fs.write",
        "/px1/fs/edit" => "fs.edit",
        "/px1/fs/mkdir" => "fs.mkdir",
        "/px1/fs/move" => "fs.move",
        "/px1/fs/delete" => "fs.delete",
        "/px1/tools/call" => "tools.call",
        _ => return None,
    })
}

/// What the question says, in the agent's terms: a path where there is one, because "wants to write" tells a person
/// less than "wants to write docs/readme.md".
fn what_it_wants(tool: &str, parsed: &Parsed) -> String {
    let body: Value = serde_json::from_slice(&parsed.body).unwrap_or(Value::Null);
    let path = string_field(&body, "path");
    let command = string_field(&body, "command");
    let name = string_field(&body, "tool");
    match (tool, path, command) {
        ("tools.call", _, Some(command)) => {
            // The argument that decides what the call means, when there is one. "run pwsh run" asks a person nothing;
            // "run pwsh run: Remove-Item -Recurse ." is a question somebody can answer. `notable` picks the one field
            // worth showing and shortens it, because a question that fills the window is a question read carelessly.
            let detail = notable(&body);
            // "wants to run pwsh run: …" says run twice, and the second one is the tool's own word for a command.
            // When the subcommand is the verb, the verb wins and the subcommand is dropped.
            let echo = command == "run";
            match (name, detail) {
                (Some(name), Some(detail)) if echo => format!("run {}: {}", name, detail),
                (Some(name), Some(detail)) => format!("run {} {}: {}", name, command, detail),
                (Some(name), None) => format!("run {} {}", name, command),
                (None, Some(detail)) => format!("run {}: {}", command, detail),
                (None, None) => format!("run {}", command),
            }
        }
        (_, Some(path), _) => format!("{} {}", verb(tool), path),
        _ => verb(tool).to_string(),
    }
}

/// What the agent says the command does, when it says anything.
///
/// Only `pwsh` requires this, and only `pwsh` has it in the manifest. Read here as well so the question can show it
/// beside the command rather than making a person go and look for it.
fn explanation(body: &Value) -> Option<String> {
    let said = body.get("args")?.get("explain")?.as_str()?;
    let trimmed = said.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(shorten_with(trimmed, 220))
}

/// The one argument worth putting in the question, and not more than fits.
///
/// A tool call carries whatever the tool asked for, and most of it is noise to a person deciding whether to say yes.
/// These are the fields that change what the call is: a shell command, a path, the text being written, the content
/// being pushed. Anything else (a limit, a flag, a timeout) does not decide whether somebody wants it to happen.
fn notable(body: &Value) -> Option<String> {
    let args = body.get("args")?;
    for key in ["command", "path", "from", "text", "content"] {
        if let Some(value) = args.get(key).and_then(|v| v.as_str()) {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                continue;
            }
            // A shell command gets more room than a path: "Remove-Item -Recurse .\build -Force -ErrorAction Stop" is
            // already past the old limit, and a command cut in the middle is a command a person cannot judge.
            let budget = if key == "command" { 160 } else { 72 };
            return Some(shorten_with(trimmed, budget));
        }
    }
    None
}

/// Enough of a value to recognise it, and an ellipsis rather than a promise that it is all of it. The budget is the
/// caller's: a path and a shell command do not need the same amount of room to be recognised.
fn shorten_with(text: &str, most: usize) -> String {
    let one_line: String = text
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .collect();
    let squeezed = one_line.split_whitespace().collect::<Vec<_>>().join(" ");
    if squeezed.chars().count() <= most {
        squeezed
    } else {
        format!("{}…", squeezed.chars().take(most).collect::<String>())
    }
}

/// The verb for a tool, so the question reads as a sentence rather than as a route.
fn verb(tool: &str) -> &'static str {
    match tool {
        "fs.read" => "read",
        "fs.list" => "list",
        "fs.stat" => "measure",
        "fs.search" => "search",
        "fs.write" => "write",
        "fs.edit" => "change",
        "fs.mkdir" => "make a folder at",
        "fs.move" => "move",
        "fs.delete" => "delete",
        _ => "use",
    }
}

/// A tool refusal keeps the shape every other refusal has: a code the agent can act on, a sentence, and a hint when
/// there is something useful to say.
/// A refusal decided by the permission list rather than by the folder. The code is the policy code, because to an
/// agent "the folder's rules say no" and "the person says no" are the same kind of no; the sentence says which.
fn permission_refusal(tool: &str, detail: &str, hint: &str, now_ms: u64, id: &str) -> Response {
    // The same shape a folder refusal has — code, detail, hint — plus the tool, so an agent that logs one line per
    // refusal has the name of the thing it was not allowed to do without parsing the sentence.
    let body = json!({
        "code": codes::POLICY_DENIED,
        "detail": detail,
        "hint": hint,
        "tool": tool,
    });
    json_response(403, "Forbidden", err(id, now_ms, body))
}

fn tool_error_response(error: ToolError, now_ms: u64, id: &str) -> Response {
    let status = match error.code {
        codes::UNKNOWN_TOOL | codes::UNKNOWN_COMMAND => 403,
        "px1.tool.stuck" => 503,
        _ if error.code.starts_with("px1.jail.") => 403,
        _ => 400,
    };
    let reason = match status {
        403 => "Forbidden",
        503 => "Service Unavailable",
        _ => "Bad Request",
    };
    json_response(status, reason, err(id, now_ms, error.to_json()))
}

fn plain(status: u16, reason: &'static str, code: &str, now_ms: u64) -> Response {
    json_response(status, reason, err("-", now_ms, json!({ "code": code })))
}

fn json_response(status: u16, reason: &'static str, value: Value) -> Response {
    Response::json(status, reason, serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec()))
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Read one request from one connection. Bounded in both directions: it stops as soon as the declared body is
/// complete, and it gives up the moment either limit is crossed.
pub fn read_request(stream: &mut impl Read) -> Result<Vec<u8>, ParseError> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8 * 1024];
    loop {
        if buffer.len() > http1::MAX_HEAD + http1::MAX_BODY {
            return Err(ParseError::TooLarge);
        }
        let read = stream.read(&mut chunk).map_err(|_| ParseError::Malformed)?;
        if read == 0 {
            if buffer.is_empty() {
                return Err(ParseError::Malformed);
            }
            return Ok(buffer);
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some((head, body)) = http1::split_head(&buffer) {
            let declared = http1::content_length(head)?;
            if body.len() >= declared {
                return Ok(buffer);
            }
        }
        if buffer.len() > http1::MAX_HEAD && http1::split_head(&buffer).is_none() {
            return Err(ParseError::TooLarge);
        }
    }
}

/// The same loop, for an app that keeps its own handle on the server.
///
/// **One connection is one thread.** That is not for speed: it is because a request whose permission is `ask` waits
/// for a person, and a person takes as long as a person takes. On a single accept loop that wait stops every other
/// request behind it, and a tunnel in front of it starts answering 502 for an app that is working perfectly well.
pub fn serve_shared(listener: TcpListener, server: Arc<Mutex<Server>>) -> std::io::Result<()> {
    for accepted in listener.incoming() {
        let mut stream = match accepted {
            Ok(s) => s,
            Err(_) => continue,
        };
        let at = now_ms();
        let raw = match read_request(&mut stream) {
            Ok(raw) => raw,
            Err(ParseError::Malformed) => {
                let _ = stream.write_all(&plain(400, "Bad Request", codes::BAD_REQUEST, at).encode());
                continue;
            }
            Err(ParseError::TooLarge) => {
                let _ = stream.write_all(&plain(413, "Payload Too Large", codes::TOO_LARGE, at).encode());
                continue;
            }
        };
        let holder = server.clone();
        std::thread::spawn(move || {
            let response = one_request(&holder, &raw, at);
            let _ = stream.write_all(&response.encode());
            let _ = stream.flush();
        });
    }
    Ok(())
}

/// One request in three steps, and the lock is held in the first and the last of them only.
///
/// 1. Check it: parse, version, signature. Cheap, and it finishes.
/// 2. Ask, when the permission list says to. **No lock is held here**, which is the whole point: the question can take
///    two minutes, and the rest of the program carries on being a program while it is up.
/// 3. Do it.
fn one_request(server: &Arc<Mutex<Server>>, raw: &[u8], at: u64) -> Response {
    fn lock(server: &Arc<Mutex<Server>>) -> MutexGuard<'_, Server> {
        server.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    let (checked, desk, modes) = {
        let mut guard = lock(server);
        match guard.precheck(raw, at) {
            Ok(checked) => (checked, guard.ask_desk(), guard.modes()),
            Err(refusal) => return refusal,
        }
    };
    if let Some(refusal) = gate(&checked, &modes, &desk, at) {
        return refusal;
    }
    lock(server).answer(checked, at)
}

/// Accept until the listener closes. One request per connection, one response, then close.
pub fn serve(listener: TcpListener, mut server: Server) -> std::io::Result<()> {
    for accepted in listener.incoming() {
        let mut stream = match accepted {
            Ok(s) => s,
            Err(_) => continue,
        };
        let at = now_ms();
        let response = match read_request(&mut stream) {
            Ok(raw) => server.handle(&raw, at),
            Err(ParseError::Malformed) => plain(400, "Bad Request", codes::BAD_REQUEST, at),
            Err(ParseError::TooLarge) => plain(413, "Payload Too Large", codes::TOO_LARGE, at),
        };
        let _ = stream.write_all(&response.encode());
        let _ = stream.flush();
    }
    Ok(())
}
