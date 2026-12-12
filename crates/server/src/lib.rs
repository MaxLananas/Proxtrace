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

pub mod http1;
pub mod pairing;
pub mod tools;

use http1::{ParseError, Parsed, Response};
use proxtrace_core::auth::{self, NonceCache, SignedRequest};
use proxtrace_core::kernel::{Kernel, KernelError};
use pairing::{Notice, PairingRoom};
use tools::{capability, ToolHost};
use proxtrace_core::errors::ToolError;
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

pub struct Server {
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
            kernel,
            room,
            session_id: session_id.to_string(),
            skew_ms: auth::DEFAULT_SKEW_MS,
            nonces: NonceCache::new(),
            notices,
            tools,
        };
        if admitted {
            // A machine paired yesterday is paired today: the kernel comes up in the state the room is in.
            server.kernel().set_state(proxtrace_core::session::State::Admitted);
        }
        server
    }

    pub fn room(&self) -> &PairingRoom {
        &self.room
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
    pub fn handle(&mut self, raw: &[u8], now_ms: u64) -> Response {
        let parsed = match http1::parse(raw) {
            Ok(p) => p,
            Err(ParseError::Malformed) => return plain(400, "Bad Request", codes::BAD_REQUEST, now_ms),
            Err(ParseError::TooLarge) => return plain(413, "Payload Too Large", codes::TOO_LARGE, now_ms),
        };

        // The version first. A client that speaks something else may format everything else in a way the rest
        // of this file would misread, so no other header is trusted until this one is right.
        if parsed.header(PROTO_HEADER) != Some(PROTOCOL) {
            return plain(400, "Bad Request", codes::PROTO_VERSION_UNSUPPORTED, now_ms);
        }

        let id = parsed.header(ID_HEADER).unwrap_or("-").to_string();

        // The door, answered before the gate, because someone has to be able to knock before they can be let in.
        if parsed.target.starts_with("/px1/pair/") {
            return self.pairing_route(&parsed, &id, now_ms);
        }

        if let Err(refusal) = self.authenticate(&parsed, now_ms) {
            return refusal;
        }

        self.route(&parsed, &id, now_ms)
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
                self.with_path(parsed, now_ms, |kernel, path, now| match kernel.read(now, path) {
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
                self.with_path(parsed, now_ms, |kernel, path, now| match kernel.list(now, path) {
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
                self.with_path(parsed, now_ms, |kernel, path, now| match kernel.stat(now, path) {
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
                self.with_path(parsed, now_ms, |kernel, path, now| match kernel.make_dir(now, path) {
                    Ok(()) => Ok(json_response(200, "OK", ok(id, now, json!({ "path": path, "made": true })))),
                    Err(error) => Err(kernel_refusal(error, id, now)),
                })
            }
            "/px1/fs/delete" => {
                if !post {
                    return method_only();
                }
                self.with_path(parsed, now_ms, |kernel, path, now| match kernel.delete(now, path) {
                    Ok(bytes) => Ok(json_response(
                        200,
                        "OK",
                        ok(id, now, json!({ "path": path, "deleted": true, "bytes": bytes })),
                    )),
                    Err(error) => Err(kernel_refusal(error, id, now)),
                })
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
                    Ok(edit) => json_response(
                        200,
                        "OK",
                        ok(
                            id,
                            now_ms,
                            json!({ "path": edit.path, "places": edit.places, "bytes": edit.bytes, "delta": edit.delta }),
                        ),
                    ),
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
                // Folders outside the workspace a person lent, by the names the agent may type. The list is what the
                // jail enforces, and the folder behind each one is deliberately not named here.
                let lent = kernel.lent_names();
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
                            "session": self.session_id,
                            "state": state,
                            "left": left,
                            "caps": caps,
                            "builtin": builtin,
                            "tools": tools,
                            "lent": lent,
                        }),
                    ),
                )
            }
            "/px1/sys/info" => {
                if parsed.method != "GET" {
                    return method_only();
                }
                // No secrets and nothing that identifies the person beyond the machine's own name, which a session
                // that is already paired already knows it is talking to.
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
                            "user": std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default(),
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
            "/px1/undo" => {
                if !post {
                    return method_only();
                }
                match self.kernel().undo_last(now_ms) {
                    Ok(undone) => json_response(
                        200,
                        "OK",
                        ok(id, now_ms, json!({ "path": undone.path, "removed": undone.removed, "bytes": undone.bytes })),
                    ),
                    Err(error) => kernel_refusal(error, id, now_ms),
                }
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
                    Ok(()) => json_response(200, "OK", ok(id, now_ms, json!({ "path": path, "bytes": text.len() }))),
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

        match self.tools.call(&tool, &command, &args) {
            Ok(result) => {
                self.kernel().end_tool_call(now_ms, &tool, "done");
                json_response(200, "OK", ok(id, now_ms, result))
            }
            Err(error) => {
                self.kernel().end_tool_call(now_ms, &tool, "failed");
                tool_error_response(error, now_ms, id)
            }
        }
    }

    /// Pull a path out of the body, then hand it to the kernel. The path is never inspected here: whether it is
    /// acceptable is the folder line's decision, and asking twice would mean two answers to one question.
    fn with_path<F>(&mut self, parsed: &Parsed, now_ms: u64, act: F) -> Response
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
        match act(&mut self.kernel(), &path, now_ms) {
            Ok(response) => response,
            Err(response) => response,
        }
    }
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
        KernelError::Jail(_) | KernelError::OutsideRoot | KernelError::LentReadOnly => 403,
        KernelError::Denied(_) | KernelError::NeedsApproval(_) => 403,
        KernelError::BudgetExhausted => 429,
        KernelError::Audit(_) => 503,
        // A journal that cannot be written means the app cannot promise the write can be taken back, so the write
        // does not happen and the agent is told the app is not ready rather than that the call was wrong.
        KernelError::Journal(_) => 503,
        KernelError::NothingToUndo => 409,
        // The request was well formed and describes something that is not there, or is there four times. That is a
        // conflict the agent can fix by itself, which is why it is not a 500.
        KernelError::Ambiguous(_) | KernelError::WouldOverwrite => 409,
        // A name that is not on the list, or says it is a secret, or is not set: the request was understood and the
        // answer is no, and all three are the agent's to deal with.
        KernelError::Env(_) => 403,
        // The request was well formed and asked for nothing. That is the agent's to fix.
        KernelError::EmptyNeedle => 400,
        KernelError::Platform(_) => 500,
    };
    let reason = match status {
        403 => "Forbidden",
        409 => "Conflict",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    };
    let detail = match &error {
        KernelError::Platform(text) | KernelError::Audit(text) | KernelError::Journal(text) => Some(text.clone()),
        KernelError::Denied(cap) | KernelError::NeedsApproval(cap) => Some(cap.to_string()),
        KernelError::Ambiguous(text) => Some(text.clone()),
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

/// A tool refusal keeps the shape every other refusal has: a code the agent can act on, a sentence, and a hint when
/// there is something useful to say.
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

/// The same loop, for an app that keeps its own handle on the server. One request per connection, and the lock is
/// taken for exactly as long as a request takes, so the screen never waits behind a scan and a scan never waits
/// behind a redraw.
pub fn serve_shared(listener: TcpListener, server: Arc<Mutex<Server>>) -> std::io::Result<()> {
    for accepted in listener.incoming() {
        let mut stream = match accepted {
            Ok(s) => s,
            Err(_) => continue,
        };
        let at = now_ms();
        let response = match read_request(&mut stream) {
            Ok(raw) => {
                let mut guard = server.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.handle(&raw, at)
            }
            Err(ParseError::Malformed) => plain(400, "Bad Request", codes::BAD_REQUEST, at),
            Err(ParseError::TooLarge) => plain(413, "Payload Too Large", codes::TOO_LARGE, at),
        };
        let _ = stream.write_all(&response.encode());
        let _ = stream.flush();
    }
    Ok(())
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
