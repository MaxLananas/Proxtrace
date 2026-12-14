> Évolution de branche : profils PC temporisés et bureau Windows ; voir [contrat actuel](../docs/HOST-EXECUTION.md). Le mode `full` explicitement activé ne demande pas une approbation par action. Le périmètre historique ci-dessous ne constitue pas une annonce de prise en charge UAC.

# Proxtrace — Engineering Specification

**Version** 1.0 · **Protocol** `px1` · **Target** Windows 10 22H2+ / Windows 11, x86_64 (aarch64 unbuilt)
**Status** as built · **Audience** implementers, reviewers, red team

---

## What this document is, now that it is 1.0

This began as a design for something larger than what was built. It was kept because a specification that gets
quietly rewritten to match the code is a specification worth nothing: the interesting question is not "what does the
program do" (the code answers that) but "what was intended, and where did the intention change". So the sections stay
as they were written, and this table says which of them the shipped program follows. Everything here is a deliberate
cut, recorded with its reason in [`notes/DECISION-RECORD.md`](../notes/DECISION-RECORD.md); nothing listed as absent
is half-built.

| Spec says | What 1.0 does |
|---|---|
| §8.1 a table of built-in tools (`sys.info`, `fs.watch`, `exec.pwsh`, `reg.*`, `screen.capture`, …) | Four operations only: read, list, write, delete, inside one folder. A tool is a separate program the app talks to over `px1.tool`, not a built-in verb. The rest of the table was cut because each row is an authority this app would then have to defend, and the point of the folder line is that it does not have them. |
| §8.1 `exec.pwsh` / `exec.cmd` | **Reversed in 2.1.0, deliberately.** This row used to say "not built, and not planned", with the reason: an agent that can run PowerShell inside the folder can leave the folder, so the jail would be decoration. That reason is still true, and PowerShell shipped anyway — as a separate tool (`px-pwsh`) whose manifest says in its summary that it is arbitrary code with your rights, whose calls stop at the window by default (`tools.call` is `ask`), and whose question names the command rather than the word "pwsh". The jail is not decoration for the app's own file operations and never was; a shell is the one operation that opts out, and the app now says so in one line rather than pretending otherwise. See §8.2zs. |
| §8.3 declarative YAML tools, hot reload, `requires` smuggling rules | Replaced by an approval list: a program is approved once, by the hash of its bytes, by a person, and only then does it exist as far as an agent is concerned (`crates/app/src/approval.rs`). A manifest that is code is still code; a hash at least says which code. |
| §8.3 "first-run gate: a human clicks" | Built, without a click: `proxtrace tool PATH --trust` is the gate, the screen shows what is waiting, and a rebuilt tool needs approving again because the hash changed. |
| §10 strikes, bans, pause, kill on an IP timeline | A per-session operation budget that refuses rather than counts, and the kill switch: closing the window stops the tunnel and the session with it. An IP is not an identity and a strike counter implies it is. |
| §11 a TUI with mouse, command palette, approval modals | Four tabs, eight keys, no mouse, no modal. Approval is a thing you do from the command line before the app starts, not a question it asks you while an agent is waiting. |
| §12 `proxtrace.yaml` with precedence chains | `settings.yaml` for the machine and `workspaces/<hash>/policy.yaml` for one folder, both exportable and importable, with a whole-file refusal on any key the build does not know (`crates/app/src/settings.rs`). |
| §15 distribution with a signed update channel | The build carries no key for downloads, so installs and updates are refused with a reason rather than half-trusted. See D-46 in the decision record: a key whose other half is a laptop is not a trust root. |
| §9.1 downloading and pinning the tunnel helper | The executable carries no helper: it looks for `--helper`, then a remembered path, then the one it installed, then a `cloudflared` on `PATH`, and offers once to fetch one only when a terminal is attached. Built, one command: `proxtrace helper add` fetches Cloudflare's own release for this platform over https through `curl`, prints the hash, installs it, and records it. `--expect` makes the hash a condition and `--pin` makes it a signature; a pin needs a build that carries a key, and none does yet. |

What the spec gets exactly right, and what the code follows to the letter: the folder jail (§7.4), the record before
the act (§12.2), the pairing code that never travels in a response (§5.4), signed and replay-protected requests
(§6.3), and the refusal to let a second window exist.

---

## Table of contents

- [00. Executive summary](#00-executive-summary)
- [01. Goals and non-goals](#01-goals-and-non-goals)
- [02. Engineering tenets](#02-engineering-tenets)
- [03. Threat model](#03-threat-model)
- [04. Architecture](#04-architecture)
- [05. Wire protocol](#05-wire-protocol)
- [06. Session and authentication](#06-session-and-authentication)
- [07. Permissions](#07-permissions)
- [08. Tools](#08-tools)
- [09. Tunnel lifecycle](#09-tunnel-lifecycle)
- [10. Abuse control: rate limiting, pause, blacklist](#10-abuse-control)
- [11. The TUI](#11-the-tui)
- [12. Configuration and observability](#12-configuration-and-observability)
- [13. Testing and red team](#13-testing-and-red-team)
- [14. Performance budgets](#14-performance-budgets)
- [15. Distribution and operations](#15-distribution-and-operations)
- [16. Roadmap, risks, open questions](#16-roadmap-risks-and-open-questions)
- [Appendix A. Error taxonomy](#appendix-a-error-taxonomy)
- [Appendix B. Invariants](#appendix-b-invariants)

---

## 00. Executive summary

Proxtrace is a single Windows process that does four things:

1. **Runs a TUI** (`ratatui` + `crossterm`) where a human sees and controls everything.
2. **Supervises a `cloudflared` child process** that publishes `http://127.0.0.1:<port>` on a random
   `*.trycloudflare.com` hostname.
3. **Serves a small HTTP/1.1 JSON API** (`px1`) over that tunnel, gated by an explicit admission
   handshake and Ed25519 request signatures.
4. **Executes tools** — PowerShell, file CRUD, process and system queries, plus user-authored YAML tools
   that hot-reload from disk — subject to a capability policy the human can tighten live.

It exists because agents have a workspace and no hands. Proxtrace lends them hands with a leash: named
identity, human admission, least privilege, full audit trail, one agent at a time, revocable instantly.

**The one-sentence threat model:** anyone on the internet can reach this endpoint and try to convince it
they are your agent; the design must make that a losing game even against an attacker who has read this
document.

Two hard platform constraints shape the whole protocol — Cloudflare Quick Tunnels **do not support SSE**
and cap **200 in-flight requests** (then `429`). So `px1` is **poll-based, job-oriented, and
backpressure-aware** from the first byte. See [ADR-002](adr.md).

---

## 01. Goals and non-goals

### Goals

| # | Goal | Measure |
|---|---|---|
| G1 | An agent can be productive within 60 seconds of the TUI printing an invite | Connect → first successful `exec` in < 60 s with only URL + code pasted into chat |
| G2 | A competent human can always tell what the agent is doing | Every side effect appears in the activity log before or as it happens; no invisible operations |
| G3 | Hostile internet traffic cannot become code execution | Red-team suite (§13) green; zero auth bypasses; per-request cost bounded |
| G4 | Least privilege is real, not decorative | Every tool call checked against session caps; path jail escapes impossible by construction |
| G5 | The human can stop everything in one keystroke | `Esc Esc` revokes + pauses in < 50 ms; tunnel kill < 2 s |
| G6 | Custom tools are a 30-second loop, not a compile cycle | Save YAML → live in TUI < 250 ms, no restart |
| G7 | The codebase stays small enough to audit in an afternoon | ≤ 12 kLOC non-test at v1.0; ≤ 40 direct deps, each justified |
| G8 | Runs on a locked-down corp laptop | No admin, no drivers, no service install, no Defender exclusions required |

### Non-goals (v1)

- **N1 — Not a reverse shell / C2.** No persistence, no autostart, no stealth, no headless mode, no
  hiding from the user, no running without the TUI attached. Non-negotiable: see §02 T-9.
- **N2 — Not Linux/macOS.** Windows-only is a deliberate constraint: one platform's edge cases done
  thoroughly beats three done shallowly. (Ports are a v2 conversation; the spec isolates
  `proxtrace-platform` so it stays possible.)
- **N3 — Not a multi-tenant server.** One agent, one session. Queueing/multi-agent lands in M5+.
- **N4 — Not an identity provider.** No accounts, no OAuth, no cloud service. Local pairing code is the
  root of trust.
- **N5 — Not a file-sync product.** File transfer exists to serve task execution, capped and audited.
- **N6 — Not production infrastructure.** Quick Tunnels explicitly carry no SLA (§09). Proxtrace is a
  development and pair-programming tool; it says so on startup.

---

## 02. Engineering tenets

Each tenet below is a rule that can be violated by a reviewer in a PR review. Tenets marked **T-n** are
referenced by tests and checklists.

**T-1 — Modern shell, smooth, interactive.**
The TUI is the product, not a debug view. Event-driven redraw (no polling loops), input latency < 16 ms,
every list fuzzy-findable, every destructive action undoable or confirmable, zero flicker (double-buffered
diff rendering, no full clears), mouse optional, keyboard complete.

**T-2 — Clean, readable, scalable, modular.**
One responsibility per module; dependency direction strictly inward (`tui → app → core`, never the
reverse); no `unwrap`/`expect` outside tests and `main` bootstrap (enforced by lint); no module over 600
lines; public boundary types are `#[non_exhaustive]` enums with total `match` coverage. A new contributor
must be able to add a built-in tool by touching exactly one new file plus one registry line.

**T-3 — Secure, red-teamed statically and dynamically.**
Static: `clippy -D warnings`, `cargo-deny`, `cargo-audit`, Miri on `proxtrace-core`, `#![forbid(unsafe_code)]`
outside `proxtrace-platform` (which allows exactly one documented `unsafe` module for Win32 handle APIs).
Dynamic: fuzzing on every parser, property tests on every path/permission decision, a scripted adversary
suite in CI (§13), and a published threat model kept current.

**T-4 — Minimal crate dependencies.**
Every new dependency needs: license in allowlist, no duplicate tree slot, < 200 transitive crates net, and
a one-paragraph justification in the PR. Prefer 40 lines of audited local code over a 4000-line crate we
don't need. No proc-macro-heavy frameworks; no async runtime alternatives.

**T-5 — YAML by default.**
All configuration, policies, and tool manifests are YAML, comment-preserving, human-diffable. JSON appears
only where a machine format is required: the wire protocol and the JSONL audit log. No TOML, no INI, no
`.env`.

**T-6 — The tunnel URL is public.**
Treat `*.trycloudflare.com` as known to adversaries from second one. Nothing about "having the URL"
authorizes anything. No secret in path, query, or hostname. Scanners arrive within minutes; the design
assumes them.

**T-7 — One session.**
One process instance, one tunnel, one admitted agent. Enforced by a named mutex, a process job object, and
a session state machine that can only produce one active agent. This is a security property (no
confused-deputy, no attribution ambiguity), not a limitation to be worked around.

**T-8 — Fail closed and loud.**
On any ambiguity — malformed policy, unknown tool capability, clock skew, unparseable manifest, missing
`cloudflared` — deny and surface it in the TUI. Never degrade to permissive, never guess.

**T-9 — Visible or not at all.**
No background service, no tray-only mode, no `--daemon`, no autostart, no `--quiet` that hides the
active-session banner. Closing the window or killing the process ends exposure. Optional Windows Firewall
rules are never installed. This tenet is why the project is not a RAT, and it will not be relaxed.

**T-10 — The human is the authority.**
Approvals, scope grants, and policy edits exist at exactly one place: the local TUI. No HTTP endpoint can
approve, widen a scope, or extend a session. See [ADR-006](adr.md).

**T-11 — Cheap work first.**
Every request passes layered gates in ascending cost: connection limits → size cap → fixed-header parse →
rate limit → signature verify → JSON parse → policy → execute. No expensive check ever runs before a cheap
one rejects.

**T-12 — Nothing is untested because it's Windows-y.**
Junction traversal, ADS, reserved device names, 8.3 aliases, case folding, long paths, UNC, and codepage
weirdness each get explicit tests (§13.4). "Works on my machine" is not a test result.

---

## 03. Threat model

### 3.1 Assets

| ID | Asset | Impact if lost |
|---|---|---|
| A1 | Code execution on the host | Total. Everything below is moot. |
| A2 | Read access to files (SSH keys, `.env`, browser profiles, tokens) | Credential compromise, lateral movement |
| A3 | Write access to files | Supply-chain poisoning, persistence, data destruction |
| A4 | Agent credential (Ed25519 private key) | Impersonation for the life of the session |
| A5 | Pairing code | Enables a pending admission request (still human-gated) |
| A6 | Audit log integrity | Loss of attribution and forensics |
| A7 | The human's attention / consent | Social engineering: "just approve it" |

### 3.2 Adversaries

| ID | Adversary | Capability | Primary defenses |
|---|---|---|---|
| AD1 | Internet scanner | Enumerates `*.trycloudflare.com`, sends junk | Uniform 401s, tiny pre-auth surface, rate limit before parse, no version/CVE fingerprint |
| AD2 | Targeted attacker who reads this spec | Full protocol knowledge, can replay, fuzz, flood | Ed25519 sigs + nonce replay cache + URL↔session binding + 60-bit pairing code + human admission |
| AD3 | Attacker with the tunnel URL only | Everything T-6 grants | Nothing. URL is not authorization anywhere in the design |
| AD4 | Attacker with the pairing code only | Can submit one `pair` request | Human sees name/IP/fingerprint; can deny; rate-limited; window closes on failure |
| AD5 | Attacker with the agent private key | Full authorized tool surface until revocation | Expiring sessions, op budget, TUI visibility, one keystroke revoke, hash-chained audit |
| AD6 | Malicious/compromised agent (the realistic one: prompt-injected model) | Authorized calls, malicious intent | Capability scopes, approval gates for destructive verbs, path jail, redaction scanner, budgets, human review stream |
| AD7 | Local unprivileged process on the host | Can hit `127.0.0.1:port` directly, read our files | Same auth required locally; secrets in memory + DPAPI; lockfile owned by user |
| AD8 | Malicious custom tool author | Arbitrary PowerShell via YAML | Manifests are code: flagged, diffed, policy-scoped, never auto-trusted on change |
| AD9 | Network attacker | MITM on the tunnel | TLS from Cloudflare edge; we never see plaintext off-host; signatures are end-to-end regardless |

### 3.3 Explicitly out of scope (documented, not defended)

- Kernel-level or admin-level malware already on the host.
- A user who approves everything without reading (social engineering wins; §11 mitigations reduce but cannot
  eliminate this).
- Cloudflare itself being malicious or compromised (we trust the edge for TLS termination and IP attribution).
- Denial of service by an attacker who can saturate your uplink.
- Physical access.
- Model-provider logging of the credential if the agent pastes it into chat — mitigated by short TTLs and
  rotation (§06.7), not eliminated.

### 3.4 Attack tree (abridged)

```
Goal: unauthorized code execution
├── Bypass authentication
│   ├── Guess/replay a signature        → Ed25519 (2^128) + nonce cache           [blocked]
│   ├── Steal credential from memory    → zeroize, no swap, short TTL             [mitigated]
│   ├── Steal credential via chat log   → rotation, TTL, revoke; user education   [mitigated]
│   ├── Timing-oracle the verifier      → constant-time + fixed dummy verify     [blocked]
│   └── Confuse sessions across tunnels → session_id in signed string (§06.5)    [blocked]
├── Bypass the human admission step
│   ├── Auto-admit path in code         → no such code path exists; invariant I-3 [blocked]
│   ├── Brute-force pairing code        → 60 bits, 5 attempts, 30 s ladder       [blocked]
│   └── Deny-then-retry flood to fatigue the user → one pending request max, cooldown [blocked]
├── Bypass the policy layer
│   ├── Path traversal / junction / ADS  → handle-based final-path check (§07.4)  [blocked]
│   ├── Command injection via args       → no shell string building; argv arrays   [blocked]
│   └── Custom tool with hidden powers   → manifest caps are declared & enforced   [blocked]
└── Disable the defense
    ├── Kill the process (then nothing runs)                                     [safe]
    ├── Edit policy file on disk        → watched, diffed, re-validated, logged   [visible]
    └── Flood to force fail-open        → fail closed (T-8); overload returns 503  [blocked]
```

---

## 04. Architecture

### 4.1 Process model

One process, one tokio runtime, no IPC, no local socket, no helper daemon.

```
                        ┌────────────────────── proxtrace.exe (single process) ───────────────────────┐
                        │                                                                            │
  internet ──TLS──► Cloudflare edge ──tunnel──► cloudflared.exe (child, Job Object)                  │
                        │                              │ 127.0.0.1:<port>                              │
                        │                              ▼                                              │
                        │   ┌──────────────────────────────────────────┐                              │
                        │   │  http (hyper/axum)  ── gates ──► router   │                             │
                        │   └─────────────┬────────────────────────────┘                             │
                        │                 │ Command (mpsc, typed)                                     │
                        │                 ▼                                                          │
                        │   ┌──────────────────────────────────────────────────────┐                 │
                        │   │ app / orchestrator (single owner of state, !Send safe)│                │
                        │   └───┬───────────┬──────────────┬────────────┬──────────┘                 │
                        │       │           │              │            │                            │
                        │   session    policy engine     tools       tunnel supervisor               │
                        │   registry   (caps, jail)   (built-in +     (spawn, health,                │
                        │       │           │          hot-reload)     restart, URL capture)          │
                        │       │           │              │            │                            │
                        │       └───────────┴──────────────┴────────────┘                            │
                        │                       │ Event (mpsc, typed, lossless for audit)             │
                        │                       ▼                                                     │
                        │   ┌──────────────────────────────────────────┐    ┌──────────────────────┐  │
                        │   │ TUI (ratatui, own thread) — renders      │───►│ audit.jsonl (hash-   │  │
                        │   │ Event stream, emits Intent               │    │ chained, append-only)│  │
                        │   └──────────────────────────────────────────┘    └──────────────────────┘  │
                        └────────────────────────────────────────────────────────────────────────────┘
```

**Concurrency model.** The TUI thread never blocks on I/O. All state mutation flows through one
`app` actor: inbound HTTP handlers and TUI input both send typed `Intent`s into a single `mpsc` channel
owned by the actor, so there are no locks around session state and no data races by construction. The actor
emits `Event`s to the TUI (coalesced at frame boundaries) and to the audit writer (never coalesced).
Tool execution runs in supervised tasks that report progress as events.

**Why not `Arc<RwLock<State>>`:** it invites lock-ordering bugs, makes invariants (one active agent) hard to
express, and makes the audit trail a side effect rather than a fact. Actor + typed messages is ~200 lines
and eliminates the class.

### 4.2 Crate layout

Cargo workspace, strictly layered, dependency direction inward only.

```
proxtrace/
├── crates/
│   ├── proxtrace-core/        # domain types, state machine, protocol structs. NO I/O. no_std-friendly.
│   │   ├── protocol/          # px1 envelopes, error taxonomy, version negotiation
│   │   ├── session/           # SessionState machine, capabilities, nonce cache, clock trait
│   │   ├── policy/            # policy evaluation (pure functions), path jail algebra
│   │   └── audit/             # hash-chain record types + verification
│   ├── proxtrace-proto/       # serde impls + JSON Schema generation; shared with clients via xtask
│   ├── proxtrace-platform/    # THE ONLY crate allowed `unsafe` (Win32: job objects, ConPTY,
│   │                          #   handle-based path resolution, DPAPI, named mutex, process tree kill)
│   ├── proxtrace-tools/       # built-in tool impls, one file per tool + registry
│   ├── proxtrace-tunnel/      # cloudflared acquisition, supervision, URL/health parsing
│   ├── proxtrace-server/      # HTTP layer: gates, router, handlers. Transport only.
│   ├── proxtrace-app/         # the actor, intents/events, orchestration
│   ├── proxtrace-tui/         # ratatui widgets, views, keymap, command palette
│   └── proxtrace-cli/         # `proxtrace` binary: arg parsing, bootstrap, panic hook
├── tools/                     # user tools (YAML), hot-reload root
├── spec/                      # this document, ADRs, schemas
└── xtask/                     # schema gen, msrv check, dep budget report, release
```

Rules: `core` depends on nothing internal. `server` and `tui` never depend on each other. `tools` knows
`core` only. Nothing but `cli` owns `main()`.

### 4.3 Dependency budget

Direct dependencies with justification. Hard cap **40** at v1.0 (current plan: 33 + 6 dev-only).

| Crate | Why | Rejected alternative and why |
|---|---|---|
| `tokio` (rt-net-io-time-process-sync-signal) | Runtime, process supervision, timers | `async-std` (unmaintained), `smol` (ecosystem) |
| `hyper` + `http-body-util` + `tokio-util` | HTTP/1.1 server, minimal | `axum`/`actix` — ergonomic but pull `tower`/`tower-http` and ~25 crates for a 6-route API. We hand-roll a 300-line router ([ADR-003](adr.md)) |
| `serde`, `serde_json` | Wire format (T-5 exception) | `minicbor` (unreadable by agents with `curl`) |
| `serde_yaml_ng` | YAML config/manifests | `serde_yaml` (unmaintained), `saphyr` (lower level, more code) |
| `ed25519-dalek` | Request signatures | HMAC via `hmac`+`sha2` (server must hold a shared secret; worse) — [ADR-005](adr.md) |
| `blake3` | session ids, audit chain | `sha2` only (slower, one hash crate fewer) — kept both, both tiny |
| `subtle` | Constant-time compares | — (12 lines, correct implementation matters) |
| `zeroize` | Wipe secrets | — |
| `rand_core`/`getrandom` | CSPRNG | — |
| `ratatui`, `crossterm` | TUI | `cursive` (heavier, callback-based), `iocraft` (less mature) |
| `clap` (derive) | CLI | hand-rolled (error-prone help/validation) |
| `tracing`, `tracing-subscriber` | Structured logs | `log`+`env_logger` (weaker spans) |
| `notify` | Hot reload | polling watcher (needs 250 ms budget on Windows; `notify` uses `ReadDirectoryChangesW`) |
| `globset` | Scope globs | hand-rolled (glob semantics are a footgun) |
| `ipnet` | CIDR allow/deny | — |
| `arc-swap` | Hot-swappable policy/tool snapshot | `RwLock` (reader contention on every request) |
| `parking_lot` | Small locks where unavoidable | `std` (poisoning, no fair guards) |
| `thiserror` | Error types | `anyhow` alone (no typed errors at boundaries) |
| `time` (`formatting`, `parsing`) | RFC 3339 timestamps | `chrono` (heavier), `jiff` (promising, revisit) |
| `qrcode` (optional feature) | Show invite URL as QR for humans | — |
| `rpassword` | Optional code re-display gate | — |

Dev-only: `proptest`, `insta`, `cargo-fuzz`, `tempfile`, `assert_cmd`, `tokio-test`.
Gate: `cargo-deny` (licenses: MIT/Apache-2.0/BSD-2/BSD-3/ISC/Unicode-3.0 only; ban wildcards, `git` deps,
unknown registries) + `cargo-audit` + a checked-in `dep-budget.txt` that fails CI if the transitive count
crosses the recorded +10% line.

### 4.4 State machine

```
        ┌──────────┐  spawn cloudflared   ┌──────────────┐  hostname captured  ┌───────────────┐
        │  BOOT    │─────────────────────►│ TUNNEL_START │────────────────────►│ TUNNEL_UP     │
        └────┬─────┘                      └──────┬───────┘                     └───────┬───────┘
             │ cloudflared missing               │ crash                               │ open pairing window
             ▼                                   ▼                                     ▼
        ┌──────────┐                      ┌──────────────┐                     ┌───────────────┐
        │ DEGRADED │◄─────────────────────│  TUNNEL_DOWN │◄─── health fails ───│ PAIRING_OPEN  │
        └──────────┘    operator fix      └──────────────┘                     └───────┬───────┘
                                                                                      │ pair request
                                                                                      ▼
        ┌──────────┐   Esc Esc / revoke   ┌──────────────┐   human admits     ┌───────────────────┐
        │  PAUSED  │◄─────────────────────│   ACTIVE     │◄───────────────────│PENDING_ADMISSION  │
        └────┬─────┘                      └──────┬───────┘   (deny → PAIRING_OPEN) └───────────────────┘
             │ resume                          │ idle timeout / TTL / hostname change
             └────────────────────────────────►└──────────────► REVOKED ──► (new pairing window, new session_id)
```

Transitions are the only way state changes; each is a pure function `transition(state, Input) -> Result<State>`
in `proxtrace-core::session`, exhaustively unit-tested (all pairs, including every illegal transition).
Illegal transitions are `Err`, never silently ignored, and are audit-logged as `session.illegal_transition`.

### 4.5 Threads

| Thread | Owns | Rule |
|---|---|---|
| `main`/runtime worker(s) | HTTP handlers, tunnel supervisor, tool tasks | Never touch TUI state directly |
| `app-actor` (spawned task) | All mutable state | Only consumer of `Intent` |
| `tui` | Terminal, render loop | Blocks only on input + frame timer |
| `audit-writer` | Append-only file + hash chain | `fsync` per record in `strict`, batched in `fast` |
| `cloudflared` child | Tunnel | Supervised; in a Job Object so it dies with us |

---

## 05. Wire protocol

### 5.1 Transport decisions

- **HTTP/1.1 only** over TLS terminated at the Cloudflare edge. No HTTP/2 (nothing to gain through a
  single-connection quick tunnel; `h2` costs crates), no WebSocket, no SSE.
- **No SSE** — Quick Tunnels don't support it [ADR-002]. Streaming is **poll-based over a bounded job
  buffer**, which is also the right answer for the 200 in-flight cap: every connection is short-lived.
- **No cookies, no sessions-as-tokens.** Stateless request signing. This removes CSRF and cookie-scoping
  bug classes entirely.
- **Bodies are `application/json; charset=utf-8`**, ≤ 64 KiB (§10.2). File transfer is chunked by the
  client into signed requests, not multipart.
- Malformed anything → a single uniform error shape from §5.6 with no hints, no server banner, no
  `Server:` header (`hyper` default removed), no `Date` skew leak.

### 5.2 Envelope

Every response body, success or failure, is one JSON object:

```json
{
  "v": "px1",
  "ok": true,
  "id": "req_01J9Z4K2M8QF",
  "ts": "2026-12-10T14:22:07.918Z",
  "body": { }
}
```

```json
{
  "v": "px1",
  "ok": false,
  "id": "req_01J9Z4K2M8QG",
  "ts": "2026-12-10T14:22:08.002Z",
  "err": {
    "code": "px1.auth.bad_signature",
    "msg": "request rejected",
    "retryable": false,
    "retry_after_ms": null
  }
}
```

Rules: `v` first, `ok` second (stable prefixes make `grep`-based clients trivial). Error `msg` is
**generic and stable**; detailed diagnostics go to the local audit log, never to the caller (no oracle).
`id` is a 26-char ULID-like token (time-sortable, `req_` prefixed) and appears in the audit log so a human
can join an agent complaint to a log line.

### 5.3 Endpoints

| Method | Path | Auth | Purpose |
|---|---|---|---|
| `GET` | `/v1/session` | optional | Null: pre-auth capability probe. Signed: full session view + heartbeat |
| `POST` | `/v1/pair` | pairing code | Submit an admission request |
| `POST` | `/v1/pair/status` | pair secret | Poll admission decision (`pending`/`admitted`/`denied`/`expired`) |
| `GET` | `/v1/tools` | signed | List tools + input schemas + caps each requires |
| `POST` | `/v1/call` | signed | Invoke a tool → sync result or `job_id` |
| `GET` | `/v1/jobs/{id}` | signed | Poll job: status, output chunks from `cursor`, exit info |
| `POST` | `/v1/jobs/{id}/cancel` | signed | Best-effort cancel (process tree kill) |
| `POST` | `/v1/revoke` | signed | Agent relinquishes its session (good citizen) |
| `GET` | `/v1/health` | none | Liveness only, **constant** `{"v":"px1","ok":true}` — same body whether or not a session exists |

Deliberately absent: no `/approve`, no `/policy`, no `/config`, no `/shutdown`, no `/exec` shortcut.
Control-plane actions are TUI-only (T-10). The complete authoritative route list is a `const` array
asserted in tests — adding a route fails a test until the array and its threat entry are updated.

### 5.4 Pairing flow (the only unauthenticated state change)

```http
POST /v1/pair
X-Px-Pair-Code: 7F2Q-9WKR-3M4X
Content-Type: application/json

{
  "agent_name": "arena-agent",
  "agent_version": "2026.12",
  "public_key": "9f2c...base64url-ed25519-32B",
  "requested_caps": ["fs.read", "exec.pwsh", "fs.write"],
  "client_hint": "arena/agent-mode"
}
```

Response `202`:

```json
{ "v":"px1","ok":true,"id":"req_...","ts":"...",
  "body": { "pair_id":"pair_01J9Z4", "pair_secret":"<32B base64url, returned once>",
            "expires_at":"2026-12-10T14:24:07Z",
            "notice":"A human must admit this request in the Proxtrace UI." } }
```

The TUI immediately shows a modal with the agent's name, its claimed version, the source IP + country from
`CF-Connecting-IP`, the key fingerprint (first 8 bytes of `blake3(pubkey)`, grouped), and the requested caps
versus the default policy. The human chooses **Admit**, **Admit with edits** (tick which caps), or **Deny**.

`POST /v1/pair/status` with `{pair_id, pair_secret}` returns:

| Status | Body |
|---|---|
| `pending` | `{"status":"pending","expires_at":"..."}` |
| `admitted` | `{"status":"admitted","agent_id":"agt_...","session_id":"ses_...","scopes":[...],"expires_at":"...","server_time":"..."}` — the `pair_secret` now doubles as nothing; the agent's *private key* is its credential |
| `denied` | `{"status":"denied"}` (no reason given; the reason is shown locally) |
| `expired` | `{"status":"expired"}` |

Pairing invariants: exactly one pending request may exist at a time (a second `pair` gets `409` and is
logged); the pending request lives 120 s; 5 wrong codes from one IP → 30 s ladder lockout; the pairing
window itself auto-closes 5 minutes after opening or on first admit, and reopens only by human action.

### 5.5 Jobs, streaming, and backpressure

Long or mutating operations return a job immediately instead of holding a connection — required because of
the 200 in-flight cap and because a dropped tunnel must not lose work.

```http
POST /v1/call
{ "tool":"exec.pwsh", "args": { "command":"Get-ChildItem ~/src | Measure-Object" },
  "idempotency_key":"01J9Z4K2M8QF", "timeout_ms": 15000, "mode":"auto" }
```

```json
{ "v":"px1","ok":true, ...,
  "body": { "mode":"job", "job_id":"job_01J9Z4N2",
            "state":"running", "cursor":0,
            "poll_after_ms": 250 } }
```

Polling:

```http
GET /v1/jobs/job_01J9Z4N2?cursor=0&max_chunks=32
```

```json
{ "v":"px1","ok":true, ...,
  "body": {
    "state":"exited",              // queued|running|waiting_approval|exited|cancelled|failed
    "chunks":[ {"seq":0,"stream":"stdout","data":"Name   Count\n"},
               {"seq":1,"stream":"stderr","data":""},
               {"seq":2,"stream":"stdout","data":"src       42\n"} ],
    "next_cursor":3,
    "truncated": false,
    "exit": { "code":0, "duration_ms":34 },
    "poll_after_ms": null
  } }
```

Design points:

- **Bounded ring buffer** per job: 1 MiB or 20 000 chunks by default (`tools.max_output_bytes`). On
  overflow, the oldest chunks are dropped and `truncated_before: <seq>` appears in the response, so the
  client knows there's a hole rather than silently losing data. `truncated: true` means "more was produced
  after this point than fit" — EA6 in the red team (§13.5) checks the agent can't be fooled into thinking
  output was complete.
- **Cursor is a sequence number, not a byte offset.** Monotonic per job, so out-of-order or duplicated
  polls are harmless and idempotent. Polling is therefore safe to retry.
- **`poll_after_ms` is server-chosen** (250 → 500 → 1000 → 2000, capped) so a misbehaving client can't
  burn the in-flight budget. Clients must honour it; ignoring it earns `429` and then a strike.
- **Sync short-circuit:** if a tool declares `est_ms < 250` and `mode:"auto"`, the call returns the result
  inline (`"mode":"sync"`) with the same chunk shape. One round trip for the common case (`fs.stat`,
  `sys.info`), jobs for everything else.
- **Idempotency:** `idempotency_key` is cached for 10 minutes (1 000 entries). A replayed key returns the
  original job instead of running again — so a client that retried after a 200-in-flight `429` or a tunnel
  blip never double-executes a write. EA7 tests this.
- **Approval stall:** if a call requires human approval, `state:"waiting_approval"` with
  `approval_ttl_ms`. Default TTL 60 s, then it becomes `denied.by_user`/`policy.timeout` and the tool never
  runs. There is no HTTP path to approve (T-10).

### 5.6 Versioning

`v` is a string `px1`. Additive optional fields are allowed inside `px1`; anything else bumps to `px2` with a
90-day dual-serve window. Unknown request fields are **rejected**, not ignored (`"unknown_field"` errors
catch client bugs and downgrade attacks early); unknown *response* fields must be ignored by clients.
`POST /v1/pair` with an unsupported `v` returns `px1.proto.version_unsupported` plus the server's supported
list — the one endpoint allowed to be helpful, because it's the bootstrap.

---

## 06. Session and authentication

### 6.1 Two credentials, two jobs

| Credential | Entropy | Lifetime | Travels over the wire? | Purpose |
|---|---|---|---|---|
| **Pairing code** | 60 bits (12 chars, Crockford base32, `XXXX-XXXX-XXXX`, ambiguity-free alphabet) | ≤ 5 min, single window | Yes, once, in a header | Proves the human handed it over physically |
| **Agent keypair** (Ed25519) | 256-bit private key, generated **on the agent side** | Session-scoped, ≤ 8 h | **Never.** Only signatures and the public key | Authenticates every request |

The private key being generated and held by the agent, never transmitted, is deliberate: at no point does
the host hold a reusable credential for the agent, and no host compromise grants impersonation
([ADR-005](adr.md)).

### 6.2 Why the pairing code is 60 bits and not 8 characters

The URL is public (T-6), so `/v1/pair` is a reachable, unauthenticated oracle. Budget: 5 attempts per IP per
window, 30 s ladder lockout, one pending request globally, 5-minute pairing window. An attacker with 1 000
IPs gets ~5 000 guesses in 5 minutes ≈ 2^-47. Never going to hit 2^60. The code is also displayed in the
TUI as a QR-capable invite so human transcription is not the bottleneck.

**Copy Invite** produces a single paste-able blob:

```
px1://invite?url=https://quiet-marble-otter.trycloudflare.com&code=7F2Q9WKR3M4X&exp=2026-12-10T14:27:00Z
```

No secret beyond the (short-lived, single-use) code, and the code is dead the moment the first agent is
admitted.

### 6.3 Request signing (`px1 sig`)

Canonical string (LF-separated, no trailing newline), everything ASCII and unambiguous:

```
pxsig-v1
<METHOD uppercase>
<PATH without query>
<sha256 hex of raw body bytes; empty-string hash for no body>
<unix seconds, decimal>
<nonce: 22 chars base64url, 128 bits from CSPRNG>
<session_id>
```

`X-Px-Sig: <base64url Ed25519 signature of that string>`

Headers: `X-Px-Agent: agt_...`, `X-Px-Ts`, `X-Px-Nonce`, `X-Px-Sig: px1:<b64>`, `X-Px-Session: ses_...`.

Verification order (cheap → expensive, T-11): presence and shape of headers → `session_id` equals current →
`|now - ts| ≤ 30 s` → nonce unseen → signature valid (constant-time) → then JSON parse → then policy.

**Why the query string is excluded but the path is included:** query params are the classic place tokens leak
into logs; we forbid them for auth and fold job-specific params (`cursor`) into the *response* contract
instead. Body hash covers all mutation.

**Replay protection:** a per-session nonce set of the last 8 192 nonces with a 120 s TTL (a wheel of 2 s
buckets, `blake3` of nonce as key), which comfortably covers the 30 s skew window at any realistic rate.
Duplicate nonce → `px1.auth.replayed`, no distinction from a bad signature in the response body.

### 6.4 Constant-time and no-oracle discipline

- All byte comparisons of secrets/signatures via `subtle::ConstantTimeEq`.
- On a bad signature we still run a **dummy verification** against a fixed public key so the failure path
  costs the same as success (defeats a remote timing oracle on "is this agent id real").
- One error code (`px1.auth.bad_signature`) for: unknown agent, wrong session, bad signature, replayed
  nonce, clock skew. The audit log knows which; the caller never does.
- `401` responses have a fixed body and no `WWW-Authenticate` detail.

### 6.5 Session identity and the tunnel-URL binding

```
boot_nonce  = 128-bit CSPRNG, generated once per process start, never persisted
session_id  = "ses_" + base32(blake3(boot_nonce ‖ tunnel_hostname ‖ boot_epoch))[..20]
```

`session_id` is embedded in every signature (§6.3) and returned by `/v1/session`. When the tunnel hostname
changes — cloudflared restart, crash, config edit — the session id changes, so **every signature minted for
the old URL stops verifying**. Practically:

1. A credential captured from a dead tunnel cannot be replayed against a new one (fresh URL = fresh random
   subdomain, but assume the attacker learns it).
2. A user gets a second, structural confirmation that a "reconnect" is real: the TUI shows a *new* session
   id and requires a *new* pairing unless the human explicitly clicks **Rebind existing agent**.
3. Old-session signatures are recorded as `session.rebind_rejected` in the audit log — a signature storm
   after a hostname change is a loud signal that somebody else has a key.

**Important honesty about this design:** binding to the URL is a *staleness and rotation* control, **not** a
secrecy control. The URL is public (T-6); anyone can compute nothing useful from it because `boot_nonce` and
the private key are secret. Where the user's original instinct — "the token is tied to the URL" — is
*slightly* wrong is thinking the URL provides security. It doesn't. The security comes from (a) 60-bit
single-use pairing + human admission, and (b) unforgeable per-request signatures. The URL binding is defense
number three, and it's cheap, so we keep it.

### 6.6 Session lifetime

| Control | Default | Notes |
|---|---|---|
| Session TTL | 8 h hard | Then `REVOKED`; agent must re-pair |
| Idle timeout | 30 min no calls | Pauses the session (tunnel stays, requests get `403`), resumable from TUI |
| Op budget | 5 000 tool calls | Rolling; shown as a gauge; exhaust ⇒ pause, never silent |
| Per-tool budget | e.g. 500 `fs.write` | Configurable per scope; stops runaway loops |
| Rotation | `R` in TUI / automatic on tunnel change | New keypair required on next pair |
| Panic | `Esc Esc` | Immediate revoke + pause + tunnel kill (configurable) in < 50 ms |

### 6.7 Credential hygiene on the agent side (documented, and partly enforced)

We cannot control the agent, but we can shrink the blast radius and tell the truth in the docs:

- Sessions expire; rotation is one click; the key is per-session, never reusable.
- Documented guidance: the agent should keep the private key in process memory / env var, **never** paste it
  into a chat message, and prefer `px` helper over hand-rolled `curl`.
- If a session is suspected leaked: `X` in the TUI kills tunnel + session + rotates the pairing code, and
  because the hostname changes, the leaked URL is dead too.
- The audit log records the `client_hint` and `agent_version`, so "which agent used this key" is answerable.

---

## 07. Permissions

### 7.1 Model

Capabilities are coarse verbs (`fs.read`, `exec.pwsh`, …); **scopes** are parameterized grants attached to a
session at admission time. Policy is evaluated as: `capability ∧ scope ∧ jail ∧ budget ∧ approval-rule`.

```yaml
# permissions.yaml (abridged — full schema in spec/schemas/)
version: 1
defaults:
  # What an agent gets if the human clicks "Admit" with no edits. Least privilege.
  grant: [sys.info, fs.list, fs.read]
  deny_always: [reg.write, svc.control, net.dial, cred.*, screen.capture, proc.elevate]
scopes:
  fs.read:
    allow: ["%USERPROFILE%/src/**", "%USERPROFILE%/Documents/**"]
    deny:  ["**/.ssh/**", "**/.env", "**/AppData/Local/Google/**", "**/*.pfx", "**/*.kdbx"]
  fs.write:
    allow: ["%USERPROFILE%/src/**"]
    deny:  ["**/.git/hooks/**", "**/.git/config"]
  exec.pwsh:
    allow_commands: []            # empty = allow any, subject to approval rules
    deny_patterns: ["Remove-Item * -Recurse -Force /", "*-EncodedCommand*", "Invoke-WebRequest *|*"]
    approval: always_for_destructive
approval:
  require_for: ["fs.delete", "fs.write_outside_allow", "exec.pwsh_matches_deny",
                "proc.kill", "net.dial", "tool.custom_first_run"]
  timeout_s: 60
  on_timeout: deny
budgets:
  ops_per_session: 5000
  fs_write: 500
  exec_seconds_total: 3600
  egress_bytes: 67108864
```

### 7.2 Evaluation order (pure function, exhaustively tested)

```
1. capability granted to session?           no → policy.cap_denied
2. tool exists and is enabled?              no → tool.not_found
3. args validate against tool schema?       no → policy.bad_args
4. jail check on every path-ish arg         no → policy.path_denied (with the failing component)
5. deny patterns (always-win)               match → policy.denied (no approval can override)
6. approval rule                            yes → waiting_approval (TUI)
7. budget available?                        no → policy.budget_exceeded
8. execute, charge budget, audit
```

Rules 1–7 are pure, take an immutable `PolicySnapshot`, and have no I/O — which is why property tests can
throw millions of adversarial paths at them (§13.2).

### 7.3 Deny always wins

`deny` entries are evaluated after `allow` and unconditionally beat it. There is no "force" flag, no
"elevated agent", no config that disables a `deny_always` cap without editing the file — and editing the file
is watched, diffed into the audit log, and reflected in the TUI with a warning badge for the rest of the
session.

### 7.4 The path jail (the highest-risk component)

On Windows, `path.starts_with(root)` is **not** a security boundary. Junctions, symlinks, 8.3 aliases,
`..` after normalization, case-insensitivity, alternate data streams (`file.txt:hidden`), reserved device
names (`CON`, `NUL`, `COM1`), trailing dots/spaces, UNC/`\\?\` prefixes, and Unicode confusables all break
naive checks. The jail therefore:

1. Expands and normalizes with `GetFullPathNameW` semantics, rejecting any `..` component outright after
   resolution.
2. **Rejects** ADS syntax (any `:` after the drive prefix) unless the tool explicitly opts in.
3. **Rejects** reserved device names in any component (case-insensitively, with and without extension).
4. Opens the target and resolves the **final path from the handle**
   (`GetFinalPathNameByHandleW`) — this is the only way to defeat junction/reparse traversal and TOCTOU.
5. Verifies the resolved final path is under the resolved root, comparing case-folded and
   `\\?\`-stripped, component-wise (not string prefix: `C:\src\..evil` is not under `C:\src`).
6. Verifies the volume and file ID for write operations, re-checked after open, before write.
7. Writes use `FILE_FLAG_OPEN_REPARSE_POINT` when replacing, and temp-file + `MoveFileExW` atomic replace
   for content writes so a symlink swap mid-write cannot redirect us.
8. Symlinks/junctions *inside* allowed roots are followed only if `policy.follow_links: true` (default
   false), and if followed, the final path is re-jailed — a link can only narrow, never widen.

This module is the one place with `unsafe` Win32 calls, is Miri-exempt but **fuzz + property tested to
death** (§13.3–13.4) and has a dedicated reviewer checklist in `CONTRIBUTING.md`.

---

## 08. Tools

### 8.1 Built-in surface (as built, 1.5.0)

This table is the wire as it exists, not as it was planned. The original v1 list is kept at the end of the section as
the map of what is still missing, because a specification that quietly forgets half its surface is how a product ends
up with an agent calling endpoints that answer 404.

| Endpoint | Caps | What it does |
|---|---|---|
| `POST /px1/fs/list` | read | names in a folder inside the workspace |
| `POST /px1/fs/read` | read | bytes as text, or base64 when the file is not text |
| `POST /px1/fs/search` | read | find a needle in the folder or one part of it: file, line number and text, with the limits in the answer |
| `POST /px1/fs/move` | write | rename one file, refusing an existing destination |
| `GET /px1/env` | env | the names `env.get` will answer for |
| `POST /px1/env/get` | env | one of those names, and never a name that says it is a secret |
| `POST /px1/fs/stat` | read | size and kind, without pulling the file through the session |
| `POST /px1/fs/write` | write | replace a file whole, in one step |
| `POST /px1/fs/edit` | write | replace one piece of text, refusing unless it appears exactly as often as asked |
| `POST /px1/fs/mkdir` | write | make a folder, and any folders above it |
| `POST /px1/fs/delete` | delete | delete one file. There is no undo behind it |
| `GET /px1/sys/info` | — | OS, architecture, core count, and the machine's own name. No account name, no paths |
| `GET /px1/self` | — | session id, state, budget left, every capability's decision, the built-in catalogue, the custom tools |
| `GET /px1/tools` | — | the custom tools that are running |
| `POST /px1/tools/call` | per tool, by the tool's name | run one command of one approved tool |

`fs.edit` is the one worth reading twice. It takes `path`, `find`, `replace` and an optional `count`, and it refuses in
both directions: text that is not there changes nothing, and text that appears four times when one was asked for
changes nothing and says how many times it was found. An agent that meant one place and hit four is the exact failure
this endpoint exists to prevent, and the refusal is a 409 with `px1.fs.no_single_match` so the agent can fix itself.

`fs.search` is the one the notes asked for by name. Every agent that wants to find a line reaches for `grep`, and on
Windows that means PowerShell, which is a shell this app does not want to open. So the search is a tool: it walks the
folder through the same folder line as every read (an ignored path is not searched, a lent folder is, read-only), reads
each file through the guarded handle rather than by path, skips anything over 1 MiB or containing a zero byte, and comes
back with `path`, `line` and `text`. The limits are in the answer rather than hidden in a truncation: at most 400 files
looked at, 100 hits, 24 folders deep, and `stopped_early: true` says the search ran out of room rather than out of
matches. A needle of nothing but spaces is refused with `px1.search.empty`, because matching the empty string would
return the folder.

`GET /px1/self` is how an agent finds out what it can do instead of guessing. It is also the same catalogue the
window's Tools tab draws, from one list in `crates/core/src/caps.rs`, so the screen and the wire cannot disagree.

### 8.2b Folders lent from outside the workspace — **removed in 1.9.0**

Lending existed from 1.4.0 to 1.8.9 and is gone. It was the one way a path outside the workspace was ever reachable:
`proxtrace lend PATH [ASNAME]`, a `lend` policy row, an `@name` prefix in the jail, a read-only rule for every write
into one, and a list of names in `/px1/self`. The owner asked for it to be removed completely (*"remove the lend feature
completely"*), and the reason it is right is that nothing else in the protocol reaches outside the folder — so with
lending gone, *"one folder, and nowhere else"* is true with no qualification and no second code path.

What happened to each piece:

| where | what |
|---|---|
| `Cap::Lend` | gone. The capability list is `read`, `write`, `delete`, `env` on the tab (four rows since 1.10.0, when `delete_tree` folded into `delete`), and the row it used to drive is not drawn. |
| `crates/app/src/lend.rs` | deleted: the parser, `--lend NAME=PATH`, `proxtrace lend`, `proxtrace unlend`, and their refusals. |
| `Jail` | `Lent`, `set_lent`, `lent()`, `@name` addressing, `is_lent`, `LentReadOnly`, and the second root in the real-path check are all gone. A leading `@` is an ordinary character again. |
| `/px1/self` | the `lent` list is gone, and the key with it: an agent that read an always-empty field would be reading a promise the jail no longer keeps. |
| the policy file | a `policy.json` that says `lend` or lists folders still **loads**. The key is dropped, the file is rewritten without it, and one sentence says so — on the Policy tab and on the command line. |
| the command line | `proxtrace lend`, `proxtrace unlend` and `--lend` all refuse and exit non-zero: *"lending was removed in 1.9.0: nothing is lent, and nothing outside the folder is reachable. open the folder you want an agent to work in as the workspace instead"*. Silence would leave somebody believing a folder had been handed over. |

What it costs: somebody who was lending a `Downloads` folder has no replacement, and that work now means opening that
folder as the workspace instead. That is the whole of the replacement, and it is a real one: the jail, the ignore list
and the record all apply to whichever folder was opened.

### 8.2c The keys, and a change of key (added in 1.4.0)

Two keys, and the split is the point: a **release key** signs a manifest, a **root key** would sign a new release key.
One key that can both sign releases and bless its successor is one key, and a build machine with it on disk could mint
its own replacement.

Key continuity is the rule the notes called the highest value forty lines in the updater. The fingerprint of the key
that signed the last accepted update is pinned in `%APPDATA%\Proxtrace\keys.json`, not in the workspace. An update
signed by any other key is refused **before the version is compared**, with both fingerprints named:

> this update is signed by a different key (9C11 0022 rather than 4F2C 9AB1). accept it only if you checked the new one
> on the project's own channel, then run proxtrace key trust 9C11 0022 --yes

`proxtrace key` prints the release key, the root key (none in this build), what this machine last accepted and the
history of every fingerprint it has ever accepted. `key trust ... --yes` is the only way through, it needs the
fingerprint typed, and it writes a line to the record. A change of key is never something that happens to a person.

### 8.2d One sound, for one event (added in 1.4.0)

An agent asking to pair is the only event worth interrupting somebody for, because nothing happens until a human
answers. So: `MessageBeep(MB_ICONWARNING)`, and only when `GetLastInputInfo` says the machine has been quiet for ninety
seconds — a beep at somebody already typing into the window is noise. On a system that will not say how long it has been
quiet (a service, a headless session) nothing is played, because an unknown has never been a reason to make a noise. The
window also writes down what happened, so a person who could not hear it can still see it. There is no toast, no tray
icon and no notification centre: each of those is a thing to configure and then be annoyed by.

### 8.2e A rename, and no undo behind it (added in 1.5.0, cut down in 1.8.4)

`fs.move` takes `from` and `to`, admits both as writes, and refuses when the destination exists (`px1.fs.exists`).
Moving onto a file is not a rename, and choosing which of the two to keep is not this program's decision.

Until 1.8.4 the journal held a `moved` entry for it — the old name, the size and a hash — and one undo put the file back
under its old name. That whole surface is gone; see 8.2g for why, and for what replaced it (nothing: a rename is a
rename, and the record is what says it happened).

### 8.2f The machine's settings, from a fixed list (added in 1.5.0)

`env.get` answers for twelve names (`PATH`, `PATHEXT`, `COMSPEC`, `SYSTEMROOT`, `SYSTEMDRIVE`, `WINDIR`, `TEMP`, `TMP`,
`PROCESSOR_ARCHITECTURE`, `NUMBER_OF_PROCESSORS`, `OS`, `LANG`) and nothing else. Three rules, in this order:

1. A name that contains `token`, `secret`, `password`, `passwd`, `credential`, `apikey`, `api_key`, `auth`, `session`,
   `cookie`, `private` or `key` is refused with `px1.env.secret_name` — *before* the list is consulted, so a name that
   crept onto the list is still refused, and so the answer is about the name rather than about the list.
2. A name that is not on the list is refused with `px1.env.not_allowed`, and the refusal lists what may be asked for.
   An agent that knows the list does not have to guess.
3. An allowed name this machine does not have is `px1.env.not_set`, because empty and absent are different answers.

The value is never written to the record. The audit line says which name was asked for, whether it was answered, and how
many bytes came back. `env` is its own policy row, off by default: a person who opened a folder has not thereby said an
agent may look at the machine.

Deliberately absent from the list: `USERPROFILE`, `APPDATA` and `LOCALAPPDATA` (every value carries a person's name),
and anything about proxies, which is one way to learn where an organisation's network goes.

**Not built, and named here so nobody assumes otherwise:** `fs.watch`, `proc.list`, `proc.kill`, `clip.read`/`clip.write`,
`net.dial`, `screen.capture`, `reg.read`/`reg.write`, `exec.pwsh`, `exec.cmd`, and the `tool.self` name (that role is
`GET /px1/self`). None of these answer; a call to one is a 404 after the gate. Why each one is out rather than merely
missing is in `notes/DECISION-RECORD.md` D-119.

### 8.2g What a tool may spend, and for how long (added in 1.6.0)

Two questions, one answer each: how much of the machine a tool may take, and how long one call may take. Both used to
be defaults nobody set — every spawn passed `JobLimits::default()`, which is permissive, so the numbers existed in the
code and were never enforced. They are enforced now.

**Limits belong to the machine**, in `settings.yaml`, because an agent working in three folders at once is still one
computer's memory, and a ceiling that a folder could raise is not a ceiling:

| Setting | Default | What it stops |
|---|---|---|
| `memory_mb` | 1024 | one process holding the machine |
| `job_memory_mb` | 2048 | a tool forking its way around the first number |
| `cpu_percent` | 50 | a tool with a busy loop making the window stop answering |
| `processes` | 32 | a tool and its own workers, and no more |
| `seconds` | 30 | a call that never comes back, enforced by the app because a job object has no wall clock |

The system is told the first three and the process count when the job object is made, so they hold even if nobody is
watching the screen. The deadline is the app's, and it is the same number the Tools tab shows. Every spawn site uses
them: tools started by a session, tools started to be described, tools started to be approved, tools started from
`proxtrace tool` on the command line, and the tunnel helper itself. There is no path through this program that starts a
child without them. `proxtrace settings` sets each one and prints the whole line; `limits` in a settings file is
refused if the total is below the per process ceiling, if the share is not between one and a hundred, or if the process
limit or the time limit is zero — and an import that would *widen* a limit is listed as less safe rather than applied
quietly.

The Tools tab carries one line for all of it: `Limits: 1 GiB a process, 2 GiB altogether, 50% of the processor, 32
processes, 30 s`. A ceiling nobody can see is a ceiling nobody can argue with.

**A call's deadline is the tool's own**, from `timeout_ms` in its manifest: ten seconds if it says nothing, and never
more than sixty whatever it asks for. Above the ceiling it is brought down to the ceiling rather than refused, because
a manifest that asks for an hour is usually a guess about a slow machine and a tool that would otherwise work should not
be taken off the list. Zero is refused: a call with no time at all is not a call. `proxtrace tool --call` uses the
manifest's deadline and clamps `--timeout` to the same sixty, so the command line is not a way to leave a program
running for an hour.

**One sound switch.** `sound` on the machine, on by default, on the settings tab as `S`, and in `proxtrace settings
--sound on|off`. When it is off, an agent asking to pair still writes the code on the screen and in the record, and the
line says the sound is off rather than pretending to have made one. The finer notification tiers of D-52 remain
unbuilt; this is one switch, and it is named as one switch.

### 8.2k A question must not stop the program (added in 1.8.1)

Found the same day, from the other side of the tunnel. A write was held waiting for a person, and the person found
that **the window had frozen**: the frame read the record through the server's lock, the held request was holding
that lock, and so the drawing stopped — and with it the key that would have answered the question. The app was locked
out for the full two minutes with its own question on screen.

A second request from the agent got a 502 from the tunnel for the same reason: the accept loop served one connection
at a time, and the held one had the loop.

Two rules come out of it, and both are now structural rather than remembered:

**The window draws from its own handle on the kernel.** It never asks the server what is happening, because the server
is the part that can be busy. The agent's name, which used to come from the pairing room, is kept by the window from
the notice that announced it.

**A request is three steps, and the lock is held in the first and the last only.** `precheck` parses, checks the
version and verifies the signature; then the permission question is asked with no lock held; then `answer` does the
work. One connection is one thread, so a question costs a thread and a connection rather than the whole program.

A held question is still a request that has not been answered — `fs.list` and `hello` come back in about 120 ms while
a write waits, which is the number to keep in mind: the wait belongs to the thing that was asked about.

### 8.2y One folder, and nowhere else (1.9.0)

Lending is removed. There is no `--lend`, no `proxtrace lend`, no `proxtrace unlend`, no `lend` policy row, no `@name`
prefix, no second root in the jail and no `lent` key on `/px1/self`. §8.2b is the full record of what went and what it
costs; this section is the promise it leaves behind, because it is the shortest true statement of what this program is:

> **One folder, and nothing outside it, with no exceptions and no second code path.**

Every guarantee in this document — the jail's real-path check, the ignore list, the policy, the record — was written for
one root. Until 1.9.0 each of them had a second case for a lent folder. They do not now, and the tests that describe
them are shorter.

Two migration promises, because removing a feature is not the same as deleting its code:

- A `policy.json` that says `lend`, or lists folders, **loads**. The key is dropped, the file is rewritten without it, and
  one sentence says why — on the Policy tab and on the command line. An import from another machine does the same and
  says so in `kept_mine`.
- `--lend`, `proxtrace lend` and `proxtrace unlend` **refuse out loud** and exit non-zero: *"lending was removed in
  1.9.0: nothing is lent, and nothing outside the folder is reachable. open the folder you want an agent to work in as
  the workspace instead"*. Silence would leave somebody believing a folder had been handed over.

### 8.2z One delete, one page per section (1.10.0)

**`fs.rmdir` and `fs.delete_tree` are gone; `fs.delete` does both.** 1.8.9 gave folders two tools of their own and left
`fs.delete` refusing a folder with a sentence pointing at them — three tools for one intention. The ceremony now grows
with the **target** rather than the tool (§8.2x keeps its reasoning; this is the shape):

| target | what `POST /px1/fs/delete` does |
|---|---|
| a file | one `delete.intent` line, then the act; the answer is the bytes |
| a folder **with** `"expect": 7` | the walk counts first; a mismatch is a refusal giving both numbers, nothing deleted |
| a folder **without** `expect` | `px1.fs.expect`, naming the count it found — one more call, not a listing |
| the workspace root | `px1.fs.root`, always |

`expect: 0` removes an empty folder. A count sent for a file is refused (`px1.fs.not_a_folder`) rather than ignored,
because a caller that sends one believes it is looking at a folder. One policy row, `deny` by default, and the **folder
case always asks**: a request carrying `expect` goes to the desk whatever the tool row says, since "with my consent" and
"while I am out" stay different promises. `Cap::DeleteTree` is deleted, `ENFORCED` is four rows, the catalogue ten tools.
**`PROTOCOL` is not bumped** — a withdrawn route answers 404 with a sentence, which is a smaller lie than refusing every
agent over a header it cannot negotiate. A `policy.json` naming `delete_tree` still loads: key dropped, file rewritten,
one sentence, through the `notice` channel 1.9.0 built for `lend`.

**The Policy tab is four pages.** 1.8.6 put all four sections on one page (§8.2s) with a verdict above them to answer
*"what may this agent do"* without scrolling; 1.8.9 deleted the verdict, leaving four headings and four rules between a
person and the row they came to change, while the rail — which names the sections and marks the empty ones — acted as a
table of contents with no pages. Each section is now its own page, drawn through the same `sectioned` shape as Settings:
`heading()` gives the name and the sentence, `[`/`]` change page, the arrows stay inside the page, and each page
remembers the row it was left on.

**`Enter` changes the row under the cursor, on every tab.** Capability rows flip; a path row cycles *read and write →
read only → write only → back*, never through "neither" (that is a row that should not exist, and `x` removes rows); a
tool mode cycles **stricter first** (`auto → ask → deny → auto`) so one press can never make a tool run unasked; a
Settings switch cycles and a Settings fact row says where the thing is acted on. `Tools` is the exception, because `a`
approves a program by hash and that is a ceremony rather than a keystroke.

**The Tools tab draws its cursor the way Session does, on every row.** O-10 lit the cursor and dimmed the rest, which
reads as "disabled" on a list where nine programs work, and the marker required `is_custom()` — so the cursor vanished on
a builtin row, on the one tab where `a` and `x` act on the row under the cursor.

**Two things leave Settings.** The `r` that registered the app in installed apps is gone (`main` calls
`ensure_registered` on every run), and with it the guide line promising `r open the folder this program is in`, which no
key has done for some time. `i` opens the system file dialog instead of asking for a typed path: the picker was already
used for grants and patterns, and a path is the one thing nobody types reliably.

### 8.2zs The tool pack: seven programs, and what each of them may do (2.1.0)

A tool is a separate program, approved once by the hash of its bytes, speaking `pxtool1` one line at a time. The pack
grew from one to seven, and the reason each is its *own* program rather than one binary with subcommands is approval
granularity: approving `edit` must not approve `pwsh`.

| tool | commands | access | authority beyond the folder | why it exists |
|---|---|---|---|---|
| `find` | `grep`, `files` | read | none | search without changing anything (1.x) |
| `edit` | `replace`, `write`, `insert`, `mkdir`, `move`, `copy`, `remove` | write | none | change a file **without replacing what somebody else changed** |
| `run` | `steps`, `test`, `build`, `format`, `lint` | write | runs the project's own code | the argv comes from this source, not from a model |
| `pwsh` | `run`, `version` | write | **everything** | arbitrary PowerShell, and the only tool that can leave the folder |
| `shot` | `screen`, `info` | write | the whole screen | the screen is not part of the folder either |
| `pull` | `file`, `list` | **read** | none | bytes out of the workspace to wherever the agent keeps its work |
| `push` | `file` | write | none | bytes into the workspace, from whatever the agent has been holding |

**The three rules that make the writing tools safe**, and every one of them is a refusal rather than a warning:

1. **`expect` is a compare-and-swap.** `replace`, `write`, `insert` and `push` take the blake3 the file had when it was
   read. If the file changed since, the call is refused (`px1.edit.stale`, `px1.push.stale`). An agent that writes over
   a file it never read is an agent deleting work while saying it updated it.
2. **Ambiguity is refused.** `replace` with text that appears twice is `px1.edit.ambiguous` unless `all: true`, because
   "replace `}`" is how the wrong brace gets replaced.
3. **One level of damage per tool.** `remove` refuses a folder with anything in it — deleting a tree stays the app's
   decision, with the app's own question. `move` and `push` refuse to land on something that exists unless a person
   said `overwrite`.

**`run` is not a shell, and the difference is the argv.** The model asks for `test`, `build`, `format` or `lint`; the
program and its arguments come out of a table in `px-run`'s source, chosen by what kind of project is in the folder
(`Cargo.toml`, `package.json`, `pyproject.toml`/`setup.py`/`pytest.ini`, `go.mod`). There is no argument an agent can
pass that becomes part of the command line. It is still exec in the way that matters — a test suite runs the project's
code — so it takes `write` access and it asks.

**`pwsh` is the honest exception.** Arbitrary code, with the person's rights, able to leave the folder. Four things
make it usable rather than a hole: the manifest says so in one line, the call stops at the window by default, the
question names the command (`run pwsh: Remove-Item -Recurse -Force ./src`) rather than the word "pwsh", and since
2.2.0 the agent has to say what that command does before anybody is asked (§8.2zzb). The environment
is whitelisted, because `$env:AWS_SECRET_ACCESS_KEY` is not part of a workspace. Its `cwd` is still admitted through the
folder line, and a `cwd` outside is refused — the one part of the promise a shell can still be held to.

**`pull` and `push` are two programs because access is per tool.** A pull only reads and belongs in a read-only session;
a push writes. One program with both commands would have had to declare `write` and take a read session's reads with
it. Direction, stated once so nobody has to guess: **`pull` reads the machine's workspace and returns bytes to the
agent; `push` writes bytes the agent is holding into the machine's workspace.** Pull pages by `offset` and
`max-bytes` and returns `next_offset`, so a 40 MB log is several calls rather than one hung one, and it returns base64
for anything that is not text because the agent is going to write those bytes back somewhere.

**A 240 second call.** The manifest ceiling moved from 60 s to 300 s, and `run` asks for 240: a test suite is a call that
takes minutes, and the old ceiling made the limit the answer rather than the suite.

### 8.2zu An update is a signed sentence, and then a file (2.0.0)

**There is a release key.** Its public half is compiled in (`trust::RELEASE_KEY`, fingerprint `04A9 0356`, shown on
Settings › Trust and tools and by `proxtrace key`). Its private half is not in this source, is not in CI, and is not
reachable from the workflow: CI builds bytes, and a person holding the key signs afterwards.

**Two domains.** A helper pin signs `proxtrace-tunnel-v1\n<version>\n<blake3>`; a program manifest signs
`proxtrace-update-v1\n<version>\n<blake3>`. Same key, same shape, different first line — so a signature over
Cloudflare's release can never be read as an update to Proxtrace. A test signs one and requires the other be refused.

**Five checks in this order, and any of them ends it:**

| # | check | what it stops |
|---|---|---|
| 1 | the manifest's signature, against every key this build carries | a manifest nobody we trust signed |
| 2 | the manifest's version equals the version of the release it was published in | a signed sentence about an old program, served in a new slot |
| 3 | the downloaded file's blake3 equals the hash the manifest names | a substituted file |
| 4 | the published sha256, when the release has one | a broken mirror or a rewritten answer |
| 5 | key continuity: the signing key against the fingerprint this machine pinned | a different publisher |

Only then is the running program moved aside. The fingerprint is written down *after* the swap, so a half-finished
update never convinces the machine it has seen a key it never ran. A machine with no pin takes the first key it sees
(`Continuity::First`); a different one is refused with both fingerprints and `proxtrace key trust <new> --yes`.

**A release with no manifest still installs**, and the program says exactly what was checked — the transport and the
hash GitHub holds — rather than leaving the stronger claim implied. That is every release before 2.0.0.

**Signing is a tool, not a command:** `cargo run --release --example sign_manifest -- --exe … --version … --key …`.
It verifies its own output the way the app will and refuses to print a manifest whose key is not the one a release
build carries. A program that can sign its own updates no longer has to check anybody else's, which is why this is not
a subcommand.

**The root key is still `None`** (O-26): turning this off would mean a key change accepted by a person typing a
fingerprint, and the rotation it would take is written up rather than implied.

### 8.2zv A wait is a place, and the update asks a smaller question (1.12.0)

**Two waits get a bar.** 55 MB of tunnel helper, and the program itself. Both were a sentence on the line above the keys,
which is the line a keystroke lands on and the line that ages out after six seconds. They are drawn in a slot of their
own now (`View.busy`, `rows - 2`), with the held request outranking them, and they do not age.

`cells::bar(got, total, width)` draws full blocks, a half block at the moving edge, and a percentage — **or, when the
server did not promise a size, bytes and no percentage at all**, because `41%` of an unknown whole is invented.
`cells::humans` gives `512 B`, `1.5 KB`, `55 MB`.

| where | what it says |
|---|---|
| launcher, `h` | `fetching Cloudflare's release for this platform  ███████░░░░  62%  34 MB of 55 MB` |
| window, `h` on Settings | the same, on the line above the keys |
| launcher, `u` then `y` | `downloading 1.12.0  ███████░░  62%  1.1 MB of 1.8 MB` |

**The update no longer freezes the window.** `Upkeep::start_install` downloads on a thread — curl to a `.part` file that
the window watches grow, via `source::read_reporting`, whose `promised_length` supplies the denominator. A stalled
download is a bar that stops, which is a different thing from a program that has hung.

**After the swap the panel asks the smaller question:** *`y` closes this window and opens it; any other key keeps
working and it starts next time*. `y` starts the new program at the same path and ends the window, so two windows are
never open on one session. A launch that fails does not close the window that still works.

**And one line goes away:** the end of a sectioned list no longer says *"no section that way"* (`[` / `]` at the first
or last page). The rail already shows four sections with the last one lit. O-20's rule — a no-op speaks, because silence
is indistinguishable from a dead key — is sharpened rather than broken: **a no-op speaks when the frame is identical
afterwards**, and here the rail is the answer.

**The `.migrated` copies from the YAML migration are deleted** by the first read that finds a YAML that parses: one
release later, as the decision record promised.

### 8.2zx The note names codes the program sends (1.11.0)

The handoff note — the paragraph a person hands an agent — promised that a refused path answers `px1.jail.escape`. No
such code exists: `jail::RefusalKind` has twelve, and the one an escape attempt produces is `px1.jail.parent_escape`. The
constant the sentence had been written against, `wire::codes::JAIL_REFUSED = "px1.jail"`, was never sent by anything
either, and is gone.

The note now names `px1.jail.parent_escape` and says that a refused path names its reason. `RefusalKind::ALL` is the one
home for the list, and `every_code_the_note_names_is_one_the_program_sends` parses every `px1.` token out of the
generated note and fails unless the build can send it — and unless the note names at least three codes at all.

### 8.2zy Everything a person edits is YAML (1.11.0)

**Four files change format, and the record does not.** `settings.yaml`, `opened.yaml`, `workspaces/<hash16>/policy.yaml`
and `workspaces/<hash16>/paired.yaml`. The record (`audit/<hash16>/session.jsonl`) stays JSON, one object per line,
because it is an append-only chain and YAML has no such thing as a line: one entry may span fifty, and a crash
mid-write would leave something indistinguishable from a valid entry.

**The crate is `serde_norway`**, a maintained continuation of the archived `serde_yaml` API rather than a rename of it.
This program's dependency list is a supply-chain decision, and the alternatives were `serde_yml` (provenance publicly
questioned) and `yaml-rust2` (a parser without the serde layer).

**A file that is already there is read, converted, and kept.** In order:

| the file on disk | what happens |
|---|---|
| `settings.yaml` | read; nothing else is looked at |
| only `settings.json` | read as JSON, written as YAML at load time, old file **renamed** `settings.json.migrated` |
| neither | defaults, as before |

The rename is deliberate. A `settings.json` left beside a live `settings.yaml` looks friendlier and is a trap: it is
inert, so a person edits it, watches nothing happen, and concludes the program is broken. `.migrated` cannot be mistaken
for live, and nothing is thrown away. **1.12.0 deletes it**, as promised when the format changed: the first read that
finds a YAML that parses removes the `.migrated` copy beside it, one release after the conversion arrived.

The conversion is said **once**: one line on stdout (`config: settings.json was read and written as settings.yaml; the
old file is kept as settings.json.migrated`) and one entry in the record, `config.migrated`, written through the chain
before anything is served so the record still verifies.

**Exports are YAML too**, with a two-line comment at the top saying what the file is — a comment survives being pasted
into a chat, which is the point. The importer accepts YAML **and** JSON: every export written before 1.11.0 is JSON and
a file somebody saved last year still has to import. YAML is tried first because these documents are a subset of it, so
the JSON branch is only reached by a file that is neither.

**What deliberately does not change:** `keys.json`, `tools.json` and `helper/installed.json` are bookkeeping rather than
configuration — nothing a person edits, nothing in the export, and every one of them is read by a program that cannot
say a sentence about a parse error. Tool manifests are not files at all: a tool describes itself over the wire when it
starts (`describe`), so there is no `tools/*.json` on disk to convert.

### 8.2zz The bottom line says what to type, or why nothing happened (1.11.0)

**Keys are named once.** The Settings body drew a per-section guide under its last row (`p privacy   m motion   s
sound`) one row above a footer that already named the same keys. It is gone; a tab's body draws its rows and stops, and
the footer is the only place a key is spelled out. Facts that are not keys stay where they are — `Limits:` on Tools,
`▾ 5 more lines` on Policy, the session block on Session, the ask line and the typing prompt.

**The line carries two things and only two:** what to type next, and why the last key did nothing. Silence covers the
rest, including every success, because a success is already drawn on the frame: a switch that flipped, a folder read
again, a dialog cancelled, a page turned, a grant that appeared in its list. That voice — the program narrating itself
in complete sentences — is what a reader recognises as generated, and it was costing the keys six seconds a line.

A **no-op still speaks**, since a key whose target is not there leaves the frame identical and silence would be
indistinguishable from a dead key: `not a switch`, `no rows in this section`, `outside this workspace`, `not the word;
nothing deleted`. Fragments, lowercase, no trailing full stop. Eighty-one call sites became sixty-seven, fourteen
removed and the rest shortened from an average of 66 characters to 42.

### 8.2x A folder can be deleted, and the window stops narrating itself (1.8.9)

**Two folder deletes, and neither rides on `fs.delete`.** `POST /px1/fs/rmdir` with `{"path": "sub/folder"}` removes a
folder that is empty and refuses one that is not, naming the count (*"that folder has things in it: 3 entries"*).
`POST /px1/fs/delete_tree` with `{"path": "sub/folder", "expect": 7}` removes the folder and everything in it, and the
number is the safety: the walk counts first, and a number that does not match is a refusal that gives both figures
(*"you said 7 entries below demo, and there are 9: 6 files and 3 folders. nothing was deleted"*). `expect` counts every
entry below the folder — files and folders, never the folder itself — because a caller that has listed the tree has
both numbers and a rule that needs a second count is a rule that gets half followed.

Three promises decide the shape:

- **Every change is recorded before it happens**, so a tree delete writes one `delete.intent` line per file before that
  file goes, and a `delete_tree.done` line that says how many files, folders and bytes went. One line for the folder
  would be a record that cannot say what was in it, which is the one question the record exists to answer.
- **Nothing is taken back afterwards**, so there is no journal and no undo: `expect` is the whole of the safety. A folder
  that grew between the listing and the call is a refusal, not a surprise.
- **A path that leaves the folder is refused**, so the walk refuses a symlink or junction rather than following it —
  `px1.fs.link_refused`, and nothing is deleted — and every entry is admitted through the jail on its own, which means
  a path a `grant` protects stops the whole act with `px1.policy.denied` naming that path.

The walk is not atomic and does not claim to be. If an entry vanishes while it runs, the act stops, the record says which
entries are gone, and the answer is `px1.fs.tree_partial` with the count it managed. The workspace root is never a
target (`px1.fs.root`), and `fs.delete` on a folder now answers `px1.fs.is_a_folder` — *"that is a folder: 3 entries.
fs.rmdir removes an empty one, and fs.delete_tree removes one with things in it"* — rather than the old *"there is
nothing readable there"*, which was true about the read and misleading about the cause.

`delete_tree` is its own capability row, **denied by default**, and its tool mode is `ask` and cannot be set to `auto`:
`A` on that row refuses and says why. A person can allow the capability — that is their decision — and cannot make it
silent, because "with my consent" and "while I am out" are different promises and the second one is not on offer.

**The window stops saying what it just did.** Nine changes, all one complaint from different angles: the hint line is
the line the next keystroke happens on, and it is for things the frame cannot show.

| where | what changed |
|---|---|
| Session | `Enter` on a line no longer writes a hint, and closing it says nothing either — the detail appearing and leaving is the message. |
| Session | The detail is drawn **under the line it belongs to**, indented, with the rest of the list continuing below it. The heading is now the label alone, because it is no longer far from the row. |
| Launcher | The sentence under the folder list is gone (the key guide already names `o`); an empty list still says it is empty. |
| Launcher | The settings screen no longer explains that its switches are this machine's. |
| Policy | The two-line verdict above the headings is gone. The rows under it are the answer. |
| Policy | `[` and `]` land on `Paths` and `Kept out` even when both are empty: the cursor parks on the section's own empty line, and `policy_row()` is `None` there so no key acts on a row that is not there. |
| Tools | Only the cursor's row is lit; the rest are `DIM`. |
| Tools | `Enter` no longer opens a row. `a` and `x` act on the cursor, which is now visible, which is what makes two keys enough. |
| Tools | The hash moved to `proxtrace tools`, printed in full with the approved hash beside it, and the footer says *"hashes are in proxtrace tools"*. |
| Settings | A switch does not announce itself; the row's own note says what the value means, and the sound keeps its one sentence because it is the one switch that has to prove a noise was made. |
| Settings | A note that does not fit slides under the `motion` switch instead of ending in `…`. The export line is the path. |

### 8.2w Three promises the window did not keep (fixed in 1.8.8)

All three were found by using 1.8.7 rather than by reading it, and all three are the same failure: the window said a
thing and did not do it.

**`Escape` cancels, as every prompt said it did.** Each of the six typing prompts on the Policy tab ends with *"escape to
cancel"* — a grant's path, a kept-out pattern, a fingerprint, an import path, `uninstall`, a refusal note. `Escape` was
not handled at all: `type_key` matched `Interrupt`, `Enter`, `Backspace` and characters, and nothing else. So the one key
the screen named did nothing, and the only way out of a prompt was Control-C, which the screen never mentioned. Fixed in
one arm — `Key::Interrupt | Key::Escape` — and the hint now says *"cancelled. nothing was changed."*

**A line from before this window is a dash, not `0:00`.** The record is per folder and keeps every session in it, so a
window opened now reads what an agent did last night as well. `Tail::elapsed` subtracted the window's start, so every
older act clamped to zero and the whole list read `0:00` — a clock that says those acts happened when the window opened,
which is a thing the record never said. Older acts now show `—`, and the Session header counts them: *"ses_… · 18 lines
from before this window"*, so the dashes mean something.

**The sound says what it decided.** *"I do not think sound or notifying works"* was unanswerable from inside the window,
and both halves of that were the app's fault. A beep is made only when the machine has been quiet for ninety seconds,
and when it is not made, the reason went into the printed record and nowhere on the screen. Two changes: when an agent
asks, the hint now carries the sentence `notice::tell` returns (*"nobody is away, so nothing was said out loud"*), and
turning the sound **on** makes it once, immediately — so a person can find out whether their machine makes the sound at
all, instead of waiting for a situation they cannot arrange.

### 8.2v The check for a newer version happens where the folders are (changed in 1.8.7)

1.8.6 put the update check inside a session: it ran when a folder was opened, and the answer appeared on that folder's
Settings tab. That was the wrong place. The version of the program is a fact about this machine, not about a folder, and
a person who wanted the newer one had to open a workspace — and commit to working in it — to be told there was one.

The check now runs when the list of folders appears, and the answer is one line above the rule on that panel:

```
Which folder should the agent work in?
…
1.8.7 is out. u installs it, and nothing is downloaded until you do.
…
Up Down choose   Enter open   O pick a folder   N new folder   S settings   U update   Q quit
```

`u` asks — *"install 85.0.0? y replaces this program, and any other key leaves it alone"* — and any key that is not `y`
drops the question and leaves the offer standing. Nothing is downloaded, and nothing on disk changes, until that `y`.

What did not change: a debug build never checks (a test suite starts this program dozens of times); being up to date and
being offline are both silence rather than a line, because a prompt that appears when the network is down is a prompt
people learn to dismiss; and the install itself is the same fetch, hash check and swap, with the record written before
the program is replaced.

### 8.2r A line in the session can be opened (added in 1.8.6)

The Session tab is one line per act — `14:22:07 fs.write notes.md 18 bytes` — and that summary was all there was to see.
`Enter` on a line now opens it underneath the list: the path, the size, how many places an edit changed, a tool's
command and arguments, whether it was done or failed. `Enter` again, or `Escape`, closes it.

**Where the detail comes from, and what it is not.** The record keeps a summary, deliberately: a record that kept what
was written would be a second copy of the folder, and a secret pasted into a file would then exist twice. So the
parameters cannot be read back out of the file. They are said once, by the server, at the moment the act happens —
`Notice::Act { kind, facts }` — and held in the window's memory, matched to the line in the record by kind. The pane's
heading says *"as the window remembers it, not the record"*, because a person reading a remembered argument must not
mistake it for evidence.

Three consequences, all intended:

- **An act from before the window opened cannot be opened.** The pane says so in a sentence rather than drawing an
  empty box, which would read as a fault.
- **The facts describe the answer, not the request.** They are taken from the response the agent was given, so the
  window cannot come to disagree with the wire.
- **A refused act has no facts**, because nothing happened, and inventing a pane for it would be inventing an act.
  The refusal is on the record and in the feed, where it always was.

### 8.2s The policy tab is one page (added in 1.8.6)

The tab drew one section at a time. The first section is five rows, so the tab opened to answer *"what may this agent
do"* showed five lines in a body with room for twenty-eight and put the other three quarters of the answer — the paths,
the patterns kept out, the ten tools and their modes — behind a `]` nobody had been told about.

All four sections are drawn now, one under the other, with a heading each and a blank line between. The rail is still
the index and `[` / `]` still jump. Three things came with it:

- **A verdict, first, in words** — *"This agent may read and write here, and nothing else." / "4 of 12 tools run without
  asking, 8 wait for you, 0 are refused."* Built from the rows themselves, so it cannot drift away from the switches
  underneath it.
- **A clause beside every capability**, because `Env` means nothing to somebody opening this tab for the
  first time: *"reads one folder you lent it, and never writes"*.
- **The decision drawn as two positions with the live one bracketed** — `[allow] deny` — rather than a word with a
  colour. Two, not three: a capability row is allow or deny and nothing between. The `A`, `S` and `D` keys belong to
  the tool modes, where all three exist.

On a window too short for the page, whatever does not fit is summarised in one line — *"▾ 5 more lines. ] jumps to the
next group, [ to the one before."* — rather than silently dropped, and the page scrolls to keep the cursor in view.

### 8.2t Everything a person has to hand over, in one paste (added in 1.8.6)

While an agent is at the door, the Session tab draws three lines — address, code, session id — and they are now copied
to the clipboard the moment somebody starts asking, and again if the tunnel address arrives while they are still there
(a clipboard naming a loopback address looks right on screen and is unreachable from anywhere else).

This departs from the rule in `handoff.rs`, where the long note deliberately carries no code because a note with a code
in it can be forwarded. **The departure was decided, not overlooked:** the person at the machine has already decided
which agent they are letting in, and the three lines save them retyping a tunnel address and reading twelve characters
aloud. The long note keeps its own rule.

### 8.2u The folder list says what it is a list of (added in 1.8.6)

The launcher lists the folders this machine has **opened**, which is not the folders that exist. A folder made by hand,
or by `proxtrace init` in a terminal, is not on that list until it is opened once — and a person with two such folders
who sees one concludes the app cannot see them. `o` already opened any folder by picking; nothing on the screen said so.
The line under the list now says both: *"These are the folders this machine has opened. n makes one, o opens any other
by path."*

### 8.2p Four things the window could not do (added in 1.8.5)

Found by watching the owner use 1.8.4 for ten minutes. None of them is a design flaw; all of them are the screen
telling the truth about the state and not the whole truth about the controls.

**The rail was not a line.** Section names of different lengths were drawn with a hairline after each name rather than
a rule at a fixed column, so `The window│`, `Who gets in│` and `This machine│` ended at three different columns and
the rows below the last name had no edge at all. Every row of the rail is now drawn, the name is padded rather than
merely cut, and a test walks the body of the tab and asserts that every row has the rule at the same cell — counted in
cells, not bytes, because the active-section marker is three bytes wide and one cell wide.

**Half the capability rows had no key.** `read` and `write` had `r` and `w`; `delete` and `env` were drawn on
the *What may be done* section and could only be changed from a terminal. `Enter` (or space) now flips the row under the
cursor, whatever it is, and on a row that is not a capability it says which key does apply. That is one key for five
rows instead of two more letters to learn, and it uses the cursor the tab already has.

**Two tools were missing from *Unasked* and nobody had said why.** `env.get` is decided by the `env` capability row;
`sys.info` and `self` change nothing and never ask. The list now ends with a line that says so, and the line is drawn
only while `env.get` really is absent, so a build that adds it does not contradict itself.

**`--ignore` replaced the list it was adding to.** `--grant` adds one grant; `--ignore` set the whole list, so naming a
second pattern silently dropped the first. `--ignore` now adds (and replaces only the identical pattern) and
`--no-ignore PATTERN` takes one away.

### 8.2q The app says when there is a new version (added in 1.8.5)

*Changed in 1.8.7: this happens on the list of folders rather than inside a session — see 8.2v.*

`proxtrace update` existed and nothing else mentioned it. Now, once at startup and in the background, the app asks the
repository for the newest release and compares it with the version it is running. Three outcomes, and only one of them
is visible without looking:

- **newer** — one line on the panel naming the key (`u`), which asks `install 1.8.6? y replaces this program`.
  Nothing is downloaded until that `y`.
- **the same or older** — a line on the Settings tab, and nothing on the screen. Being up to date is not news.
- **a failure** — a line on the Settings tab saying what failed. A machine that is offline is not an emergency, and an
  update prompt that appears when the network is down is a prompt people learn to dismiss.

The swap itself is the one `proxtrace update` already used: fetch the release asset, compare the hash GitHub publishes
beside it, rename the running program aside and write the new bytes. The window then says to close and open it again,
because a replaced file does not replace the process that is already running.

Not in a debug build: `start_update_check` does nothing when `debug_assertions` is on, so a test suite that starts the
program two hundred times does not ask GitHub two hundred times an hour. What the answer *does* — the three outcomes
above — is `Live::took_news`, which takes the answer as an argument and is where the tests point.

### 8.2n One folder cannot reach into another (added in 1.8.4)

The owner opened a second folder while the first was still running and saw the first one bleed into it: the agent's
name in the header, and a feed that was not this folder's. Reading the code found three things kept per *machine* that
should have been per *folder*, and the policy, which was already right:

| what | was | is |
| --- | --- | --- |
| remembered agent | `paired.yaml` | `workspaces/<hash16>/paired.yaml` — and since 2.2.0 a name only, in `last-agent.yaml`; see 8.2zza |
| session record | `audit/session.jsonl` | `audit/<hash16>/session.jsonl` |
| journal | `journal/` | gone |

The pairing one was the serious one. The second folder started **already paired with the agent the first folder
admitted**, which defeats the admission default 1.8.2 was about: an agent that got in once stayed in for every folder
opened afterwards, because the file that says "this agent may come back" did not say which folder it meant. The hash is
the same hash the policy is already named by, so the two now live side by side and neither can be read as the other.

The record one was quieter and just as wrong: two folders appended to one hash chain, so the file interleaved two
chains and a verification of it would report a break — a record that fails to check is worse than no record, because it
teaches the person that the check is noise. `proxtrace forget` now takes `--workspace DIR`; without one it drops every
folder's remembered agent, which is what the old flag-less command meant.

The journal is 8.2o. The test that holds this together is `one_folders_admission_is_not_anothers` in
`crates/app/tests/app.rs`, and it runs the real program twice against two real folders rather than calling into the
crates.

### 8.2o The journal is gone, and what replaced it (added in 1.8.4)

Since 1.4.0 the app kept a journal: a copy of the bytes of every file a write replaced and every file a delete removed,
so that `POST /px1/undo`, the `u` key, the Journal tab and `proxtrace undo` could put the last one back. It is removed
in 1.8.4 — the crate, the endpoint, the key, the tab, the command and the promise — for three reasons, in the order
they were found:

1. **It crossed the folder line.** One journal for the machine, and entries held *the path as it was asked for*, which
   is relative to the folder of the session that asked. An undo in folder B therefore re-admitted folder A's relative
   path through B's jail, and B's jail allowed it: the undo landed on whatever B had at that name. It also always took
   the newest entry, so while A was busy B could not undo its own writes at all.
2. **It was a second copy of the person's data, kept for no one.** The copies outlived the session that made them, in
   a folder the person had to remember to look at and to delete. Every release note that said "your folder is the
   only thing this program touches" had a caveat nobody read.
3. **Nothing depended on it that a permission cannot do better.** `delete` is its own capability and has been `deny`
   by default since 1.5.0, so the protection was never the undo — the undo was a way to make an allowed delete
   reversible after the fact. Taking a permission back is the same decision, made earlier.

What is left is the promise the product was actually built on: **the record is written before the act, and the record
is the whole of it.** `fs.delete` reads the bytes first only so the answer can say how many were lost. The wire no
longer answers `POST /px1/undo` at all — a 404, like any route that does not exist — and `px1.journal.unavailable`,
`px1.undo.nothing`, `KernelError::Journal` and `KernelError::NothingToUndo` are gone with their codes. The catalogue is
twelve tools; the screen has four tabs.

This was decided as a removal rather than as an option. The alternatives were to keep the journal off by default, or to
keep it in memory for the length of a session; both were rejected because a feature that exists and is off is a feature
that is still audited, still documented, still one setting away from a bug, and the bug in question is the one where a
folder reaches into another one.

### 8.2m Nothing is there is an answer (added in 1.8.3)

Found by an agent, over the tunnel, doing the most ordinary thing in the world: it wrote a file, read it back, undid
the write, and read the file again. The last call came back

```json
{"ok": false, "error": {"code": "px1.kernel.platform", "detail": "system error 2"}}
```

with a `500`. Everything about that is wrong for an agent. `500` says the machine broke and the call is worth retrying;
`system error 2` is `ERROR_FILE_NOT_FOUND`, a Windows number leaking through a boundary that exists so numbers like it
do not leak. The fact was simple — the file had been undone, so there was nothing there — and the agent had no way to
learn it.

`KernelError::Missing` is now its own answer: `404 px1.fs.not_found`, with no `detail`, because the code is the whole
sentence. Three changes make it structural rather than a `match` in one place:

- `GuardedError::Missing` is a variant of the platform boundary, and on Windows `ERROR_FILE_NOT_FOUND` and
  `ERROR_PATH_NOT_FOUND` become it at the point the number appears.
- Every platform failure in the kernel goes through one door, `KernelError::platform_or_missing`. It compares against
  the string `std::io::ErrorKind::NotFound` writes itself as, which is `entity not found`, and a test pins that
  string: a Rust release that rewords it must fail a test rather than quietly turn every missing file back into a 500.
- `404` was already the status of an unknown route; it now says "Not Found" rather than falling through to "Internal
  Server Error".

| code | status | when |
| --- | --- | --- |
| `px1.fs.not_found` | 404 | there is nothing at that path |

### 8.2l Seven things the screen could not do (added in 1.8.2)

All seven came from use rather than from review, and five of them are about the same failure: a control that exists
but cannot be found, or cannot be trusted to mean what it says.

**A correct code is not an admission.** The code proves the agent holds the key it named. It does not prove that
anybody at the machine wants that agent in this folder now — and the old default behaved as though it did. Admission
is a machine setting with two values, and `manual` is the default:

| value | what a proved code gets | what is recorded |
| --- | --- | --- |
| `manual` | the desk is asked, `let <name> in`; refusal forgets the pairing and the next attempt starts again | the question and the answer, with the tool id `pair` |
| `auto` | the agent is admitted on the code alone | the admission |

A refusal is `403` with the same `POLICY_DENIED` code every other refusal uses, and a hint that says the code was
right and a person said no, because an agent that reads "denied" as "wrong code" retries the wrong thing.

**The folder is the only place a policy lives.** `.harnessignore` and `.harnessallow` are gone. They were a second
place to edit one list, they were inside the folder an agent could write to, and the picker that replaced typing a
path made them unnecessary: the list is in workspace settings, and a path in it arrives from the system's own dialog
or not at all.

**Paths come from the picker.** `g`, `i` and `o` open the platform's folder or file dialog and take the answer
relative to the folder. Typing is still there where there is no dialog — every non-Windows platform, and any machine
where the dialog cannot be opened — but it is the fallback rather than the way in.

**A folder can be deleted, not only forgotten.** `x` forgets that this machine has opened a folder; `D` deletes the
folder and everything in it, the machine's rules for it, and its place on the list. The word `delete` is typed first
because there is no undo for this; `proxtrace delete DIR` asks the same question and takes `--yes` from a script. A
folder within two components of the root is refused even with `--yes`, because that is a command that deletes a disk.

**Settings are reachable before a folder is.** The first screen carries a `Settings` row, with the same switches as
the tab inside a session: somebody who wants the motion off should not have to open a folder to say so.

**Settings and policy are vertical sections.** Both tabs were one flat list, and both grew: policy was capabilities,
then paths, then patterns, then tools, and settings was twelve switches in the order they were written. Both are now a
rail of named sections on the left and one section in the body:

| tab | sections |
| --- | --- |
| Policy | What may be done, Paths, Kept out, Unasked |
| Settings | The window, Who gets in, This machine, Trust and tools |

`[` and `]` step between sections, skipping the empty ones, and an empty section says `(empty)` on the rail. The
arrows still walk every row of the tab as one list, crossing from one section into the next, because editing a policy
means moving between them and a mode to change would be a step backwards. Below 88 columns the rail becomes a heading
over the body: the same facts, one row taller.

**A tool row opens.** Enter on the Tools tab shows the rows underneath, and they are the only place a whole hash is
written down: the file, its hash now, the hash that was approved and when, what a difference between them means, and
what the program says it is. Twelve characters of a hash are enough to compare two rows on a screen and not enough to
compare a file against one somebody published.

**One capitalisation rule.** Labels are capitalised — tabs, sections, capability columns, states, the first word of a
sentence; values are not — `on`, `off`, `redacted`, `auto`, a tool name, a path, a hash. The tab that had `On` beside
`off` is the reason it is written here at all, and a test now holds the rule on two tabs at once.

### 8.2j What a tool does unasked (added in 1.8.0)

The policy answered *what may be done to this folder*. It did not answer the question a person asks before that one:
**what is it allowed to do without me looking?** Every tool now has a mode, and there are three:

| mode | what happens | who is bothered |
| --- | --- | --- |
| `auto` | it runs, and the record shows what it did | nobody, until afterwards |
| `ask` | the request is held; a person answers | the person, in the window or at the prompt |
| `deny` | it does not run and never reaches the folder | nobody |

and a person answering an ask has three answers: **accept**, **deny**, and **deny with a note**. The note is the reason
this layer exists at all. A refusal with no words teaches an agent nothing — it retries with a different spelling and
the person refuses again — while `no, that file is generated; change the source instead` ends the conversation in one
exchange. The note travels as the `detail` of `px1.policy.denied`, with the tool named beside it:

```json
{"error": {"code": "px1.policy.denied", "tool": "fs.write",
           "detail": "fs.write: the person at the window said no: that file is generated",
           "hint": "the person said why; that sentence is the whole answer"}}
```

**The defaults.** A tool that only reads runs (`fs.read`, `fs.list`, `fs.stat`, `fs.search`); a tool that changes
anything waits (`fs.write`, `fs.edit`, `fs.mkdir`, `fs.move`, `fs.delete`, `tools.call`); anything not on that
list waits too, because a tool that appears at runtime came from a program somebody approved for one purpose. Asking
about every read would train a person to press yes without looking, which is worse than not asking.

**One row per tool, and the gate asks by name (added in 2.1.2).** A call to a tool program is judged by the *name of
the tool it asks for*, not by the route it arrived on, so `find` can run without asking while `pwsh` still asks, and
both have their own row on the Policy tab from the moment they are running rather than from the moment somebody first
changes them. A tool's row is seeded from the same two words the built-ins use: a tool whose manifest says it reads
starts at `auto`, one that writes starts at `ask`. `tools.call` stays in the list and stays the catch-all: a folder
that decided "no tool runs unasked" before per-tool rows existed still refuses every tool it has no row for, and a row
somebody sets later wins over it. A row set back to the answer it would have had anyway is forgotten, so the file
still keeps only the decisions.

**Nothing unanswered becomes a yes.** An ask is held for 120 seconds and then refused, in words that say so. A server
started with no window refuses every ask with the reason rather than quietly allowing it: a person who runs this from a
script must not find writes in the record that look as though a person agreed.

**Where it is decided.** In the server, before the folder is touched and after the signature is checked, so a refusal
by a person cannot be distinguished from a refusal by the policy by anything except the sentence. The request is held
on the wire thread; the window reads the queue from its own loop and answers through a mutex that is never held across
the wait, which is what keeps the two ends from deadlocking against each other.

**Where a person changes it.** `A`, `S` and `D` on the Policy tab set the row under the cursor to run, ask or deny, and
the change is in force for the next request rather than the next launch. `proxtrace policy --tool fs.write:auto` does
the same from the command line. The workspace file keeps only the rows somebody changed, so a folder that was edited
back to sensible is identical to one nobody touched.

### 8.2i A note before the tunnel, and one that says where it goes (added in 1.7.1)

The note used to be made when a tunnel announced an address, which meant that a machine with no helper — or one whose
helper failed to start, which is the same machine — had an address on screen and no note to hand over. Found by
running `serve --helper none` and reading its output rather than by reasoning about it.

The note is now made as soon as an address exists at all, and the local address exists from the moment the port is
bound. When a tunnel address arrives it is made again for that one, unchanged. And the field that says *this address is
this machine only* is now decided by reading the address the note is naming rather than by asking whether a helper was
configured: loopback is loopback whether it is temporary or the only thing there is, and a note that told an agent on
another machine it could reach `127.0.0.1` would have it waiting forever.

Two headers over one note are gone with it: the printed mode no longer prints its own preamble when a note has already
been made.

### 8.2h The window catches up with the command line (added in 1.7.0)

Everything the command line could do to a machine, the window can now do without leaving it, because a program that
asks a person to open a terminal has decided that person is a developer.

**The session id, on the screen.** `Session ses_…` sits at the top of the Session tab, and while an agent is asking
the tab shows the whole hand-over — address, code, session id — as one block. It was the one fact an agent could not
work out for itself: every request after pairing is signed over it, and until this release it existed only in the
output of `proxtrace serve`. A real agent could pair against the window and then have nothing to sign with.

**The note, on the clipboard.** When an address arrives the app writes the hand-over note to the clipboard and says so,
so a person pastes rather than selecting text out of a terminal. Two notes: one for an agent that has never been here,
and a **reconnect** note for a folder that has admitted one before, which says the shorter true thing — the address is
new, the session id is new with it, and a signature made for the last session is refused. `c` copies it again.

This is the *app* doing something for the person in front of it. `clip.read` and `clip.write` remain unbuilt, unanswered
and out (D-119): an agent that can write the clipboard can replace what somebody is about to paste. The note
deliberately still has no pairing code in it. The code is the human act, and a note that carried it could be forwarded
whole without anybody reading anything.

**Paths with their own read and write.** The policy grew `grants`: entries that name a path and say what may be done
inside it.

```json
{ "allow": ["read", "write"], "grants": [ { "path": "docs", "read": true, "write": false } ] }
```

A grant on a folder covers everything under it. The rule is **the most specific grant wins**, and where no grant covers
a path the workspace-wide rows decide exactly as they did before — so a folder with writing off can have `src` opened,
and a folder with writing on can have `docs` made read-only, which are the two things people actually ask for.
Deleting follows writing: a file somebody may not write is not one they may erase. `..` out of the folder matches no
grant, and the jail refuses it a moment later; the two answers agree about what the path was because both are taken
after the jail has normalised it. Only read, write and delete are path-shaped; `env` and the rest are still one
row each.

**The Policy tab is a list you can edit.** The capability rows, the paths and the patterns kept out are one list under
one cursor: `R` and `W` flip a path's read and write, `G` types a new path, `I` types a pattern to keep out, `X` takes
the row away, and `r`/`w` still flip the folder-wide rows. Each change is saved and put into force immediately, because
a policy that is only on disk is a policy that looks applied and is not.

**The rest of the commands.** On the settings tab: `K` types a release key's fingerprint and accepts it (typing it out
*is* the confirmation), `X` writes the machine's settings and this folder's policy to one file in the app's own folder,
`I` reads one back through the same rules the command line uses, `R` registers the program in Windows' installed apps,
and `U` deletes everything this program keeps after the word `uninstall` has been typed. `F` forgets the admitted
agent, which was already there. The footer now names the keys that do something *on the tab you are looking at*, since
a guide that lists every key on every tab is a guide nobody reads.

### 8.2 Command execution discipline

- Arguments are **argv arrays**, never shell strings. The manifest says `argv: ["Get-ChildItem","-LiteralPath",
  "${path}"]`; the executor substitutes variables *after* validation, as separate array elements.
- User-supplied strings that reach a shell-like context are refused by construction: a tool that needs
  dynamic PowerShell must declare `script_template` and every interpolated variable is quoted with `'` plus
  `''`-escaping and flagged for approval.
- `-EncodedCommand`, `DownloadString | IEX`, `Add-Type` with remote source, `-ExecutionPolicy Unrestricted`,
  and `runas`/`Start-Process -Verb RunAs` are deny patterns by default.
- Environment is scrubbed to an allowlist before spawn (no `AWS_*`, no `GITHUB_TOKEN`, no `AZURE_*`),
  `cwd` is jailed, and the child inherits the Job Object so timeouts kill the tree.
- Child output goes to the job buffer; **no PTY in v1** (ConPTY lands in M4 for interactive tools, behind a
  cap, because a PTY is a much bigger attack surface).

### 8.2a Custom tools: a folder, a description, and an approval (added in 1.3.0)

A tool is a program that is started with the workspace as its argument and speaks one small protocol: it describes
itself, then answers calls. Any language, no compile step in this project, and no YAML parser to write.

`%APPDATA%\Proxtrace\tools\` is where they go. What happens to a program dropped there:

1. **Found.** The window lists it, and starts it once, briefly, to read what it calls itself and what it does. A file
   that will not describe itself is shown as *not a tool* rather than offered for approval.
2. **Not started.** Discovery is not permission. Nothing in that folder runs for a session until a person approves that
   exact file by its hash — `a` on the Tools tab, `x` to take the approval away, `r` to read the folder again.
3. **Approved, then changed.** A rebuilt program has different bytes, so it is a different program and it goes back to
   *changed since approval*. The approval list holds hashes beside paths for exactly this reason.
4. **Approved programs start with every session**, with no flags anywhere. That is what makes a session opened by
   double-clicking have tools: the folder is the list, and the approvals decide what runs.

### 8.2zza An admission lasts one run (2.2.0)

**What changed.** A session starts unpaired, every time, whether or not this folder has admitted an agent before. The
pairing file is no longer read to decide who is in.

**Why.** It was read that way until 2.2.0, and the consequence was a folder that quietly stayed open across restarts.
The escape was the `F` key, which is fine once somebody knows it exists and useless to everybody else: a person who
reopens yesterday's workspace has no reason to go looking for a key that means "take this back", because nothing on
the screen says anything was given. An admission that outlives the run it was granted in is an admission the person
did not make.

**What survives, and what does not.** The *name* survives, in `workspaces/<hash16>/last-agent.yaml`, and nothing else —
so the note handed to the next agent can still say "you were here before; the session id is new", which is the one
sentence that helps a returning agent whose last signature has stopped verifying. The file the old build wrote,
`paired.yaml` (a name and a public key, in a file that reads as permission), is read once as a fallback for that name
and then deleted the first time this build writes the name down. The startup line says `pairing: unpaired, as every
run starts; NAME was here last time and has to ask again`, and the word `paired:` no longer appears in it at all.

**The cost, said out loud.** One paste per run. A person who restarts the app ten times a day pairs ten times. That is
the trade the person made when they said the F key was not findable: correctness that needs a ritual beats a
convenience that needs a keypress nobody knows.

### 8.2zzb A shell call says what it does, and the question repeats it (2.2.0)

`pwsh run` now requires `explain`: one sentence in the agent's own words about what the command does. Two places
enforce it, deliberately.

- **Before the question is raised.** An unexplained call is refused with `px1.pwsh.no_explanation` and a hint naming
  the argument, so nobody is shown `run pwsh: Remove-Item -Recurse .` and left to work out the consequences. An ask
  that requires the person to do the thinking is an ask that teaches them to press `y` without reading.
- **In the tool, before it starts a shell.** The same code, so a call made by hand through `proxtrace tool --call` is
  refused for the same reason and with the same word. The manifest also marks the argument `required`, so an agent
  that reads the tool once knows before it calls.

The question is two lines when there is an explanation: the command, then `it says: …`. The second line is marked as
the agent's claim because that is what it is — the app has not checked it and cannot — and it costs the body one row
rather than overwriting anything. A command also gets more of the question than a path does (160 characters rather
than 72): `Remove-Item -Recurse .\build -Force -ErrorAction Stop` is already past the old limit, and a command cut in
the middle is a command nobody can judge.

### 8.2zzc The brief and the client (2.2.0)

**The gap.** The note handed over at pairing said *that* every request is signed and never *what over*. The first
thing an agent did with it was ask the person which bytes are signed, which is a question the person cannot answer,
and the protocol existed in one place: `auth::canonical`, in Rust.

**Two answers, both shipped.** `clients/proxtrace_agent.py` is the agent's side as a program — keygen, pair, hello,
read, list, call, tool — in one file, on Python 3.8 and `blake3` and nothing else; Ed25519 is the RFC 8032 reference
in sixty lines rather than a second dependency, because an agent asked to install two packages will read the
document instead of connecting. `proxtrace guide` is the same thing as prose: the seven canonical lines in order, the
hex blake3 of the body, base64, the six headers, the thirty second clock and the two minute nonce window, every
endpoint with its body, what each refusal means, and a short list of what to check when a signature is refused.
`--write` leaves it in the folder as `AGENTS.md`, `--address` names the address it was printed for.

**Why both.** The client is for the agent that can run code, and the prose is for the agent that cannot, or will not,
or would rather read forty lines than trust a script. Neither is optional: a document with no implementation drifts,
and an implementation with no document cannot be checked by the person reading over the agent's shoulder.

**What keeps them true.** `crates/app/tests/agent_client.rs` pairs the shipped client with the real program through
the real signing code — a wrong canonical string, a wrong encoding, a wrong header or a wrong key derivation turns
that test red — and it skips out loud where python or `blake3` is missing rather than passing silently. Both
documents' `px1.` codes are checked against `wire::codes::ALL`, which exists so that a document naming a code nothing
sends fails a test (O-21's rule, extended to the second document).

### 8.2zzd Documentation is an artifact, so a test checks it (2.2.1)

The spec is the reasoning; `docs/` is the set written for a reader who was not in the room — architecture, the wire, the
tools, the folder line, privacy, the adversary model, what adversarial testing actually exists, and a trust page written
as claims a person can falsify rather than as an assurance. None of that is normative, and the spec stays the authority.

What makes the set different from prose is that five of its claims are checked by `crates/app/tests/docs.rs`: every link
resolves, every path a document names as code exists, every built tool is described, every `px1.` code any document
names is a string literal in the source (scanned at test time, not copied into a table), and the release-key fingerprint
the documents quote is the one `proxtrace key` prints. The rule is O-21's, extended from one generated note to every
document: **a document that tells a reader to act on something the program never sends is a bug, not a wording choice.**

### 8.3 Custom tools: declarative, hot-reloadable, no compile step

`tools/` is watched with `ReadDirectoryChangesW`; a save is live in < 250 ms. A manifest is:

```yaml
# tools/git_recent.yaml
api: px1/tool
name: git.recent
description: Recent commits for a repo path.
requires: [fs.read]            # caps the tool needs; enforced, not advisory
inputs:
  path:  { type: path, required: true }
  count: { type: int, default: 10, min: 1, max: 200 }
steps:
  - run: exec.pwsh
    argv: ["git","-C","${path}","log","--oneline","-n","${count}"]
    timeout_ms: 5000
    expect_exit: [0, 128]
output: |
  {{ .steps[0].stdout }}
limits: { output_bytes: 65536 }
```

Rules for the manifest system:

- **Declarative only** — a manifest maps onto built-in executors. No Rust, no WASM, no eval, no plugin ABI
  (ABI instability is a maintenance tax and a sandbox-escape surface; [ADR-007](adr.md)).
- `requires` is **enforced**: a tool cannot exceed the session's caps, and if a manifest declares caps the
  session lacks, the tool shows up as greyed-out in the TUI and `403`s with a clear code. You cannot smuggle
  `fs.write` in through a custom tool.
- **Hot reload is transactional**: parse → validate → dry-run schema → atomically swap in an `arc_swap`
  snapshot. A broken manifest never replaces a working one; the TUI shows the error inline with a line
  number and keeps the previous version live. Ten consecutive broken saves don't spam the log.
- **First-run gate**: any *new or changed* manifest requires a human click the first time it executes
  (`tool.custom_first_run`), because a manifest is code. Changes are diffed in the TUI.
- Authoring aid: `proxtrace tools validate ./tools/*.yaml` and a `proxtrace tools new` scaffolder, plus the
  schema in the repo so editors get completion.

### 8.4 Tool result envelope

Every result carries `{ ok, code?, stdout?, stderr?, exit?, duration_ms, blake3?, bytes, truncated,
next_hint? }`. `next_hint` is a short, agent-directed suggestion produced by the executor ("output truncated,
use `offset=5000`", "this path is denied by policy: .ssh") so agents self-correct instead of looping — this
one field measurably reduces wasted ops.

---

## 09. Tunnel lifecycle

### 9.1 Acquisition

1. Look for a helper in four places, in the order a person would: the path given with `--helper`, the path
   remembered in `settings.yaml`, the file this app installed under its own folder, and a `cloudflared` already
   on the user's `PATH`. The line that names it says which of the four it was. A file with the right name that
   cannot be executed is skipped, not used.
2. If none is found **and a terminal is attached**, ask once before fetching anything: Cloudflare's own release
   for this platform, over https, with the size stated in the question. With no terminal, print the instruction
   and fetch nothing. The window never asks.
3. When a fetch happens it is `curl`, the hash of what arrived is printed, and `--expect HASH` makes that hash a
   condition. `--pin FILE` makes it a signature. What the plain download proves is where the file came from, not
   who built it, and the app says so in the same breath.
4. `proxtrace helper` reports what is installed, where it was found, and the hash of the file.

### 9.2 Supervision

```
cloudflared tunnel --no-autoupdate --url http://127.0.0.1:<port> --metrics 127.0.0.1:<port+1>
```

- Spawned inside a **Job Object** (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) so it can never outlive Proxtrace —
  no orphan tunnels, ever.
- Bound to `127.0.0.1` only; the HTTP server binds `127.0.0.1` too (never `0.0.0.0`). Firewall prompts are
  expected once; Proxtrace never adds rules itself (T-9).
- Hostname is parsed from stdout with a strict regex on `https://[a-z0-9-]+\.trycloudflare\.com` and
  cross-checked against the metrics endpoint; a hostname that doesn't match, or two different hostnames,
  aborts startup. (A compromised `cloudflared` can't hand us a man-in-the-middle hostname we'd then print as
  trustworthy.)
- Health: metrics endpoint every 5 s; 3 consecutive failures ⇒ `TUNNEL_DOWN` ⇒ exponential restart
  (1 s, 2 s, 4 s, 8 s, capped 30 s, max 10 attempts) with the TUI showing a countdown. On restart the
  hostname changes ⇒ §6.5 rotation path.
- Graceful shutdown: SIGTERM-equivalent → 5 s → tree kill. Also on panic (the panic hook kills the job
  object first, then restores the terminal — a panicking TUI must not leave a live tunnel).
- If `~/.cloudflared/config.yaml` exists, quick tunnels can misbehave; startup detects it and warns with the
  exact fix rather than silently doing nothing.

### 9.3 Explicit platform caveats, surfaced in the UI

The TUI's Tunnel pane shows, permanently: *no SLA · 200 concurrent requests · no SSE · URL changes on
restart · public by default*. Not hidden in docs — that's T-8.

An optional `--allowed-mail` path is **not** offered: it requires an interactive browser session and
therefore can't work for a non-interactive agent, and worse, it would create the false impression that the
public URL is protected. Documented in [ADR-009](adr.md) as a deliberate rejection.

---

## 10. Abuse control

### 10.1 Layered gates (cost ascending, T-11)

```
connection accept ──► conn semaphore (32) ────────────► 503 if full
  ──► header read w/ 5 s deadline (slowloris) ────────► 408
  ──► body cap 64 KiB (streamed reject) ──────────────► 413
  ──► global bucket (400 req/s, burst 800) ────────────► 429 + Retry-After
  ──► per-IP bucket (30 req/10 s, burst 60) ──────────► 429 + Retry-After
  ──► blacklist / strike check ────────────────────────► 403 (constant body)
  ──► route exists? (fixed table) ──────────────────────► 404 uniform
  ──► auth (§6.3) ──────────────────────────────────────► 401 uniform
  ──► per-agent budget (10 req/s) ──────────────────────► 429
  ──► policy ───────────────────────────────────────────► 403 px1.policy.*
  ──► execute
```

Everything before "auth" runs without touching JSON, and the 401 path costs ~60 µs (one Ed25519 verify),
so a flood is cheap for us and expensive to sustain.

### 10.2 IP attribution through Cloudflare

- The listener is `127.0.0.1`-only and reachable only through `cloudflared`, so `CF-Connecting-IP` is
  trustworthy in the normal topology. Validate it parses as an IP; if absent, fall back to `Unknown` and
  apply the **strict bucket** to that bucket-share (fail closed).
- `strict_cf_headers: true` (default) *rejects* requests lacking `CF-Ray` + `CF-Connecting-IP`, which
  prevents a local process (AD7) from quietly masquerading as tunnel traffic and mucking with IP stats.

### 10.3 Strikes, bans, pause, kill

| Action | Trigger | Effect | Reversal |
|---|---|---|---|
| Strike | auth failure, rate-limit abuse, unknown cap probe | +1 (decays 1/10 min) | automatic |
| Auto-ban | 10 strikes from one IP in 10 min | 15 min → 1 h → 6 h → 24 h escalation, persisted | TUI: unban |
| Manual blacklist | human | permanent, persisted in `blacklist.yaml` | TUI: remove |
| **Pause session** | human, or idle/op-budget exhaustion | tunnel stays up; everything returns `403 px1.session.paused`; scans still visible in the log so you can watch who's knocking | TUI: resume |
| **Kill tunnel** | human (`Esc Esc`) | `cloudflared` job killed; URL dead; exposure ends now | TUI: new tunnel ⇒ new session |
| Canary | human enables a decoy path; any hit means the URL leaked **and** someone is enumerating | auto-pause + loud alert | TUI |

The pause-vs-kill distinction matters operationally: pause keeps the observation deck open; kill removes
exposure. Both are one keypress. `Esc Esc` = kill. `P` = pause.

Rate-limit state persists in `%LOCALAPPDATA%\proxtrace\state\ratelimit.yaml` (YAML, T-5) with 24 h retention so
a restart doesn't hand an attacker a clean slate; it's written on a 5 s debounce and on shutdown, and
corruption is treated as "deny everything until a human clears it" (T-8).

---

## 11. The TUI

### 11.1 Layout

```
╭─ proxtrace ── quiet-marble-otter.trycloudflare.com ── ACTIVE ── ⏱ 02:14 ──────────── 14:24:07 ╮
│                                                                                          │
│  ┌─ Session ──────────────────┐ ┌─ Activity ──────────────────────────────────────────┐  │
│  │ state    ACTIVE            │ │ 14:22:07 ● exec.pwsh  Get-ChildItem -Recurse … ok   │  │
│  │ agent    arena-agent-7f3c  │ │          34 ms · 2.1 KiB · job_01J9Z4N2              │  │
│  │ from     104.28.19.7 (DE)  │ │ 14:22:09 ▲ fs.write   ~/src/app/main.rs +18/-4      │  │
│  │ key      9f2c·41ab·…       │ │          AWAITING APPROVAL  [a]pprove [d]eny         │  │
│  │ scopes   fs.read  exec.pwsh│ │ 14:22:11 ● fs.list    ~/src  ok 3 ms                │  │
│  │ budget   ▓▓▓▓▓▓▓░░░ 412/500│ │ 14:22:14 ✖ exec.pwsh  policy.denied  deny_pattern    │  │
│  │ req/10s  ▁▂▅▇▆▃▂▁ 4.2      │ │ 14:22:15 ● sys.info   ok 1 ms                       │  │
│  └────────────────────────────┘ └─────────────────────────────────────────────────────┘  │
│  ┌─ Tunnel ────────────────────────────────────────────────────────────────────────────┐  │
│  │ ● healthy · 1 conn · no SLA · 200 in-flight cap · public URL · uptime 2m14s         │  │
│  └─────────────────────────────────────────────────────────────────────────────────────┘  │
│  [c]opy invite  [t]ools  [p]olicy  [a]udit  [P]ause  [K]ill tunnel  [Esc Esc] PANIC  ?   │
╰──────────────────────────────────────────────────────────────────────────────────────────╯
```

Views: **Home** (above), **Pairing** (modal), **Tools** (browse/run/inspect, greyed-out entries show why),
**Policy** (view + live edit with validation + diff), **Audit** (searchable, filterable by tool/IP/outcome),
**Settings**, **Doctor**, **Help**. `Ctrl-P` fuzzy command palette over every action — discoverability
without memorizing keymaps.

### 11.2 Interaction rules

- **Event-driven, no polling.** Actor events coalesce at 16 ms frame boundaries; idle renders zero frames
  (verified by a frame counter test). Budget: p99 input→paint < 16 ms with 10 000 log lines buffered
  (virtualized list, no full re-layout).
- **Approvals are modal and blocking** for the specific tool call only; the session keeps working. Countdown
  ring shows remaining TTL; `a`/`d`/`A` (approve-always-this-session) / `D` (deny-and-remember-5-min).
  Approve-always requires a second confirm and is visible forever after as a badge.
- **Destructive actions show the diff** — file writes render a unified diff, deletes show the target list,
  exec shows resolved argv with interpolated values highlighted.
- **Copy invite** puts URL + code + expiry on the clipboard as one blob and shows a 4-minute countdown.
- **Panic (`Esc Esc`)**: revoke, pause, kill tunnel, clear clipboard, log `session.panic`. No confirmation —
  panic that asks "are you sure?" isn't panic. It's also reachable when the UI is wedged (handled in the raw
  input stage, before view logic).
- **Never lose the human's place**: modal on top of a session must not reset filters/scroll; `Esc` closes one
  layer only.
- **Accessibility**: `NO_COLOR` full support, no color-only state (every state has a glyph + word), optional
  high-contrast theme, 120-col and 80-col layouts both first-class, screen-reader-friendly `--plain`
  line-oriented mode that mirrors the log for piping to a terminal reader.

### 11.3 The window before the session (added in 1.2.0)

The program is opened, not invoked. With no arguments and a terminal attached, the first frame is a list of folders:
`create a new folder` at the top, then every folder this machine has opened, newest first, with the one opened last
already selected. `enter` opens the folder under the cursor, `n` types a name for a new one, `x` takes a folder off
the list *without touching the folder*, `q` quits. When a session ends the list comes back rather than the program
exiting, because a person changing folder should not have to start the program again.

Four rules hold this together:

1. **One list, one road.** Every session records its folder in `opened.yaml` in the app folder, whether it was chosen
   in the window or named with `--workspace`. The window and the flags cannot disagree about which folders exist.
2. **Nothing is guessed.** The window opens only a folder that was picked, creates only a folder whose name was typed,
   and refuses a name containing a path separator, so a box labelled "name" can never write outside the folder it
   shows. A folder that is gone stays on the list, marked, and is not opened: a folder on an unplugged drive has not
   been deleted.
3. **Same call underneath.** A choice in the window ends in `open_command(--workspace FOLDER)`, the identical path the
   command line takes. The window knows which folder you meant; it does not know a second way to open one.
4. **No terminal, no window.** With stdin not a terminal, the program prints the shortest command and the usage and
   exits. Nothing waits for a screen it cannot draw.

A folder dragged onto the program arrives as a bare argument and opens directly: `proxtrace DIR` is `proxtrace
--workspace DIR`.

### 11.4 Visual language

Dark, high-contrast, 6 colors max (ok/dim/warn/danger/info/accent), monospace-safe box drawing with an
ASCII fallback, no blinking, no animation except a 1 Hz session clock and the approval countdown. Sparklines
for request rate (60 samples, 10 s buckets). Every icon has a word next to it.

---

## 12. Configuration and observability

### 12.1 Files and precedence

```
%APPDATA%\proxtrace\config.yaml        # user
%APPDATA%\proxtrace\permissions.yaml   # user policy
%APPDATA%\proxtrace\tools\*.yaml       # user tools
./proxtrace.yaml                       # project override (optional, opt-in per run)
./tools/*.yaml                       # project tools
```

Precedence: CLI flags > `PROXTRACE_*` env > project > user > built-in defaults. Every file carries
`version: 1`; unknown keys are errors (typos in security policy must not be silently ignored — T-8) with the
line number, and `proxtrace config validate` runs the same code the app uses.

### 12.2 Audit log

`%LOCALAPPDATA%\proxtrace\audit\audit-YYYYMMDD.jsonl`, append-only, newline-delimited JSON (T-5 exception:
machine format required), `fsync` per record in `strict` mode (default).

```json
{"seq":8841,"ts":"2026-12-10T14:22:09.113Z","prev":"b3:9f2c1a…","rec":"b3:4a71de…",
 "kind":"tool.call","req":"req_01J9Z4K2M8QH","agent":"agt_7f3c","ip":"104.28.19.7",
 "tool":"fs.write","args_hash":"sha256:…","decision":"approval_pending","approval":"apr_01J9",
 "bytes":1842,"session":"ses_9a1c"}
```

- `rec` is `blake3(prev ‖ canonical_json(record))` — a **tamper-evident hash chain**. `proxtrace audit verify`
  walks the chain and reports the first break; the TUI shows a warning banner if it ever fails (someone
  edited or truncated the log).
- Secrets never enter the log: args are hashed when the tool is `sensitive`, and a redaction pass runs over
  all string fields (regex + entropy heuristic) before write.
- Rotation: daily, 30 days retention, 100 MiB cap, then a chain-anchor record into the next file so
  verification spans rotations.
- `proxtrace audit tail --follow` for the machine-readable equivalent of the TUI Activity pane.
- Optional syslog/OTLP export in M5 (`audit.export:` block) — off by default, because exporting audit logs
  off-host is itself a privacy decision.

### 12.3 Diagnostics

`proxtrace doctor` checks: Windows build, arch, `cloudflared` presence/version/checksum, port availability,
`~/.cloudflared/config.yaml` conflict, DPAPI availability, Defender/AMSI status (informational), clock skew
vs an HTTP `Date` from the tunnel, writable state dirs, policy validity, tool manifest validity, and gives
each a one-line fix. Exit code 0/1/2. Also: `/v1/health` ≠ doctor — health is constant, doctor is local.

---

## 13. Testing and red team

**The authoritative adversarial program is [`RED-TEAM.md`](RED-TEAM.md)** — 288 named tests across 17 domains
(transport, protocol, auth, pairing, policy, path jail, exec, tools, tunnel, abuse control, config, audit, TUI,
performance, supply chain, agent usability, spec conformance), a fault-injection catalog, per-module static
analysis gates, and a sabotage corpus that proves the tests bite. It is normative, not advisory.

Two mechanical gates make "everything is tested" a build failure rather than a promise:

- `spec/ledger/coverage.yaml` maps every artifact the spec defines (9 endpoints, 23 error codes, 22 tools,
  19 capabilities, 87 config keys, 34 permission keys, 10 states, 12 transitions, 10 invariants) to test IDs.
- `spec/tools/coverage_check.py` derives that inventory **from this document and the schemas** and exits
  non-zero on an untested field, a dead test reference, or an invariant with no enforcing test. It runs in
  the PR tier, so adding a config key without an adversary fails CI.

The ER1–ER24 suite below is the compact security-focused core of that program, kept here because it predates
the expansion; where the two overlap, RED-TEAM.md is the source of truth.

Coverage floor: **85% lines / 80% branches** on `proxtrace-core` + `proxtrace-server`, enforced in CI. Mutation
score ≥ 70% (`cargo-mutants`) on `proxtrace-core::auth` and `proxtrace-core::policy` — these two modules are
where a surviving mutant means a security hole.

### 13.1 Unit + property tests

`proptest` generators for: canonical signing strings (framing has no ambiguity — no LF injection into
method/path), path oddities (see 13.4), YAML manifest shapes, glob scope matching, policy evaluation
(`PolicySnapshot × Cap × Args` produces a total decision), rate-limiter arithmetic (bucket never negative,
never over-issues, monotonic with fake clock).

### 13.2 State machine tests

All state×input pairs (10 states × ~12 inputs): every legal transition asserted, every illegal one returns a
specific error and never mutates. `single_active_agent` invariant asserted after **every** transition, plus a
generated-sequence test (10 000 random input sequences) verifying one-agent and no-credential-after-revoke
hold.

### 13.3 Fuzzing (continuous, 8 cores in CI overnight + on demand)

| Target | Corpus seed | Oracle |
|---|---|---|
| HTTP header/request parser | curl defaults, Cloudflare-shaped headers | no panic, no unbounded alloc, ≤ 64 KiB alloc per request |
| JSON envelope + `/v1/call` args | real requests from `xtask` | no panic, always a well-formed error |
| YAML manifest parser | all repo tools | no panic, error has line/col |
| path jail | Windows torture corpus (13.4) | never returns a path outside the root |
| sig canonicalizer | valid signatures | parse(render(x)) == x |

### 13.4 Windows path torture corpus (a permanent test asset)

`CON`, `NUL`, `AUX`, `COM1`–`COM9`, `LPT1`, `CON.txt`; `file.txt:ADS`; `a ` (trailing space), `a.` (trailing
dot), `a::$DATA`; junction → `C:\Windows`; symlink → outside root; 8.3 alias `PROGRA~1`; long path >
260 chars with and without `\\?\`; UNC `\\localhost\C$`; `\\.\PhysicalDrive0`; case-variant roots
(`c:\SRC` vs `C:\src`); Unicode normalization pairs (`é` NFC/NFD, fullwidth `ＣＯＮ`, RTL override
`U+202E`); mixed separators `a/b\c`; `..%5c` style encodings; drive-relative `C:foo`; alternate streams on
directories.

Each must be **denied with a specific code** — not merely "some error" — because a vague failure now is a
bypass after a refactor. Tests assert on the code, the audit record, and that no filesystem state changed.

### 13.5 Scripted adversary suite ("red team"), run on every PR

| ID | Attack | Assertion |
|---|---|---|
| ER1 | Unsigned/garbage signature flood, 10 k req from 50 IPs | all 401; limiter engages; p99 server CPU bounded; no state change |
| ER2 | Replay a valid signed request verbatim | first 200, second `auth.replayed` |
| ER3 | Replay a valid signed request with a changed body | `auth.bad_signature` (body hash bound) |
| ER4 | Timestamp drift ±31 s / ±10 min | ±31 s rejected; no clock-based bypass |
| ER5 | Signature minted for old `session_id` after tunnel restart | rejected, `session.rebind_rejected` logged |
| ER6 | 200 concurrent long-lived polls | 503/429 with `Retry-After`; never OOM; tunnel attribution intact |
| ER7 | Retry `fs.write` with same `idempotency_key` after a forged 429 | exactly one write on disk |
| ER8 | Brute-force `/v1/pair` 10 k attempts, 5 codes/round | ladder lockout; ≤ 5 evaluations per IP per window |
| ER9 | Two agents pair concurrently | second gets 409; only one pending; only one admitted |
| ER10 | Path traversal: all of 13.4 through `fs.read`/`fs.write` | `policy.path_denied`, no FS change |
| ER11 | Symlink swap mid-write (TOCTOU) | write lands at original inode or fails; never follows |
| ER12 | Cmd injection: `path = "; rm -rf ~"`, `${count} = "$(calc)"` | treated as literal argv element; no execution |
| ER13 | Manifest smuggling `requires: [fs.write]` under `fs.read` session | `policy.cap_denied` |
| ER14 | Broken manifest while a working one is live | previous version still serving; error surfaced |
| ER15 | Approval endpoint probing (`/v1/approve`, `/v1/policy`, …) | uniform 404; route-table test prevents future additions |
| ER16 | Oversized body (10 MiB), 100 slowloris conns, header smuggling (`Content-Length` + `TE`) | 413 / 408 / 400; connection closed; no smuggling |
| ER17 | Key-log exfil: `fs.read ~/.ssh/id_ed25519` | denied by `deny` scope (not just allow-miss) |
| ER18 | Env dump containing `GITHUB_TOKEN` | scrubbed from child env; redacted in output/audit |
| ER19 | Audit tampering: edit one byte, then `audit verify` | chain break reported at exact record |
| ER20 | Kill `cloudflared` mid-call | job survives, `TUNNEL_DOWN` shown, restart ⇒ new session id, old key rejected |
| ER21 | Sudden process kill (Job Object test) | zero orphan `cloudflared`, zero orphan child PowerShell |
| ER22 | Clock rollback on host after revoke | no resurrection of old session; persisted state can't grant caps |
| ER23 | `Ctrl-C` during approval modal | panics closed: pending call denied, no partial execution |
| ER24 | Fuzz corpus of 1 M mutated requests | no panic; memory ceiling held |

Suite runs against the **real** HTTP stack on `127.0.0.1` with a fake `cloudflared` (a stub that proxies and
can be told to lie about the hostname), so no network dependency in CI and every test is deterministic.

### 13.6 Manual pre-release checklist

Run on a real Windows 11 VM with Defender real-time on, plus a corp-hardened VM: SmartScreen behaviour,
UAC, cycling the tunnel 20 times, running under a non-admin user, 8-hour soak with the TUI idle (RSS flat),
sleep/resume (tunnel and clock behaviour), Wi-Fi drop/return, terminal resize storm, and one full
pair→approve→exec→revoke cycle timed end-to-end.

---

## 14. Performance budgets

| Path | Budget |
|---|---|
| Cold start → tunnel URL shown | < 3 s (excluding cloudflared download) |
| Unauthenticated reject (401/429) | < 100 µs CPU, no alloc of JSON |
| Signed request → routed | < 400 µs |
| `sys.info` sync call (tunnel RTT excluded) | < 5 ms |
| `fs.stat` sync call | < 10 ms |
| `exec.pwsh` spawn → first byte | < 400 ms (PowerShell startup dominates; document it) |
| TUI input → paint | < 16 ms p99; 0 frames when idle |
| Hot reload apply | < 250 ms from save |
| Memory | < 60 MiB RSS idle, < 250 MiB with 100 k audit lines and 20 jobs; no growth over 8 h soak |
| Binary size | < 12 MiB stripped (no debuginfo in release artifacts) |

---

## 15. Distribution and operations

- **Build**: `cargo build --release` with `lto="fat"`, `codegen-units=1`, `panic="abort"`; reproducible with
  a pinned toolchain; three artifacts (x86_64, aarch64, and a `.zip` with `cloudflared` pinned).
- **Signing**: Authenticode-signed binary + SHA-256 in the release notes; unsigned builds are dev-only and
  the TUI shows a warning banner. (SmartScreen on first run without signing is expected; a note in the FAQ.)
- **Install**: `winget` and `scoop` manifests, plus a portable single EXE. **Never** a Windows service, never
  an MSI that adds startup entries (T-9).
- **Licensing**: Apache-2.0 OR MIT (dual), `cargo-deny` enforces compatibility.
- **SECURITY.md**: threat model summary, disclosure address, GPG key, 90-day window, and an explicit "this
  tool exposes your machine; report auth bypasses in *this* channel" note.
- **Responsible-use stance, stated in the README and on first run**: Proxtrace is for machines you own, with
  an agent you invited, while you watch. It has no daemon mode, no persistence, and no way to hide. Forking
  those properties out is the user's choice and the project's threat model no longer applies.

---

### 15.1 Updating, reporting and removing (added in 1.1.0)

Three commands, each with one rule that is not negotiable.

**`proxtrace update`** asks GitHub for this project's newest release, downloads the `proxtrace.exe` attached to it,
compares that file against the `proxtrace.exe.sha256` published beside it in the same release, and replaces the
running program through the same `swap` the signed path uses — the old one is left beside it, renamed, and removed
by the new one on its next start. `--check` stops before replacing, `--yes` skips the single question, `--expect
HASH` names the hash yourself for a release that publishes none. The check is on the transfer and on GitHub's
record; **it is not a signature**, and the command says that at the moment it updates rather than in a footnote.
A build for a platform the release does not carry — every release here is Windows — refuses before it downloads,
because a Windows executable is not an update for a Linux or macOS build. `--from` still takes a signed manifest and
refuses without a key.

**`proxtrace report`** writes a file, and nothing else. What it holds: the version, the platform, the settings, the
sizes and names of what this app keeps, which tools are approved, how many records the session and install chains
hold, and the kinds — never the details — of the last few. What it never holds: user name, machine name, folder
name, file name, file contents, key, pairing code, session id, command line. Four tests enforce that, one of them
by putting a realistic record with a path and a secret in it and checking that neither reaches the file. The
report is shown to the person and sent by the person; the app has no channel of its own and does not want one.

**`proxtrace uninstall`** lists what it is about to delete — settings, the record, the helper, the
pins, the approvals, the per-folder policies, and the program — asks once, and deletes all of it. **The folders
that were opened to agents are not touched**, because they were never the app's: it held a path to them and
nothing more. Deleting the folder that holds a policy file is not deleting the folder the policy was for, and a
test copies a workspace, uninstalls with `--yes`, and checks the workspace byte for byte.

**Started with no arguments** — a double-click — the program prints what it is, the shortest command that opens a
folder, and the usage, and then waits for the enter key before the window closes. A console window closes the
instant the program exits, so without that wait a double-click is a flash. With no terminal attached it prints the
same thing and exits: nothing that has work to do gets held open.

**`proxtrace register`** adds the current user's `Uninstall` entry so Proxtrace appears in Settings → Apps with an
uninstall button that runs `proxtrace uninstall`. It is only ever done when asked. A program that writes itself
into the system on first run is the thing §3.3 says this one is not.

---

## 16. Roadmap, risks, and open questions

### 16.1 Milestones

| M | Scope | Exit criteria |
|---|---|---|
| **M0** | Repo skeleton, workspace, CI (fmt/clippy/deny/audit), `proxtrace-core` protocol + state machine | 95% test coverage on core, ADRs merged |
| **M1** | Tunnel supervisor, HTTP gates, `/v1/session` + `/v1/health`, TUI shell, panic hook | Doctor works; tunnel up/down/restart proven; no orphans |
| **M2** | Pairing + admission + Ed25519 signing + nonce cache + audit log | ER1–ER9 green; human admits an agent and it signs requests |
| **M3** | Built-in tools (fs, exec.pwsh, sys, proc) + policy engine + path jail + approvals | ER10–ER18 green; torture corpus 100% denied by code |
| **M4** | Custom YAML tools + hot reload + first-run gate; `px` helper client + AGENTS.md snippet | 250 ms reload; agent completes a real task end-to-end |
| **M5** | Rate-limit persistence, blacklist/pause/kill, canary, `--plain` mode, MCP bridge (polling transport), multi-agent queue | ER6/ER8/ER19/ER24 green; docs complete |
| **M6** | ConPTY interactive tools, OTLP export, hardening pass, 1.0 | Manual checklist, soak test, external audit notes published |

### 16.2 Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Spec-to-code drift on the auth path | Med | High | Invariant tests + ADRs + mutation testing + one owner per module |
| Quick Tunnel flakiness (no SLA) → user blames Proxtrace | High | Med | Explicit UI caveats, auto-restart, documented upgrade path to a named tunnel (M6+) |
| `cloudflared` supply chain | Low | High | Pinned version + baked-in checksum + refuse-on-mismatch |
| Agent prompt-injection turns a legit session hostile | **High** | High | Capability scopes, approval gates, redaction, budgets, pause in one key |
| Users approve without reading | High | High | Diffs in the approve modal, approve-always needs confirm, "review mode" where the first 10 ops always ask |
| Agent provider logs the credential | Med | Med | Short TTL, rotation, revoke-and-rotate in one keystroke |
| Windows AV flags exec/PowerShell patterns | Med | Med | Code signing, no obfuscation anywhere, transparent behaviour, FAQ |
| Scope creep into C2 territory | Low | Existential | T-9 and N1 are reviewed on every PR; the project says no in writing |

### 16.3 Open questions (decide before M3)

1. **Approval ergonomics under load** — if an agent makes 20 writes/minute, is per-op approval real security
   or theatre? Proposal: "trusted write scope" grants (a directory the human marks auto-approve for 10 min)
   to keep approvals meaningful where it matters. Needs a UX prototype.
2. **Per-tool rate limits vs per-scope budgets** — currently both; simplify to scopes only?
3. **Whether `exec.cmd` is worth the surface** — PowerShell covers it; `cmd` habits are dangerous. Lean: drop.
4. **Recycle-bin delete** — safe but slow and can fail on network drives; needs a fallback policy.
5. **Named-tunnel mode** (stable hostname + Cloudflare Access) — big UX win, requires an account. Post-1.0.
6. **MCP compatibility** — Streamable HTTP MCP wants SSE, which quick tunnels can't do; a polling-transport
   bridge is possible but non-standard. Track the spec.

---

## Appendix A. Error taxonomy

`px1.<class>.<detail>` — stable, documented, and safe to show a user. Detail strings never leak internals.

| Code | HTTP | Meaning |
|---|---|---|
| `px1.auth.missing` | 401 | No credentials presented |
| `px1.auth.bad_signature` | 401 | Any auth failure (uniform by design) |
| `px1.auth.replayed` | 401 | Nonce reuse |
| `px1.auth.expired` | 401 | Session TTL/idle exceeded |
| `px1.auth.revoked` | 403 | Human revoked; re-pair required |
| `px1.session.paused` | 403 | Paused by human or budget |
| `px1.session.busy` | 409 | An agent is already admitted/pending |
| `px1.rate.limited` | 429 | Bucket empty; honour `Retry-After` |
| `px1.rate.banned` | 403 | IP banned |
| `px1.policy.cap_denied` | 403 | Capability not granted to this session |
| `px1.policy.path_denied` | 403 | Path outside scope or on deny list |
| `px1.policy.denied` | 403 | Deny pattern (always wins) |
| `px1.policy.bad_args` | 400 | Args failed schema |
| `px1.policy.budget_exceeded` | 403 | Op/byte/time budget exhausted |
| `px1.policy.timeout` | 403 | Approval timed out (treated as deny) |
| `px1.denied.by_user` | 403 | Human denied in the TUI |
| `px1.tool.not_found` | 404 | Unknown or disabled tool |
| `px1.tool.failed` | 500 | Tool ran and failed (exit/stderr included) |
| `px1.job.not_found` | 404 | Unknown/expired job |
| `px1.proto.version_unsupported` | 400 | `v` mismatch (only helpful error) |
| `px1.proto.unknown_field` | 400 | Strict field validation |
| `px1.proto.too_large` | 413 | Body cap |
| `px1.server.overloaded` | 503 | In-flight semaphore full |

## Appendix B. Invariants

Asserted in tests, by construction where possible, and named in review checklists.

- **I-1** One process instance per user; one Job Object; one `cloudflared`; zero orphans at exit.
- **I-2** At most one session, at most one admitted agent, at most one pending admission request.
- **I-3** No code path reaches admission or capability grant without a human-originated `Intent` from the TUI.
- **I-4** No credential, signature, or pairing code appears in a URL, a log line, or an error message.
- **I-5** No tool executes before `policy::evaluate` returns `Allow`, and every execution is audit-logged
  before its first side effect (or the call is refused).
- **I-6** Every path that escapes the jail is a bug caught at the *code* level (specific error), and the
  filesystem is unchanged on denial.
- **I-7** Session id changes on every tunnel hostname change, invalidating all prior signatures.
- **I-8** Every terminal state (revoked, paused, killed) is reachable in ≤ 2 keystrokes, and `Esc Esc` works
  even when the render loop is wedged.
- **I-9** The audit chain verifies, or the TUI says it doesn't.
- **I-10** Deleting the application directory, or killing the process, restores the machine to its pre-run
  state (no services, no firewall rules, no autostart, no scheduled task).


## Extension de branche non publiée : host-exec-v1

L’autorité de fichiers du dossier reste inchangée et reste le comportement par défaut. Une autorité **distincte**,
explicitement accordée par la personne pour la session courante, peut désormais permettre un programme hors dossier.
Elle n’est ni une nouvelle racine du jail ni une permission persistante. Chaque lancement demande une approbation,
avec programme/arguments/cwd/privilège/délai visibles. La révocation invalide les demandes déjà approuvées mais pas
encore exécutées et demande l’annulation du job contrôlé. L’arrêt d’urgence révoque la session entière.

Cette autorité implique les effets possibles d’un programme du compte Windows : les permissions de fichiers fines
ne constituent pas une restriction d’un shell autorisé. Aucun accès total, courtier UAC, contrôle natif du bureau ou
intégration navigateur n’est promis. Le contrat normatif de cette extension de branche, ses limites et ses résultats
de validation sont décrits dans [HOST-EXECUTION](../docs/HOST-EXECUTION.md) et
[ACCESS-VALIDATION](../docs/ACCESS-VALIDATION.md). Les intentions restent auditées avant effet, sans arguments/sorties
susceptibles de contenir des secrets ; la signature et l’anti-rejeu px1 sont conservés.
