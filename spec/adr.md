# Decision log (ADRs)

One entry per significant choice. Format: context → decision → consequences → alternatives that lost.
Entries are immutable; superseding an ADR means adding a new one that references it.

---

## ADR-001 — Windows-only for v1

**Context.** The interesting surface is Windows-specific: junctions, reparse points, ADS, ConPTY, job
objects, DPAPI, reserved device names. Cross-platform abstractions would either leak these details anyway or
hide the very edge cases the security model has to handle.

**Decision.** Ship Windows 10 22H2+/11 only. Isolate all platform code in `proxtrace-platform` so a port is a
crate swap, not a rewrite.

**Consequences.** One platform done thoroughly; POSIX users are unsupported until v2. `unsafe` is confined
to a single crate with a documented allowlist.

**Rejected.** Cross-platform via `std::fs` abstraction (loses handle-based final-path checks — the core of
the jail); Linux-first (lower value for the target user).

---

## ADR-002 — Poll-based jobs, not SSE or WebSocket

**Context.** Cloudflare Quick Tunnels **do not support Server-Sent Events** and cap **200 in-flight
requests**, returning `429` beyond that. WebSocket support through quick tunnels is undocumented.

**Decision.** Every non-trivial operation is a **job** with a bounded chunk buffer; clients poll
`GET /v1/jobs/{id}?cursor=seq`. Server dictates `poll_after_ms`. Fast tools short-circuit to a sync response.

**Consequences.** Every connection is short-lived, which is exactly what the 200 cap wants. Work survives
tunnel drops (the job keeps running; a new poll resumes from a cursor). Costs the agent a polling loop —
acceptable, since every agent runtime does HTTP polling trivially, and it works with bare `curl`.

**Rejected.** SSE (explicitly unsupported); WebSocket (undocumented through quick tunnels, needs more
crates, and long-lived connections eat the in-flight budget); long-poll (holds a slot for the entire job,
which is the pathological case for a 200-connection hard cap).

**Follow-up.** If named tunnels land (M6+), SSE becomes an optional transport behind a capability flag. The
job/cursor model stays the source of truth either way.

---

## ADR-003 — Hand-rolled router on `hyper`, not `axum`

**Context.** Tenet T-4 (minimal deps) meets a 9-route API.

**Decision.** `hyper` + `http-body-util` + ~300 lines of explicit routing, gates, and body-capped extraction.

**Consequences.** Full control over the cheap-first gate order (T-11), no `tower` tree (~25 crates), and the
route table is a `const` array a test asserts against. Costs us some ergonomics; mitigated by the fact that
the handler surface is tiny and frozen.

**Rejected.** `axum` (ergonomic, but its layering encourages "middleware later" rather than a provable gate
order, and pulls a large tree); `actix-web` (heavier, own runtime story); `tiny_http` (no async, supervision
awkward).

---

## ADR-004 — 60-bit pairing code, single window, human admission mandatory

**Context.** `/v1/pair` is reachable by anyone with the public URL. An 8-character code (the original sketch,
≈40 bits) is fine against a polite attacker and marginal against one with 1 000 IPs and no rate limit.

**Decision.** 12 characters of Crockford base32 (`XXXX-XXXX-XXXX`, 60 bits), lazily rotated, single-use, one
pending request globally, 5 attempts/IP/window, exponential ladder lockout, 5-minute window, and admission
only by a human in the TUI.

**Consequences.** ~2⁻⁴⁷ success probability against a 1 000-IP flood in one window — not a risk worth more
design. Costs the human one keystroke, which is the point.

**Rejected.** 8-char code (too small once the URL is public); longer code (human transcription errors —
though the invite blob/QR mostly removes transcription, 12 is a good ceiling); no human step at all
(unacceptable: I-3).

---

## ADR-005 — Ed25519 request signatures, agent-held keypair

**Context.** Requests must be authenticated through a public URL where every byte is observable and
replayable by anyone who learns the credential.

**Decision.** The agent generates a keypair locally; only the public key is sent at pairing. Every request is
signed over a canonical string including method, path, body hash, timestamp, nonce, and `session_id`.

**Consequences.** The host never holds a reusable agent credential — a host disk/memory compromise doesn't
yield impersonation. Signatures bind body and session, so neither replay nor cross-session reuse works.
Verification costs ~60 µs, cheap enough for the pre-auth gate. Cost: one crypto crate (`ed25519-dalek`) and
canonicalization discipline (fuzz-tested round trip).

**Rejected.** Bearer token in `Authorization` (replayable by anyone who sees it, including through logs or a
compromised edge — unacceptable given T-6); HMAC with a shared secret (server must *store* the secret, so
compromise of the host's memory/state yields a long-lived credential — strictly worse); mTLS (impossible
through a quick tunnel); JWT (a crate tree for something we don't need).

---

## ADR-006 — Approvals and policy edits are TUI-only; no HTTP control plane

**Context.** The tempting design is `POST /v1/approve` so agents can self-serve. That would make the
approval gate an *agent-controlled* step — i.e. not a gate.

**Decision.** No HTTP endpoint may approve, widen scope, extend a session, edit policy, or shut down. These
actions exist only as TUI intents. The route table is asserted by a test; probing control-plane paths returns
a uniform 404.

**Consequences.** The human is structurally in the loop (I-3). Costs remote/convenience UX — deliberate.
Headless automation of Proxtrace is impossible by construction, which is also why it isn't a C2 framework.

**Rejected.** Authenticated approval endpoint (turns the gate into another credential to steal);
"trusted mode" flag that disables approvals globally (nobody can demonstrate it stays on).

---

## ADR-007 — Custom tools are declarative YAML, not a plugin ABI

**Context.** "You can make your own tools, hot reloadable" is a headline feature and also the easiest way to
introduce arbitrary code execution *by design*, plus a maintenance nightmare if it's a binary ABI.

**Decision.** Manifests map onto built-in executors with declared `requires` capabilities, enforced by the
same policy engine. No Rust plugins, no WASM, no `eval`, no Lua in v1. First-run of a new/changed manifest is
approval-gated; reloads are transactional.

**Consequences.** Tool authors get 90% of real needs (run a command, read a file, format output) with zero
unsafe surface, and capability escalation through a manifest is impossible (ER13). Costs expressiveness —
accepted; a scripting sandbox is a possible v2 conversation with a proper capability model.

**Rejected.** Rust `dylib` plugins (ABI-instable, defeats auditability, a loaded library owns the process);
WASM (`wasmtime` is ~a dozen crates and a new security domain); Rhai/Lua (a whole language embed for what a
YAML step list covers).

---

## ADR-008 — One session at a time, hard

**Context.** Multi-agent concurrency is a natural feature request.

**Decision.** v1 enforces exactly one admitted agent via a state machine that cannot express otherwise, plus
a pending-request limit of one. A queue arrives in M5.

**Consequences.** Unambiguous attribution in the audit log, no confused-deputy between agents, one visible
agent card in the UI (which is what makes T-9 possible). Costs parallelism the target use case doesn't need.

**Rejected.** Concurrent agents with per-agent caps (audit and UX complexity, and the human can't hold two
narratives at once).

---

## ADR-009 — Reject `cloudflared --allowed-mail` (protected quick tunnels)

**Context.** Since October 2026, quick tunnels can require an email OTP gate. It superficially resembles
exactly what we want, and it would even keep non-CF traffic away for free.

**Decision.** Do not support it. Document why.

**Consequences.** No false sense of protection, and one less failure mode. `--allowed-mail` requires an
interactive browser session and explicitly does not support non-interactive clients — an agent cannot
complete a PIN, so the feature is unusable for the primary client. It also wouldn't help against the real
threat (someone who has the agent's key), and it would let a user believe the URL is "protected" when the
agent path isn't. Our own pairing + signature layer is the authorization system; the tunnel is transport.

**Rejected.** Enabling it opportunistically (breaks agents); using it as a "just in case" extra (adds a step
that can't be satisfied).

---

## ADR-010 — Hash-chained JSONL audit log

**Context.** A local log an attacker (or a panicking user) can edit is not evidence, and "trust me, it's in
the log" is a weak claim for a tool whose whole point is accountability.

**Decision.** Newline-delimited JSON records, each carrying `prev` and its own `blake3(prev ‖ record)`, with
chain anchors across rotations, `fsync` per record in strict mode, and `proxtrace audit verify`.

**Consequences.** Local tampering is detectable (not impossible — a local root attacker can rewrite the whole
chain; we say so plainly). Cost: a trivial hash per record and a slightly larger file.

**Rejected.** Plain JSONL (no integrity); a database (`rusqlite`/sled = dependencies and a corruption story
for no user-visible gain); remote-only logging (privacy, offline).

---

## ADR-011 — Actor + typed message passing, not shared-state locks

**Context.** Session state is touched by HTTP handlers, the tunnel supervisor, tool tasks, and the TUI.

**Decision.** A single `app` actor owns all mutable state; every mutation is an `Intent` message; every
observable effect is an `Event` message. No `Arc<RwLock<..>>` around domain state.

**Consequences.** Invariants are local to one owner, the audit trail falls out of the event stream rather
than being sprinkled through handlers, and races are impossible by construction. Costs some throughput we
don't need and requires discipline about message granularity.

**Rejected.** `Arc<RwLock<State>>` (lock-ordering bugs, invariant scattering, audit as afterthought);
channels per subsystem with shared state behind `Mutex` (best of neither).

---

## ADR-012 — Fail closed on unparseable policy or state

**Context.** T-8. Malformed YAML, corrupt rate-limit state, clock skew, unknown fields.

**Decision.** Deny, surface in the TUI, require a human fix. Unknown config keys are hard errors. Corrupt
persisted state = deny-all-until-cleared.

**Consequences.** A typo in `permissions.yaml` stops the app instead of silently granting defaults. That is
the correct trade for a security boundary, and `proxtrace config validate` makes it cheap to discover.

**Rejected.** Lenient parsing with warnings (the classic path from "warning in a log nobody reads" to
"permissive in production"); last-known-good silently (hides a hostile edit — the audit log diff makes an
*intentional* fallback acceptable later, but not a silent one).
