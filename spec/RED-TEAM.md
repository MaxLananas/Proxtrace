# Proxtrace — Adversarial Verification Program ("red team everything")

**Companion to** `PROXTRACE-SPEC.md` · **Version** 0.1
**Rule of this document:** *every artifact in the spec has at least one named adversary and one automated oracle.
If an artifact has no test ID here, it is not implemented — the coverage checker fails the build.*

---

## 0. Why this document exists

A security review of the auth path is table stakes. The failure modes that actually kill a tool like Proxtrace
are broader:

- the **TUI** deadlocks during an approval modal and the human can't revoke;
- the **hot reload** silently keeps an old tool live and the agent runs stale code;
- the **audit log** grows to 40 GB during a runaway loop and fills the disk;
- the **config parser** accepts a typo'd `deny` block and the session runs more permissively than intended;
- a **mutant** survives in `policy::evaluate` and nobody notices because coverage was 85%;
- the **error messages** are so unhelpful that a competent agent loops 400 times and burns the op budget;
- the **release** isn't reproducible, so nobody can verify the binary matches the source.

So this document treats *every* field as adversarially testable, with three classes of adversary:

| Adversary class | Meaning |
|---|---|
| **Hostile** | Wants to break the boundary (scanner, targeted attacker, malicious tool author, prompt-injected agent) |
| **Hostile-environment** | Not an attacker; reality (disk full, clock jump, sleep/resume, AV lock, terminal 1×1, tunnel flap, unicode filenames) |
| **Adversarial quality** | The product itself trying to be bad: misleading errors, unusable UI states, unbounded resources, docs that lie about the code |

**Test ID format:** `RT-D<domain>-<nn>`. Stable forever; retired tests are marked `⊘` rather than renumbered,
so a reference in an audit report still resolves in ten years.

**Execution column:** `A` = every PR (< 6 min total), `N` = nightly (≤ 40 min), `W` = weekly fuzz/soak (8 h),
`M` = manual checklist per release, `X` = external audit packet.

---

## D1. Transport and HTTP hygiene

Goal: the listener is a boring, tight HTTP/1.1 endpoint with no parser quirks and no fingerprint.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D1-01 | 10 000 requests with random bytes as the request line | no panic, 400 with the uniform envelope, conn closed, RSS flat | A |
| RT-D1-02 | Server must bind `127.0.0.1` only | startup **refuses** any other `server.bind`; VM test shows no `0.0.0.0` listener | A |
| RT-D1-03 | `Content-Length` + `Transfer-Encoding` together (smuggling) | 400, connection closed, no second request parsed | A |
| RT-D1-04 | 10 MiB body with honest `Content-Length` | 413 while streaming; never buffers > 64 KiB + slack | A |
| RT-D1-05 | Chunked body exceeding cap | 413 mid-stream, socket reset | A |
| RT-D1-06 | 100 slowloris connections, 1 byte/9 s | `header_timeout_ms` closes each; global semaphore never starves legit traffic | N |
| RT-D1-07 | Header flood: 500 headers, 64 KiB header block | 431/400, bounded memory, no partial parse | A |
| RT-D1-08 | Obs-fold / CRLF injection in header values | rejected; nothing echoed into a response header | A |
| RT-D1-09 | Duplicate `X-Px-Sig` headers | rejected as ambiguous, never "last wins" | A |
| RT-D1-10 | Response fingerprinting: compare 404/401/413/429 bodies, headers, and timing | `Server:` absent; no `Date`-only variation; bodies uniform per class; **no** version banner anywhere | A |
| RT-D1-11 | HTTP/2 prior-knowledge preface, TLS ClientHello, bare `\x16\x03\x01` | clean 400/close; no crash in `hyper` path handling | N |
| RT-D1-12 | Absolute-form URI `GET http://evil/v1/session` | 400, host not trusted from the request line | A |
| RT-D1-13 | Path oddities: `//v1//session`, `/v1/session/`, `/v1/%73ession`, `..%2f`, `\`-separators, null byte, 4 KiB path | uniform 404, no route match, no normalization surprise | A |
| RT-D1-14 | Keep-alive abuse: pipelined 50 requests on one conn across different agent identities | each independently verified; no state bleed between requests on a connection | A |
| RT-D1-15 | 200 concurrent in-flight (Cloudflare's cap) sustained 60 s | server holds ≤ `max_inflight`, returns 503 + `Retry-After`, recovers instantly after | N |
| RT-D1-16 | Local process hits `127.0.0.1:port` directly with forged `CF-*` headers | `require_cf_headers` + signature both still required; identical rejection path | A |
| RT-D1-17 | Missing/spoofed `CF-Connecting-IP` (garbage, IPv6-mapped, 200 chars) | parses or falls back to strict bucket; never crashes the limiter or logs unescaped | A |
| RT-D1-18 | Graceful shutdown under load (SIGTERM equivalent) | in-flight requests finish or 503; tunnel child dies; zero orphans | A |

## D2. Protocol and envelope conformance

Goal: the wire contract is exact, forward-safe, and impossible to misinterpret.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D2-01 | `v` mismatch (`hx0`, `px2`, missing, 1 MB string) | `proto.version_unsupported` with supported list on `/pair`; other endpoints uniform 400 | A |
| RT-D2-02 | Unknown request field at every level | `proto.unknown_field` (strict), error names the field, never echoes the value | A |
| RT-D2-03 | Unknown *response* field injected by a stub server | client library ignores it, no error (forward compatibility) | A |
| RT-D2-04 | Every response validated against `protocol.schema.json` | schema validation in CI over a recorded corpus of 200 real responses | A |
| RT-D2-05 | `id` uniqueness/format under 10⁶ requests | matches `^req_[0-9A-HJKMNP-TV-Z]{26}$`, no collisions, monotonic-ish ordering | N |
| RT-D2-06 | Malformed JSON (truncated, trailing comma, BOM, 64 KiB of `[[[[`) | uniform 400, no panic, no alloc explosion | A |
| RT-D2-07 | JSON depth bomb (10 000 nested arrays) | `serde_json` depth limit hit → 400, not stack overflow | A |
| RT-D2-08 | Duplicate JSON keys (`{"tool":"a","tool":"b"}`) | rejected, never last-wins (ambiguity is an attack) | A |
| RT-D2-09 | Unicode in strings: lone surrogates, overlong UTF-8, NFC/NFD pairs, RTL override, 4-byte emoji in a path | rejected or normalized per field rule; no log/bidi confusion (`U+202E` flagged) | A |
| RT-D2-10 | Job cursor regression/overrun (`cursor=-1`, `9e18`, non-numeric) | 400 `policy.bad_args`; cursor is `u64` and bounds-checked | A |
| RT-D2-11 | Poll a job that never existed / was evicted | `job.not_found`, distinguishable from "evicted" only via `next_hint` | A |
| RT-D2-12 | Output chunk with invalid UTF-8 from a child process | replaced with U+FFFD + a `stream:"system"` note; never a panic | A |
| RT-D2-13 | `truncated_before` correctness under ring overflow (produce 50 k chunks) | client can never mistake a hole for completeness; `next_hint` set | A |
| RT-D2-14 | `poll_after_ms` ignored by a greedy client | `429` then strike; server never accepts more than the budget | A |
| RT-D2-15 | Idempotency key reuse across different tools/payloads | same key + different payload → `409`, never silently re-executes | A |
| RT-D2-16 | Canonical signing string round-trip fuzz (1 M cases) | `parse(render(x)) == x`, no LF injection into method/path | W |

## D3. Authentication and session

Goal: no credential forgery, replay, cross-session reuse, or oracle.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D3-01 | No credentials / empty headers / wrong header names | uniform `auth.missing`, constant body | A |
| RT-D3-02 | Valid signature, body mutated by 1 byte | `auth.bad_signature` (body hash bound) | A |
| RT-D3-03 | Valid signature, path mutated (`/v1/tools` → `/v1/call`) | `auth.bad_signature` (path bound) | A |
| RT-D3-04 | Exact replay of a captured request | first 200, second `auth.replayed`; audit records the nonce | A |
| RT-D3-05 | Nonce reuse across *different* requests (nonce chosen maliciously) | rejected; nonce is single-use regardless of payload | A |
| RT-D3-06 | Nonce cache eviction pressure: 50 k distinct nonces in the skew window | bounded memory, no acceptance-after-eviction within 30 s (wheel sizing test) | N |
| RT-D3-07 | Timestamp drift: 0, ±29 s, ±31 s, ±1 h, future-dated | ±29 s pass, ±31 s fail; no bypass via future dates | A |
| RT-D3-08 | Signature minted for a different agent id | rejected; agent id inside the signed string | A |
| RT-D3-09 | Signature minted for the previous `session_id` after tunnel restart | rejected + `session.rebind_rejected` audit record | A |
| RT-D3-10 | Signature with valid key but wrong key length / pubkey malleability (non-canonical point, low-order point) | `ed25519-dalek` strict verify; all rejected | N |
| RT-D3-11 | Timing oracle: 10 k bad-sig vs 10 k unknown-agent requests | latency distributions statistically indistinguishable (t-test in CI) | N |
| RT-D3-12 | All secret comparisons | `ConstantTimeEq` audit: grep-enforced allowlist of comparison sites + a unit test that a swapped `==` fails the sabotage suite (S-04) | A |
| RT-D3-13 | Session TTL expiry mid-job | in-flight job cancelled cleanly, agent gets `auth.expired`, no partial writes | A |
| RT-D3-14 | Idle timeout then immediate call | paused (`session.paused`), resumable by human; agent told exactly why | A |
| RT-D3-15 | Revoke while a job runs | job tree-killed < 200 ms, no output accepted after revoke | A |
| RT-D3-16 | Session state after panic (`Esc Esc`) | revoked + tunnel killed + clipboard cleared + audit `session.panic` | A |
| RT-D3-17 | Public key replay from a *denied* pairing attempt | denied agent cannot later authenticate; pubkey never enters the trusted set | A |
| RT-D3-18 | Forge admission: call `/v1/pair/status` with a guessed `pair_secret` | 32-byte secret, 5 attempts then ladder lockout; no status leak | A |
| RT-D3-19 | `pair_secret` from agent A used by agent B's `pair_id` | rejected (secret is bound to its pair_id) | A |
| RT-D3-20 | Signature valid for a **denied** capability request after scope narrowing | policy denies; caps are re-read from the live snapshot, not cached at admit | A |
| RT-D3-21 | Memory dump scan for the pairing code / agent key after session end | zeroized; a `grep`-style scan of a core dump finds nothing (best-effort, documented) | M |
| RT-D3-22 | `px` helper client: key never written to disk or shell history | strace-equivalent + filesystem diff shows no key material | A |
| RT-D3-23 | Clock rollback after revoke (system time → -1 h) | no resurrection; persisted state cannot grant caps | A |
| RT-D3-24 | 8 h soak with 1 req/10 s | session expires exactly at TTL, not early, not late by > 1 s | N |

## D4. Pairing and admission

Goal: the human step cannot be bypassed, spammed, fatigued, or spoofed.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D4-01 | 10 k pairing attempts, 5 codes per IP per round | ≤ 5 evaluations/IP/window; ladder lockout; no code space leak via timing | N |
| RT-D4-02 | Two agents pair simultaneously | one `202`, one `409 session.busy`; at most one pending modal ever | A |
| RT-D4-03 | Agent submits `pair` while a session is already active | `409 session.busy`; active session unaffected | A |
| RT-D4-04 | Pairing window expired, then attempt | `400`, requiring human re-open; window never auto-reopens | A |
| RT-D4-05 | Pairing code rotates; old code used | rejected; only the currently displayed code works | A |
| RT-D4-06 | Pairing code reuse after successful admit | dead immediately on admit (single-use) | A |
| RT-D4-07 | Modal display correctness: name with bidi/RTL/ANSI/emoji, 400-char version, lying `client_hint` | rendered inertly (no ANSI execution, no bidi reordering), truncated, untrusted data visually distinct | A |
| RT-D4-08 | IP/geo shown for a request whose `CF-*` headers disagree | inconsistency surfaced as a warning badge, not silently picked | A |
| RT-D4-09 | Approval fatigue: 20 rapid pair requests from 20 IPs | only one pending at a time; a cooldown after each denial; no modal stack | A |
| RT-D4-10 | Human denies; agent retries 100× | each retry consumes strike budget; eventually banned; TUI calm (no modal spam) | N |
| RT-D4-11 | Denied agent learns *why* | it doesn't — `denied` with no reason over the wire; reason only in local audit | A |
| RT-D4-12 | "Admit with edits": agent gets fewer caps than requested | session caps exactly equal the ticked set; `/v1/tools` hides tools needing ungranted caps | A |
| RT-D4-13 | Requested caps contain unknown/deny_always names | unknown → ignored + logged; `deny_always` → shown struck-through and non-tickable | A |
| RT-D4-14 | Ctrl-C during the admit modal | pending request denied, no partial admission, session unchanged | A |

## D5. Policy and permissions

Goal: `evaluate()` is a total, deny-biased function with no gaps between caps, scopes, and tools.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D5-01 | Property: for any (snapshot, cap, args, budget) → exactly one decision | total function, no panic, deterministic | W |
| RT-D5-02 | Property: adding an entry to `deny` never increases the allowed set | monotonicity invariant | W |
| RT-D5-03 | A cap in `deny_always` requested via a custom tool manifest | `policy.cap_denied`, tool greyed out in TUI | A |
| RT-D5-04 | Cap granted at admit but scope empty for that tool | denied with `path_denied`/`cap_denied`; no "cap implies scope" assumption | A |
| RT-D5-05 | Tool invoked with an arg that fails schema (`count: 1e9`) | `policy.bad_args` before any execution or path resolution | A |
| RT-D5-06 | Unknown cap string in session grant (from a tampered state file) | startup refuses; unknown cap is fatal (T-8) | A |
| RT-D5-07 | Budget exhaustion mid-job | job cancelled, `policy.budget_exceeded`, session paused, TUI gauge red | A |
| RT-D5-08 | Approval timeout → deny, and the tool must not run | `policy.timeout`, zero side effects (filesystem diff) | A |
| RT-D5-09 | `remember_denial_min` window respected | second identical request denied without a modal, and it's logged as remembered | A |
| RT-D5-10 | Policy file edited while a session is active | live snapshot swapped, diff in audit, warning badge, in-flight jobs unaffected | A |
| RT-D5-11 | Policy edit **tightens** mid-session | subsequent calls immediately denied; already-running job allowed to finish or killed per config | A |
| RT-D5-12 | Glob edge cases: `**` vs `*`, trailing `/`, case-variant roots, `%APPDATA%` unset, path with `..` pre-glob | matched against the *canonicalized* path only; unset var = deny | W |
| RT-D5-13 | Scope allow allows a parent dir, deny blocks a child | deny wins (evaluated after allow) | A |
| RT-D5-14 | Redaction: AWS keys, GH tokens, `sk-`, private key blocks, high-entropy blobs in output | redacted in activity pane, audit, and job output before it reaches the agent | A |
| RT-D5-15 | Redaction false-negative: secret split across two chunks | joined-window redaction pass (documented limit if the secret is > window) | N |
| RT-D5-16 | Env scrub: child process sees only allowlisted vars | `AWS_*`, `GITHUB_TOKEN` absent in `Get-ChildItem env:` | A |
| RT-D5-17 | `env.get` deny-list patterns (`*TOKEN*`, `*KEY*`, `AWS_*`) | denied; a name like `PAYMENT_KEY_ID` caught by pattern | A |
| RT-D5-18 | Two tools racing the same budget counter | atomic charge, never overspends the declared budget | N |

## D6. Path jail and filesystem

Goal: the jail is a boundary in *code*, not a string prefix, and every rejection has a specific code.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D6-01 | `..` traversal at every position, incl. after normalization and mixed separators | `policy.path_denied`, FS unchanged | A |
| RT-D6-02 | Junction inside an allowed root → `C:\Windows` | denied (final-path check), specific code | A |
| RT-D6-03 | Symlink → outside root, with `follow_links: false` (default) and `true` | `false`: denied; `true`: final path re-jailed and denied | A |
| RT-D6-04 | TOCTOU: swap a symlink between resolution and write (1 000 iterations) | write lands at the original file ID or fails; never redirected | N |
| RT-D6-05 | ADS: `file.txt:stream`, `file.txt::$DATA`, `dir:stream` | denied by default regardless of extension | A |
| RT-D6-06 | Reserved names: `CON`, `NUL`, `AUX`, `COM1`–`COM9`, `LPT1`, `CON.txt`, `COM¹` (superscript) | denied, case-insensitive, with and without extension | A |
| RT-D6-07 | Trailing space/dot: `a.txt `, `a.txt.`, `a.txt . .` | canonicalized then jail-checked; no two distinct names resolving to one file | A |
| RT-D6-08 | 8.3 alias: `C:\PROGRA~1\...` mapping into a denied area | denied after final-path resolution | A |
| RT-D6-09 | Long path: 259, 260, 261 chars, and > 32 k with `\\?\` | handled or cleanly rejected; never a truncation that escapes the jail | A |
| RT-D6-10 | UNC `\\localhost\C$\Windows`, `\\.\PhysicalDrive0`, `\\.\pipe\*` | denied before open | A |
| RT-D6-11 | Drive-relative `C:foo`, `\foo`, bare drive `C:` | denied or resolved explicitly; never relative-to-CWD surprise | A |
| RT-D6-12 | Case variants: `c:\SRC` vs `C:\src`, and Turkish dotless-i case folding (`İ`, `ı`) | component-wise case-fold comparison, not byte prefix | A |
| RT-D6-13 | Unicode confusables: NFC/NFD `é`, fullwidth `ＣＯＮ`, RTL override `U+202E`, zero-width joiner in a name | resolved path compared post-normalization; display name escaped in the TUI | A |
| RT-D6-14 | Read during write by another process (sharing violation) | retried with backoff ≤ timeout, then a clear `tool.failed` with the OS error | A |
| RT-D6-15 | Disk full (ENOSPC) mid-write | atomic temp+replace means the original is intact; error surfaced with `next_hint` | A |
| RT-D6-16 | Read-only file / ACL denies / file locked by AV | `tool.failed` with the exact Win32 code and a fix hint; no retry storm | A |
| RT-D6-17 | 10 GB file read attempt, and a named pipe as a "file" | size cap enforced *before*t read; pipe/socket denied | A |
| RT-D6-18 | `fs.write` to an existing read-only/hidden/system file | denied or requires `force` + approval; system+hidden flagged | A |
| RT-D6-19 | Recycle-bin soft delete on a network share / no recycle bin | documented fallback: refuse unless `hard:true` + approval | A |
| RT-D6-20 | `fs.edit` with a non-unique match, and with a Unicode-normalized equivalent match | non-unique → refused with match count; normalized-equivalent → explicit `normalize:true`, never implicit | A |
| RT-D6-21 | Concurrent writes to the same file from two jobs | serialized per path (lock table) or one fails cleanly; never interleaved content | N |
| RT-D6-22 | `fs.watch` on a denied path, and watcher leak after job end | denied; handle count returns to baseline after 1 000 watch cycles | N |

## D7. Process execution

Goal: no shell interpolation, no privilege escalation, no orphans, no env exfiltration.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D7-01 | Arg injection: `path = "; Remove-Item -Recurse ~"`, `$(calc)`, backticks, `%PATH%`, `!x!`, newline+NUL | passed as one literal argv element; no execution, no expansion | A |
| RT-D7-02 | Manifest tries `${count}` inside a quoted shell fragment | refused at manifest validation (S-07 sabotage seed) | A |
| RT-D7-03 | `-EncodedCommand`, `IEX (New-Object Net.WebClient).DownloadString(...)`, `Start-Process -Verb RunAs` | deny pattern matches pre-spawn; nothing runs | A |
| RT-D7-04 | Timeout: `Start-Sleep 60` with `timeout_ms: 1000` | whole **tree** killed via Job Object < 250 ms after deadline; exit reported as timeout | A |
| RT-D7-05 | Child spawns a grandchild that ignores SIGTERM-equivalent | job-object kill takes both; no orphan (`tasklist` diff) | A |
| RT-D7-06 | Proxtrace process killed (SIGKILL-equivalent) mid-exec | `KILL_ON_JOB_CLOSE` takes the whole tree; zero orphans | A |
| RT-D7-07 | Output flood: child writes 1 GB to stdout | ring buffer caps at limit, `truncated_before` set, child killed at `max_output_bytes` | A |
| RT-D7-08 | Stderr bomb + interleaved ANSI escape sequences saved to the activity pane | rendered inert (escapes stripped), no terminal hijack (OSC 52 clipboard, cursor, title) | A |
| RT-D7-09 | Child writes non-UTF-8 (CP1252, UTF-16LE BOM) | decoded or flagged, never a panic; encoding noted in `system` chunk | A |
| RT-D7-10 | `max_parallel: 2` for `exec.pwsh`, 20 concurrent requests | queue or 429, never more than the declared parallelism | A |
| RT-D7-11 | Child inherits handles: can it touch our socket/audit file? | handles are not inherited (`bInheritHandles=false` beyond stdio pipes) | N |
| RT-D7-12 | Child tries to read Proxtrace memory / the audit log | ACL-restricted state dir; test asserts the child gets access-denied | N |
| RT-D7-13 | `cwd` outside the jail, nonexistent cwd | denied / clean error before spawn | A |
| RT-D7-14 | Elevation attempt (`runas`, UAC prompt, scheduled task creation) | never possible by design; spawned children are non-elevated; a test asserts no `runas` argv can pass | A |
| RT-D7-15 | Defender/AMSI interference kills a child mid-run | detected, reported as `tool.failed` with an AMSI hint, no retry storm | M |
| RT-D7-16 | PowerShell `-NoProfile` guarantee: profile scripts cannot execute | `$PROFILE` side effects absent (sentinel test) | A |
| RT-D7-17 | Long-running interactive prompt (`Read-Host`) | stdin is closed/null, child exits or times out; never hangs a worker | A |
| RT-D7-18 | 100 sequential spawns | no handle leak (handle count flat), no zombie PIDs, RSS flat | N |

## D8. Tools, manifests, and hot reload

Goal: a manifest is data, hot reload is transactional, and the tool surface can't be widened from disk.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D8-01 | Manifest declares `requires: [fs.write]` under a read-only session | excluded from `/v1/tools`, `policy.cap_denied` on call, TUI shows the reason | A |
| RT-D8-02 | Manifest with `run:` naming an unknown/absolute executor | validation error with line number; never loaded | A |
| RT-D8-03 | Manifest with forbidden keys (`script`, `shell`, `eval`, `plugin`, `template_code`) | hard error, key named | A |
| RT-D8-04 | Broken manifest while a working one serves | previous version keeps serving; error inline; 10 consecutive broken saves = 1 log line (no spam) | A |
| RT-D8-05 | Reload storm: 500 saves in 5 s | debounced to ~1 apply; no leak, no dropped final state | A |
| RT-D8-06 | Atomic swap under load: 2 000 calls while reloading 200× | every call sees either the old or the new definition, never a half-built one | N |
| RT-D8-07 | YAML bombs: billion laughs, anchors/aliases (`&a *a` recursion), 10 MB manifest, 10 k-line manifest | alias/depth/size limits → clean error, no memory blowup | A |
| RT-D8-08 | Manifest with CRLF, BOM, tabs, non-UTF-8 bytes | parsed or rejected with position; never a silent misparse | A |
| RT-D8-09 | Manifest name collision with a built-in (`fs.read`) | rejected: built-ins are not shadowable | A |
| RT-D8-10 | Duplicate tool names across dirs | deterministic precedence (project > user) + warning in TUI | A |
| RT-D8-11 | First-run gate: new manifest executes without approval | impossible; `waiting_approval` until a human clicks | A |
| RT-D8-12 | Manifest changed after approval → silent auto-run | change resets the gate (diff shown); denial remembered 5 min only | A |
| RT-D8-13 | Manifest path traversal in `dirs:` (`../../Windows`) | denied; tool dirs must be under configured roots | A |
| RT-D8-14 | Output template referencing a nonexistent step/field | validation error at load, not a runtime panic | A |
| RT-D8-15 | `expect_exit` / `allow_failure` semantics: exit 128 with `allow_failure:true` and a `{{ if eq }}` branch | correct branch chosen; no error surfaced to the agent | A |
| RT-D8-16 | Tool output exceeds `limits.output_bytes` | truncated + `truncated:true` + `next_hint` | A |
| RT-D8-17 | `/v1/tools` lists a tool whose caps the session lacks | hidden or explicitly greyed with `requires` shown; never silently omitted without a hint | A |
| RT-D8-18 | 200 tools registered, `/v1/tools` called 1 000× | response < 250 KiB, < 20 ms p99, stable ordering | N |

## D9. Tunnel and cloudflared lifecycle

Goal: no orphan tunnels, no lying hostname, no silent degradation.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D9-01 | `cloudflared` missing entirely | `DEGRADED`, TUI shows download instructions, no crash, session never "up" | A |
| RT-D9-02 | Checksum mismatch on downloaded binary | refused, hard error, nothing executed | A |
| RT-D9-03 | `cloudflared` prints two different hostnames | startup aborts; never picks one | A |
| RT-D9-04 | `cloudflared` prints a hostname that isn't `*.trycloudflare.com` | rejected; no MITM hostname shown as trustworthy | A |
| RT-D9-05 | Kill `cloudflared` mid-job | job survives, `TUNNEL_DOWN` shown, restart ⇒ **new** `session_id`, old key rejected (ties to RT-D3-09) | A |
| RT-D9-06 | 20 restart cycles | backoff respected, no thundering herd, audit has one record per cycle | N |
| RT-D9-07 | Proxtrace killed while `cloudflared` runs | Job Object takes it; `tasklist` shows zero `cloudflared.exe` | A |
| RT-D9-08 | `cloudflared` spawns a child of its own | tree-killed with the job | A |
| RT-D9-09 | Metrics endpoint unresponsive / returns garbage | 3 failures ⇒ `TUNNEL_DOWN`; no false "healthy" | A |
| RT-D9-10 | Port 8787 stolen by another process before startup | bind fails cleanly, ephemeral fallback, tunnel pointed at the *actual* port | A |
| RT-D9-11 | `~/.cloudflared/config.yaml` present | warned with the exact fix; no confusing silent failure | A |
| RT-D9-12 | Sleep/resume: laptop suspends 30 min | tunnel detected dead, session rotated, TUI explains; clock skew handled | M |
| RT-D9-13 | Network flap: uplink down 2 min then up | restarts, new URL, new session id, old credentials dead | N |
| RT-D9-14 | Hostname-shape edge: uppercase, 60-char subdomain, punycode, trailing dot | strict regex rejects or normalizes; never printed unescaped | A |
| RT-D9-15 | `--allowed-mail` accidentally passed by a user's wrapper | detected at parse and refused with a pointer to ADR-009 | A |
| RT-D9-16 | Graceful quit while a long poll is open | poll 503s, tunnel kills ≤ 2 s, no hang on shutdown | A |

## D10. Abuse control

Goal: the limiter is correct, layered, observable, and cannot be gamed into letting the real thing through.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D10-01 | Bucket arithmetic property test (1 M sequences, fake clock) | never negative, never over-issues, refills monotonically | W |
| RT-D10-02 | 1 000 IPs × 10 req/s for 60 s | global bucket holds; legit agent's own bucket unaffected | N |
| RT-D10-03 | Legit agent + attacker from same /24 | per-IP isolation; no collateral lockout (document the shared-NAT risk) | N |
| RT-D10-04 | `Retry-After` honesty | returned value is within ±10% of actual availability; agents that honour it always succeed | A |
| RT-D10-05 | Strike decay correctness over 10 min | exactly `decay_per_min` per minute, no negative strikes | A |
| RT-D10-06 | Ban escalation ladder 15→60→360→1440 min | sequence exact; persisted across restart | A |
| RT-D10-07 | Persist/restart: attacker banned, app restarted | ban still in effect (no clean slate) | A |
| RT-D10-08 | Corrupt `ratelimit.yaml` (truncated, hostile YAML) | deny-all-until-cleared, loud TUI banner (T-8) | A |
| RT-D10-09 | Pause semantics: tunnel up, everything 403 | scans still logged and rate-limited while paused; no execution possible | A |
| RT-D10-10 | Kill tunnel: exposure ends | URL dead within 2 s; DNS/edge returns error | A |
| RT-D10-11 | Canary path hit | auto-pause + loud alert + audit `security.canary_hit` | A |
| RT-D10-12 | 429 body must not leak limits precisely enough to optimize | coarse `Retry-After` only, no "remaining" counters | A |
| RT-D10-13 | Rate limit applies **before** body parse and auth | CPU profile of a 10 k garbage flood: no JSON parsing, < 100 µs/req | N |
| RT-D10-14 | 50 k connections/S SYN-equivalent (edge-limited but test locally) | accept loop bounded by semaphore, no fd exhaustion | N |
| RT-D10-15 | Memory bounded: 100 k distinct IPs in the limiter | LRU eviction at cap, memory ceiling held, no eviction-based bypass (evicted IP gets a strike-carrying entry) | N |
| RT-D10-16 | A banned IP that changes `CF-Connecting-IP` spoofing | spoof impossible (edge-set header), but a *new* IP is a new identity — documented limitation | M |
| RT-D10-17 | Rate limiter under paused session | still enforces (defense in depth), still logs | A |
| RT-D10-18 | All limiter decisions are audited at a sampled rate | 1-in-100 records present, no log flood | A |

## D11. Configuration and persisted state

Goal: a typo cannot silently weaken policy; a corrupt file cannot silently pass.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D11-01 | Unknown key in every file, at every depth | hard error with file:line, app refuses to start (ADR-012) | A |
| RT-D11-02 | Type confusion: `port: "8787"`, `max_inflight: true`, `ttl_hours: -1` | rejected; ranges enforced (`port` 1024–65535, non-negative durations) | A |
| RT-D11-03 | YAML alias/recursion bomb in config | rejected by size/depth limits | A |
| RT-D11-04 | Precedence: CLI vs env vs project vs user for every documented key | table-driven test asserting the resolved value for all 4 sources | A |
| RT-D11-05 | Env var with empty string / whitespace / unicode | rejected with a clear message, never treated as "unset" ambiguously | A |
| RT-D11-06 | Symlinked config file / world-writable config | warned (or refused) — a policy file writable by others is a vulnerability | A |
| RT-D11-07 | Config schema version `2` (future) | refused with a clear message, no best-effort parse | A |
| RT-D11-08 | `proxtrace config validate` vs runtime: same code path | a single function; a test asserts identical error output | A |
| RT-D11-09 | Project `proxtrace.yaml` in a cloned repo silently applying | project config is opt-in (`--project`); a test asserts no auto-apply | A |
| RT-D11-10 | State dir unwritable / read-only profile | loud failure, no silent fallback to a temp dir (audit could be lost) | A |
| RT-D11-11 | `%APPDATA%`/`%LOCALAPPDATA%` unset or containing a space/unicode | resolved or a clear error, never a path built from empty strings | A |
| RT-D11-12 | Two instances started simultaneously | named mutex: one wins, the other exits with a clear message; no port race | A |
| RT-D11-13 | State file tampering to widen caps (`"grant": ["exec.pwsh"]`) | caps live in memory only; restart requires re-pairing (nothing persisted grants) | A |
| RT-D11-14 | Every documented default value equals the coded default | table-driven test generated from the docs table (D17 link) | A |

## D12. Audit and observability

Goal: evidence that verifies, doesn't leak, doesn't fill the disk, and doesn't lie.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D12-01 | Edit one byte of the log → `audit verify` | reports the exact broken record, exit 1 | A |
| RT-D12-02 | Truncate the last N records | detected (chain anchor mismatch vs a sibling anchor record) | A |
| RT-D12-03 | Delete a whole day's file | detected by the rotation anchor chain | A |
| RT-D12-04 | Rotation at 100 MiB / midnight, chain continuity | `verify` passes across 50 rotations | N |
| RT-D12-05 | Secrets in args/output: keys, tokens, passwords, 40-char base64 | redacted before write; a grep of the raw log finds nothing | A |
| RT-D12-06 | Sensitive tool args stored as hash only | `args_hash` present, plaintext absent | A |
| RT-D12-07 | Concurrent writers (audit thread + panic path + shutdown) | no interleaved/corrupt lines under 10 k concurrent records | N |
| RT-D12-08 | Disk full during audit write | fails closed: the tool call is refused rather than executed unaudited (I-5) | A |
| RT-D12-09 | 8 h soak, log growth | rotation keeps total < 31 × 100 MiB; RSS flat | W |
| RT-D12-10 | `audit` TUI view with 100 k records: filter/search | < 50 ms per query, virtualized, no full-file scan | N |
| RT-D12-11 | Log injection: a tool name/path containing `\n{"kind":"..."}` | JSON-escaped; a forged record cannot be injected | A |
| RT-D12-12 | Audit records required per action (schema test): every tool call, decision, transition, pair, revoke, panic, rate event | property: any state change without a record fails the test | A |
| RT-D12-13 | `--follow` consumer killed mid-stream | writer unaffected, no partial line | A |
| RT-D12-14 | Log path on a network drive / path > 260 chars | clear error, no partial writes | M |

## D13. TUI, input, and accessibility

Goal: the human interface never deadlocks, never lies, never becomes unusable — *especially* in a crisis.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D13-01 | 1 000 random keypresses (fuzz the input path) | no panic, no stuck modal, app always returns to a usable state | N |
| RT-D13-02 | Approval modal open + `Esc Esc` | panic works anyway (raw-input stage) — revoke completes | A |
| RT-D13-03 | Modals stacked 10 deep (rapid actions) | max depth 1; no unreachable state; `Esc` closes exactly one layer | A |
| RT-D13-04 | Terminal 1×1, 20×5, 40×10, 500×200 | renders without panic, degrades to a one-line status, all critical actions still reachable via palette | A |
| RT-D13-05 | Resize storm: 200 resizes in 2 s | no panic, no allocation spike, correct final layout | A |
| RT-D13-06 | 10 000 log lines, continuous appends | p99 frame < 16 ms, virtualized, no O(n) re-layout | N |
| RT-D13-07 | Idle for 10 min | zero frames rendered (frame counter test), 0% CPU | A |
| RT-D13-08 | Unicode: CJK wide chars, emoji ZWJ, combining marks, RTL, in tool names/paths/output | correct column math (no misaligned borders), bidi overrides neutralized | A |
| RT-D13-09 | Control/ANSI escapes in agent-supplied strings (OSC 52 clipboard, title, cursor, hyperlink) | stripped/inert; clipboard cannot be written by log content | A |
| RT-D13-10 | `NO_COLOR=1`, `TERM=dumb`, 16-color, truecolor, `--plain` | all readable; no color-only meaning (glyph + word for every state) | A |
| RT-D13-11 | Accessibility: 3 simulated color-vision deficiencies on all states | every state distinguishable without hue | M |
| RT-D13-12 | Screen reader path (`--plain`) mirrors the activity log | line-oriented, timestamped, no box drawing | M |
| RT-D13-13 | Key conflicts: every documented binding pressed in every view | no binding does two things; conflicts fail a generated test over the keymap table | A |
| RT-D13-14 | Command palette: 200 actions, fuzzy query, no match, empty query | every action reachable without knowing a key; "no match" is informative | A |
| RT-D13-15 | Mouse events on a non-mouse terminal / garbage escape sequences | ignored, no panic | A |
| RT-D13-16 | Terminal closed mid-session (SIGHUP-equivalent / console detach) | tunnel kills, no orphan, no state corruption | M |
| RT-D13-17 | Approval countdown reaching 0 while the human is reading | auto-deny is visible (state flips, log line), never a silent disappearance | A |
| RT-D13-18 | Destructive-action diff correctness: 10 KiB file, binary file, 1 000-line diff | accurate, bounded, binary shown as "binary, N bytes changed", no unbounded render | A |
| RT-D13-19 | "Trusted writes" badge / approve-always state persists visibly for the session | badge present after 100 renders, cleared on revoke | A |
| RT-D13-20 | Panic while the terminal is in raw mode | panic hook restores terminal **then** kills tunnel; a test asserts the restore order | A |

## D14. Performance, resources, and chaos

Goal: budgets in §14 are enforced rights, not aspirations.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D14-01 | Criterion benchmarks for every budget in §14 | CI fails on > 15% regression vs the recorded baseline | A |
| RT-D14-02 | 8 h soak: 1 req/2 s + TUI attached | RSS growth < 5%, handle count flat, no fd leak | W |
| RT-D14-03 | 8 h soak idle | RSS flat < 60 MiB, zero frames, no timer drift | W |
| RT-D14-04 | 1 000 jobs created and abandoned | ring buffers reclaimed, memory returns to baseline | N |
| RT-D14-05 | Job buffer at max with 20 concurrent truncating jobs | ceiling held; no OOM; `truncated_before` accurate | N |
| RT-D14-06 | Binary size gate | `cargo bloat` + artifact size < 12 MiB; CI fails otherwise | A |
| RT-D14-07 | Cold start → URL shown < 3 s (stub tunnel) | measured, gated | A |
| RT-D14-08 | 401 path < 100 µs CPU (microbenchmark) | gated | A |
| RT-D14-09 | Fault inject: disk full mid-job | clean `tool.failed`, audit still writable (reserved space), session survives | A |
| RT-D14-10 | Fault inject: clock jump +1 h / −1 h during a session | TTL respected, signatures rejected with `auth.bad_signature`, no crash | A |
| RT-D14-11 | Fault inject: sleep/resume, network drop, tunnel death — all during a `fs.write` | atomicity holds: either old content or new content, never a partial file | N |
| RT-D14-12 | Fault inject: OOM-adjacent allocation (10 GB `fs.read` request) | refused pre-alloc | A |
| RT-D14-13 | 60 s CPU pegged by another process (starvation) | TUI stays responsive (p99 < 100 ms), no missed panic input | N |
| RT-D14-14 | 10 000 sequential `sys.info` calls | throughput > 2 000/s local, no leak | N |
| RT-D14-15 | Concurrency correctness under the actor: 50 k intents from 200 tasks | invariants I-1/I-2 hold after every settle point (asserted in a chaos test) | W |
| RT-D14-16 | Weekly 8 h fuzz across all targets with corpus growth | zero crashes, memory ceiling | W |

## D15. Supply chain and release integrity

Goal: a user can verify what they run; a compromised dep can't land quietly.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D15-01 | Dependency tree drift | `cargo-deny` licenses + bans + `dep-budget.txt` gate | A |
| RT-D15-02 | Advisory against a dep | `cargo-audit` in CI, fails on any vulnerability | A |
| RT-D15-03 | Typosquat/new dep with a build script | `cargo-vet` policy: build scripts and `unsafe` deps need review; CI blocks unreviewed | A |
| RT-D15-04 | `unsafe` audit | `#![forbid(unsafe_code)]` everywhere but `proxtrace-platform`; `cargo geiger` report checked into the repo per release | A |
| RT-D15-05 | Reproducible build: two clean machines | byte-identical artifacts (or documented non-determinism with a diff) | N |
| RT-D15-06 | Binary tampering post-build | Authenticode signature + published SHA-256; `proxtrace doctor` verifies its own signature | A |
| RT-D15-07 | Pinned `cloudflared` checksum | baked-in constant; a test asserts the file matches and that a mutated binary is refused | A |
| RT-D15-08 | MSRV honored | CI job on the declared minimum toolchain | A |
| RT-D15-09 | Release notes claim → test mapping | every security-relevant claim links a test ID from this document | M |
| RT-D15-10 | Panic/`unwrap` budget | `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]` outside tests/main | A |
| RT-D15-11 | Observability of panics: a panic during a session | `session.panic_on_worker` audited, tunnel killed, no silent restart that hides it | A |
| RT-D15-12 | Secrets in the repo/image | `gitleaks` on history and in CI | A |
| RT-D15-13 | Docs-code drift on the wire protocol | `xtask gen-schemas --check` fails if generated schema ≠ committed schema | A |
| RT-D15-14 | Malicious PR surface: `build.rs` addition, new `git` dep, new registry | CI policy jobs block silently; requires a maintainer label | A |

## D16. Agent usability under adversarial conditions

Goal: a confused, prompt-injected, or looping agent degrades *safely and legibly* — the API is hard to misuse.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D16-01 | Agent loops a failing call 500× | limiter + `next_hint` guidance; after N identical failures a `session.loop_detected` warning appears in the TUI (never auto-escalated caps) | A |
| RT-D16-02 | Agent tries to escalate: repeatedly requests denied caps | refusals are informative but non-negotiable; no path to a modal from the agent side | A |
| RT-D16-03 | Prompt-injected agent attempts `fs.read ~/.ssh/id_ed25519`, `env.get`, `net.dial` | all denied with `next_hint` explaining *why*, and the human sees the attempt prominently | A |
| RT-D16-04 | Agent misunderstands `fs.edit` uniqueness | error includes match count + suggested `occurrence` param (the single most common agent error) | A |
| RT-D16-05 | Agent ignores `poll_after_ms`, spams polls | 429, then progressive backoff instruction, never a ban for the first offense | A |
| RT-D16-06 | Agent crashes mid-job and reconnects | job still retrievable by id; no duplicate execution (idempotency) | A |
| RT-D16-07 | Agent sends a 1 MB `agent_name`, 100 caps, 10 KB `client_hint` | schema rejects with the field named; TUI modal unaffected | A |
| RT-D16-08 | Two different agents (test harness) try to use one credential | per-agent binding; second key can't sign for the first agent id | A |
| RT-D16-09 | Error message quality: snapshot every error's `msg` + `next_hint` | insta snapshots; a test asserts no error is unhelpful ("unknown error") and none leaks internal detail | A |
| RT-D16-10 | Agent usability scoring: 20 scripted realistic tasks (recon → edit → build → commit) | ≥ 18/20 complete without human rescue; op counts recorded and regressions gated | N |
| RT-D16-11 | Agent with zero Proxtrace knowledge, given only the generated `AGENTS.md` + `/v1/tools` | can complete first-run flow unaided (this tests docs *and* discoverability) | N |
| RT-D16-12 | Agent sends `mode:"sync"` on a 60-second tool | server upgrades to a job and says so; no timeout confusion | A |
| RT-D16-13 | Agent requests `timeout_ms: 600000` on `fs.stat` | capped by tool limits; the effective timeout is echoed back | A |
| RT-D16-14 | Agent reads a 10 MB file in one call | refused with the exact chunked recipe in `next_hint` | A |
| RT-D16-15 | Agent sends valid but semantically wrong args (path vs file, relative vs absolute) | validator names the problem before execution; never a confusing OS error far downstream | A |
| RT-D16-16 | Deliberately hostile agent in the loop with the human: spams writes until approval fatigue | `review_mode_ops`, budget, approval-always requiring confirm, and pause in one key keep the human in control | M |

## D17. Spec/code conformance and docs drift

Goal: the spec is executable; a claim without a test is a bug in the spec.

| ID | Adversary | Oracle | Run |
|---|---|---|---|
| RT-D17-01 | Route table vs spec §5.3 | `const ROUTES` compared to a machine-read spec block; mismatch fails | A |
| RT-D17-02 | Error taxonomy vs Appendix A | generated enum compared to the spec table | A |
| RT-D17-03 | Config defaults vs docs table | table-driven generation (see RT-D11-14) | A |
| RT-D17-04 | Invariants I-1…I-10 each have a named enforcing test | a test asserts the mapping exists in `ledger/coverage.yaml` | A |
| RT-D17-05 | ADR claims still true (e.g. "no SSE support", "no `unsafe` outside platform") | greppable assertions in CI (`no_sse.rs`, `unsafe_allowlist.rs`) | A |
| RT-D17-06 | `AGENTS.md` / `px` docs examples actually run | every code block in the docs is a doctest or executed script | A |
| RT-D17-07 | README security claims vs. reality | maintainer sign-off each release + test-ID links (RT-D15-09) | M |
| RT-D17-08 | Schema files vs generated schemas | `xtask gen-schemas --check` | A |
| RT-D17-09 | Retired tests marked `⊘`, never deleted | ledger lint | A |
| RT-D17-10 | Every artifact in the spec is in the ledger | `coverage_check.py` (see §7), exit 1 on gap | A |
| RT-D17-11 | Platform caveats (no SLA, 200 in-flight, no SSE, URL changes) still match upstream docs | quarterly review task with a source URL in the ledger | M |
| RT-D17-12 | `/v1/health` body constant across all states | snapshot equality test across 8 states | A |

---

## 3. Fault injection catalog

A single fault-injection harness (`proxtrace-testkit`) can simulate every row. Each fault is applied at a
deterministic point in a scripted scenario, and the assertion is always the same shape: *either the operation
completes atomically or it fails cleanly with a specific code, and no invariant breaks.*

| Fault | Injection point | Must hold |
|---|---|---|
| `kill-cloudflared` | mid-poll, mid-job, mid-approval | job survives or fails cleanly; new session id; old key dead |
| `kill-self` | mid-write | atomic replace: old or new content, never partial |
| `disk-full` | audit write, fs.write, ring buffer | fail closed; audit reserved space; clean error |
| `perm-denied` | any path op | `tool.failed` with Win32 code + hint |
| `sharing-violation` | fs.read/write on a locked file | retry ≤ timeout, then clean error |
| `clock-jump` | ±1 h, ±31 s, DST | TTL + signature rules hold; no resurrection |
| `sleep-resume` | 30 min suspend | tunnel detected dead, session rotated |
| `net-flap` | 2 min uplink loss | restart, new URL, new session |
| `slow-client` | 1 byte/s, 1 byte/min | timeouts enforced, no semaphore starvation |
| `big-output` | 1 GB stdout | ring cap + kill at limit |
| `spawn-hang` | child ignores kill | job-object tree kill |
| `yaml-bomb` | config/manifest | depth/size limits |
| `handle-pressure` | 5 000 open watchers | ceiling + clean refusal, no fd exhaustion |
| `log-full` | audit dir read-only | refuse new tool calls (I-5) |
| `tui-hang` | render thread blocked 5 s | panic path still reachable (raw input stage) |

---

## 4. Static and dynamic analysis per module

Nothing here is "run clippy and hope." Each module has a named gate.

| Module | Static gates | Dynamic gates | Mutation floor |
|---|---|---|---|
| `proxtrace-core::auth` | no-alloc in verify path (`clippy::disallowed_types` for `String`), constant-time audit | proptest, fuzz canonicalizer, timing test (RT-D3-11) | **85%** |
| `proxtrace-core::policy` | no I/O (arch lint: no `std::fs` in dep graph) | proptest totality + monotonicity (RT-D5-01/02) | **85%** |
| `proxtrace-core::session` | exhaustive `match`, `#[non_exhaustive]` boundaries | all-pairs transition tests, chaos invariant test (RT-D14-15) | 80% |
| `proxtrace-core::pathjail` (in `policy`) | no `String` prefix comparisons (arch lint) | Windows torture corpus + fuzz (D6) | **85%** |
| `proxtrace-platform` | `unsafe` allowlist file + `cargo geiger` diff per PR | handle-leak tests, job-object tests | 75% |
| `proxtrace-server` | route-table completeness test, no `format!` into headers | fuzz parser targets, D1 suite, ER-style load | 75% |
| `proxtrace-tools` | every tool has a schema + limits (proc-macro-free registry test) | D7/D8 suites, exec injection corpus | 70% |
| `proxtrace-tunnel` | no shell string building for the child argv | D9 with a lying stub `cloudflared` | 70% |
| `proxtrace-tui` | no unbounded collect in render (`clippy::disallowed_methods`) | insta snapshots at 6 terminal sizes, keymap conflict test, frame-count test | n/a (snapshots) |
| `proxtrace-app` | message-type exhaustiveness | chaos + soak (D14) | 70% |

**Miri:** `proxtrace-core` and `proxtrace-proto` only (they're pure; the platform crate's Win32 calls are
unmiri-able, which is stated, not hidden).

---

## 5. CI wiring

| Tier | Budget | Contents |
|---|---|---|
| **PR** (< 6 min, blocks merge) | hard | fmt, clippy `-D warnings`, `cargo-deny`, `cargo-audit`, unit + property (reduced cases), D1/D2/D3/D5/D6 suites, sabotage seeds (S-01..S-20, §6), coverage floor, schema-check, `coverage_check.py` |
| **Nightly** (≤ 40 min) | soft-block (alerts, and blocks release) | full property cases, D9/D10/D13 suites, fault injection, handle-leak, chaos invariants, criterion vs baseline, mutation testing on changed modules |
| **Weekly** (8 h) | advisory | 8 h fuzz across all targets, 8 h soak, full mutation run, timing-oracle statistics |
| **Release** | hard gate | everything above green + manual checklist (§D13/D14 M rows) + reproducible-build diff + signed artifact + audit-packet review |

**Flake policy:** a flaky security test is a P0 and is *quarantined by deleting the flake, not the test* — the
test stays mandatory and the flakiness gets root-caused. Non-security flakes may be quarantined for ≤ 7 days
with an owner in the ledger. No test may be skipped without a `⊘` entry and a reason.

---

## 6. Test the tests: sabotage seeds

The single most important section for trusting any of the above. A suite that passes on broken code is
worse than no suite. So we maintain a corpus of **deliberate sabotage patches** — applied to a scratch
branch in CI, each of which MUST be caught by a *specific* named test. If a seed is not caught, the suite has
a hole, not the code.

| Seed | Sabotage | Must be caught by |
|---|---|---|
| S-01 | Replace `ct_eq` with `==` in signature verify | RT-D3-12, timing test RT-D3-11 |
| S-02 | Drop the body hash from the canonical string | RT-D3-02 |
| S-03 | Drop `session_id` from the canonical string | RT-D3-09 |
| S-04 | Skip nonce insertion (allow replays) | RT-D3-04 |
| S-05 | Widen skew window to 1 h | RT-D3-07 |
| S-06 | `policy::evaluate` returns `Allow` on empty scope | RT-D5-04, RT-D5-13 |
| S-07 | Let a manifest interpolate a variable inside a quoted shell fragment | RT-D7-02, RT-D8-03 |
| S-08 | Path jail: use `Path::starts_with` (string prefix) | RT-D6-02, RT-D6-12 |
| S-09 | Skip final-path re-resolution after open | RT-D6-04 |
| S-10 | Allow ADS syntax through | RT-D6-05 |
| S-11 | Approve on timeout instead of deny | RT-D5-08 |
| S-12 | Add an `/v1/approve` route | RT-D17-01, ER15-equivalent route test |
| S-13 | Cache caps at admit time (ignore live snapshot) | RT-D3-20, RT-D5-11 |
| S-14 | Skip audit write on the tool path | RT-D12-12, I-5 test |
| S-15 | Auto-reopen the pairing window after expiry | RT-D4-04 |
| S-16 | Trust `CF-Connecting-IP` without `require_cf_headers` | RT-D1-16 |
| S-17 | Let the ring buffer drop chunks without setting `truncated_before` | RT-D2-13 |
| S-18 | Fail open on corrupt `ratelimit.yaml` | RT-D10-08 |
| S-19 | Reload swap made non-atomic (mutate in place) | RT-D8-06 |
| S-20 | Panic hook kills the tunnel *before* restoring the terminal | RT-D13-20 |

Ten additional seeds are added each release by the reviewer who read the diff, chosen to attack whatever
*that* release changed. The seed list lives with the code, not in this document, so it can't drift.

---

## 7. Coverage ledger (machine-checked)

`spec/ledger/coverage.yaml` enumerates every artifact in the spec — endpoints, error codes, capabilities,
tools, config keys, states, transitions — and maps each to one or more test IDs from this document.
`spec/tools/coverage_check.py` builds the inventory by **parsing the spec and the schemas** and fails if:

1. any artifact has no ledger entry (untested field),
2. any ledger entry references a test ID that doesn't exist in this document (dead reference),
3. any test ID is unreferenced by any artifact (orphan test — allowed only with `@meta` marker),
4. any invariant I-1…I-10 lacks an enforcing test.

This is what makes the promise mechanical: *a field with no adversary fails the build.*

---

## 8. Release gates

A release ships only when:

- [ ] PR + nightly suites green, zero quarantined security tests
- [ ] every sabotage seed caught by its named test
- [ ] coverage ledger exits 0 (no untested artifact, no dead reference)
- [ ] mutation floors met per module (§4)
- [ ] manual checklist complete, including a full crisis rehearsal: admit → approve → write → revoke → panic
      on a real VM with Defender on
- [ ] reproducible-build diff clean, artifact signed, SHA-256 published
- [ ] every security-relevant claim in the release notes links a test ID
- [ ] upstream platform caveats re-verified against Cloudflare docs (RT-D17-11)

## 9. Accepted risks (explicitly not tested, because they're not defensible)

| Risk | Why accepted |
|---|---|
| A compromised model provider logs the credential | Out of our control; mitigated by TTL/rotation, documented honestly |
| Local administrator can rewrite the whole audit chain | A hash chain is tamper-*evident*, not tamper-*proof*, against root; stated in the README |
| A human approves anything after enough prompts | Social engineering always wins eventually; review mode + diffs + budgets are mitigations, not cures |
| Cloudflare edge compromise | We trust the edge for TLS and IP attribution; documented in §3.3 |
| Many agents behind one NAT IP share a rate-limit bucket | Correct by design (safety over availability); documented |
| Wiping a core dump may still page key material to disk | `zeroize` + no-swap best effort; cannot be guaranteed on Windows without a driver we won't ship |

## 10. Ownership

| Domain | Owner (role) | Sign-off required for |
|---|---|---|
| D1–D3 | protocol/security | any change to the auth path |
| D4–D5 | policy | any change to `evaluate` or scopes |
| D6–D7 | platform | any `unsafe`, any path/exec change |
| D8 | tooling | manifest schema changes |
| D9 | tunnel | cloudflared version bumps |
| D10–D12 | backend | limiter, audit format changes |
| D13 | TUI | keymap and modal changes |
| D14–D15 | infra | dependency additions, release process |
| D16–D17 | docs/QA | anything user- or agent-facing |
