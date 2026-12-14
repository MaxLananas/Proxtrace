> Évolution produit ultérieure : [PRODUCT-LAB.md](PRODUCT-LAB.md) décrit maintenant assistant, tableau de bord, carnet de preuves, bureau enrichi et navigateur Playwright optionnel. [PRODUCT-VALIDATION.md](PRODUCT-VALIDATION.md) contient la validation actuelle. Les limites « pas de DOM navigateur » ci-dessous concernent le binaire Rust seul et la tranche historique.

> Mise à jour accès PC : profils temporisés `full` automatique / `supervised` réglable et appels bureau Windows désormais implémentés. Les descriptions antérieures « toujours demander » concernent le mode historique, pas `full`. Contrat actuel : [HOST-EXECUTION.md](HOST-EXECUTION.md). UAC non implémenté.

# Architecture

Proxtrace is a Windows program that opens **one folder** on one machine to **one agent at a time**, and writes down
every act before it happens. This document is the shape of it: what runs, what talks to what, where every file comes
from, and — the part that matters for trusting it — **where each judgement is made**.

## The pieces, and why there are seven of them

```
                        the agent (anywhere)
                              │  HTTPS, signed
                    ┌─────────▼──────────┐
                    │  Cloudflare quick  │   a random hostname, no account, no configuration
                    │  tunnel (cloudflared)
                    └─────────┬──────────┘
                              │  127.0.0.1
┌─────────────────────────────▼───────────────────────────────────────────────────┐
│ proxtrace.exe                                                                   │
│                                                                                 │
│  crates/server   parse → version → authenticate → route → act                   │
│  crates/app      the window, the session in the middle, the policy files         │
│  crates/core     the kernel: folder line, policy, record, session, wire, signing │
│  crates/screen   the frame, one pure function per redraw                         │
│  crates/platform Win32: handle→path, job objects, clipboard, screen, picker      │
│  crates/tunnel   supervises cloudflared and reads the address out of its output  │
└───────────────┬─────────────────────────────────┬───────────────────────────────┘
                │  one line at a time             │  Win32 job object
        ┌───────▼────────┐               ┌────────▼─────────┐
        │ px-find … px-push │             │ cloudflared child │
        │ one program each  │             └──────────────────┘
        └───────────────────┘
```

**Why one crate per concern.** `core` has no I/O and no platform code, so the folder line, the policy, the record and
the signing can be tested without a filesystem or a clock. `platform` is the only crate permitted `unsafe`, and it is
where every Win32 call lives: if you are looking for the part of this program that could be wrong in a way Rust cannot
catch, it is that crate and it is nine hundred lines long. `server` decides nothing about files — it parses,
authenticates and translates, so that every refusal has exactly one place to come from.

**Why one program per tool.** Approving a tool approves *that program*, by hash. A single binary that could act as
`edit` or as `pwsh` would mean approving a shell by approving a text editor (§[TOOLS.md](TOOLS.md)).

**Why the window is not a framework.** A terminal is a fixed grid of cells with no reliable wrapping, so the screen is
a pure function from a `View` to a `Frame`, tested by comparing cells. The driver's only job is to write the result
and read a key.

## What happens to one request

The order is fixed. Changing it weakens something, and the code says so where it matters.

1. **Accept.** `TcpListener` on `127.0.0.1` — no other interface, ever. One thread, one connection at a time, one
   request per connection (`Connection: close`).
2. **Parse, bounded.** Header block capped at 8 KiB, body at 1 MiB. A body that lies about its length, arrives short,
   or is both chunked and length-delimited is a `400` and the socket closes. Reading an unbounded body is the
   cheapest attack available, so it is not available.
3. **Protocol version.** `x-px-proto: px1`, checked before anything else is believed, so an invented client is told
   plainly instead of being misread.
4. **Authenticate.** Six headers — agent key, timestamp, nonce, signature, session, protocol. One Ed25519 signature
   over a canonical string that covers the method, the path, the blake3 of the body, the timestamp, the nonce and the
   session id. Clock skew 30 s, nonce remembered for 120 s. **Every reason is one refusal code** — a wrong key, a
   stale timestamp and a wrong session are indistinguishable to the caller, because distinguishing them hands a
   probing agent a way to learn which part to fix.
5. **Route.** An unknown path is answered *after* the gate, so an unauthenticated scanner learns nothing about what
   routes exist.
6. **The permission gate.** The tool is named (a file operation, or the name inside a `tools/call` body), and the
   policy row decides: `auto` runs, `deny` refuses, `ask` holds. A request that carries `expect` on a folder delete
   always asks, whatever the row says.
7. **The question, if there is one.** The request is held on its wire thread and the desk gets a row. The window reads
   the desk from its own loop and answers through a mutex that is never held across the wait — that is what keeps the
   two ends from deadlocking. 120 seconds, then a refusal that says so. No window at all means every ask is refused
   with the reason.
8. **The kernel acts.** The jail resolves the path, the policy decides capability, the budget is charged, the record
   is written and flushed, and only then does the bytes-touching happen. The record is a chain: each line carries
   `seq`, the hash of the previous line and its own hash.
9. **The tool, if the act is a tool call.** The tool program is already running under a job object with the machine's
   limits (memory, CPU, process count, wall clock). It is spoken to one line of JSON at a time, and its answer is
   relayed. A tool that has stopped answering is `px1.tool.stuck` rather than an endless wait.
10. **The answer.** Uniform envelope, `{v, ok, id, ts, result}` or `{v, ok: false, id, ts, error: {code, detail,
    hint}}`. No server banner, no version string, no stack trace.

## Where a judgement is made

| question | answered by | file |
| --- | --- | --- |
| is this request from the agent we admitted? | signature + clock + nonce + session | `crates/core/src/auth.rs` |
| may this agent be here at all? | pairing room, one agent at a time | `crates/server/src/pairing.rs` |
| may this act happen without asking? | the policy row, per tool | `crates/core/src/perm.rs` |
| does this path stay inside the folder? | the jail, twice, from the resolved path | `crates/core/src/jail.rs`, `crates/platform` |
| is this act allowed by the folder's rules? | one pure function | `crates/core/src/policy.rs` |
| has this session spent its operations? | the kernel's budget | `crates/core/src/kernel.rs` |
| is this tool program one a person approved? | approval list, by blake3 of the bytes | `crates/app/src/approval.rs` |
| is this release one the publisher signed? | `latest.json`, release key, continuity | `crates/app/src/release.rs`, `keys.rs` |

Nothing outside those files decides any of those things, which is the property that makes the program reviewable: each
row above is one function, and each has tests that name the adversary.

## What runs, and what stops it

- **The window** (main thread) draws and reads keys. `q` quits.
- **The server thread** accepts connections.
- **A wire thread per in-flight request**, blocked on the desk if the person is being asked.
- **cloudflared**, as a child process, killed when the session ends or the window closes.
- **Tool programs**, one per approved tool, started under a job object: 1 GiB per process, 2 GiB for the session,
  50% of one core, 32 processes, and a wall clock (`--seconds`, 30 s by default). **The job's wall clock is the
  machine's ceiling and it beats a tool's own deadline** — a 240-second `run test` needs
  `proxtrace settings --seconds 300` or the job will stop it at 30.

Closing the window kills the tunnel child and every tool process with it. There is no service, no driver, no
scheduled task, and no autostart: nothing of this program runs when you are not looking at it.

## What is on disk, and nothing else

Everything the app owns lives in one folder — `%APPDATA%\proxtrace` on Windows, `~/.proxtrace` elsewhere, or wherever
`PROXTRACE_APP_DIR` points (which is how the tests keep themselves harmless). **Nothing is ever written into a
workspace**: no cache, no lock file, no log. That is why a workspace can be deleted without losing anything the app
needs — and why an agent handed a folder can never read the record of what it did with it.

```
%APPDATA%\proxtrace\
  settings.yaml                  the machine's switches: privacy, motion, sound, port, limits, helper
  opened.yaml                    the folders this machine has opened, for the launcher
  keys.json                      the release key this machine accepted, and what it last accepted
  tools.json                     tool programs, by path and by the blake3 of the file that was approved
  helper\cloudflared.exe         the tunnel helper, if this app installed one
  helper\installed.json          which version, which hash, where it came from
  audit\
    installs.jsonl               one chain: installs, updates, key changes
    <hash16>\session.jsonl       one chain per folder: every act, written before it happened
  workspaces\
    <hash16>\policy.yaml         that folder's rules — the only thing that is per folder
    <hash16>\last-agent.yaml     the *name* of the last agent here. Not an admission (see below)
```

`<hash16>` is the first sixteen characters of the blake3 of the folder's own path. Two folders never share a record,
and a record never has to name the folder it belongs to.

**`last-agent.yaml` is not a permission.** Every run starts unpaired — a decision taken in 2.2.0 after a person asked
why they could not see the tools in the policy list and then asked a sharper question: why was yesterday's agent still
in? The file exists so the note handed to the next agent can say "you were here before, the session id is new", and it
holds a name and nothing else. Nothing reads it to decide who may come in.

## The session states

`Unpaired → PairingIssued → PendingApproval → Admitted → Paused → Revoked → Ended`, with `Ended` reachable from
anything. The state machine is a table, not a set of `if`s, and every illegal move has a code
(`px1.session.illegal`) so an agent that guesses at the order is told rather than obeyed.

## What this document is not

It is not the specification. `spec/PROXTRACE-SPEC.md` is, section by section, including the parts that were reversed
(shell execution was refused for four releases and then built, deliberately: §8.1 and §8.2zzb). Where this page and
the spec disagree, the spec has the reasoning and the code has the truth — and a difference between them is a bug,
not a style choice.

## Explicit session-scoped host execution

The optional `host-exec-v1` extension is a separate authority, disabled by default and never persisted in workspace
policy. It deliberately does not widen the filesystem jail. `crates/server/src/host.rs` tracks the grant generation,
one asynchronous job and its volatile bounded result. `crates/platform/src/controlled.rs` owns the process and its
Windows Job Object; creation is suspended until attachment. A revocation invalidates queued approvals as well as
requesting cancellation. Every launch always asks, independently of the existing tool auto/ask/deny rows.
The kernel still checks admitted state, charges the budget and flushes an intent record before spawn. Completion
records omit arguments and output; a failed completion audit is signaled in the result. Neither this capability nor
the older shell tools are a Windows sandbox. See [the complete execution contract](HOST-EXECUTION.md).
