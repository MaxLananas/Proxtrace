# Proxtrace

**Lends your machine to an agent, and writes down every act before it happens.**

Proxtrace is a Windows-only Rust program that publishes one folder from your machine over a Cloudflare Quick
Tunnel, so an agent (Arena, Claude Code, Codex, anything that speaks HTTP) can read, write and search inside it,
and nothing else.

You stay the gatekeeper. One session, one agent, one tunnel. An agent is admitted only after you read a pairing
code to it, every request after that is signed and replay-protected, every write is journalled before it happens
and can be taken back, and nothing is left running when you close the window.

**Opening the program is the way in.** Double-click it and you get a window of folders: the ones this machine has
opened before with the last one already selected, and a line at the top for making a new one. Enter opens the folder
under the cursor, `n` makes a folder and opens it, `x` takes one off the list without touching it, `q` quits. When a
session ends you come back to that list instead of back to a command prompt. Drag a folder onto the program and it
opens that one; nothing else about it needs typing.

The commands are still there for a terminal, a script or a colleague's machine. `proxtrace --workspace DIR` draws the
same window with the folder named up front: four tabs, the session on one of them, the pairing code on another.
`proxtrace serve --workspace DIR` does the same work and prints one line per fact, for a machine with no terminal.
`ui/tui-mockup.html` is the design the screen was drawn from.

```
$ proxtrace
 proxtrace 1.2.0                                                                    no session
 ───────────────────────────────────────────────────────────────────────────────────────────
 which folder should the agent work in?
 ───────────────────────────────────────────────────────────────────────────────────────────
    create a new folder                                    in C:\Users\you\Documents\Proxtrace
  > C:\Users\you\taxes                                                    opened 4 times
    C:\Users\you\src                                                         opened once
 ───────────────────────────────────────────────────────────────────────────────────────────
 up down choose   enter open   n new folder   x take off the list   q quit
```

```
$ proxtrace --workspace C:\Users\you\src
 proxtrace  C:\Users\you\src                    https://quiet-marble-otter…   waiting
 ───────────────────────────────────────────────────────────────────────────────────────
  Session   Journal   Policy   Settings
 ───────────────────────────────────────────────────────────────────────────────────────
  pairing: arena-agent is asking. the code is 7K4M2QXJ9RTV
  read that code out. nothing is admitted until it comes back.

  18:04  fs.write   src/main.rs 4021 bytes
  18:04  fs.read    src/lib.rs
 ───────────────────────────────────────────────────────────────────────────────────────
 tab switch   up down move   u take back the last write   q quit
```

```
$ proxtrace serve --workspace C:\Users\you\src
workspace: C:\Users\you\src
session: ses_AD5E0SYSA8QNWHKNXTDNKMNJJK
listening: http://127.0.0.1:36965
audit: C:\Users\you\AppData\Roaming\proxtrace\audit
journal: C:\Users\you\AppData\Roaming\proxtrace\journal
tools: find (Search a folder for text without changing anything)
pairing: waiting for an agent to ask
helper: C:\Users\you\AppData\Roaming\proxtrace\helper\cloudflared.exe
tunnel: https://quiet-marble-otter.trycloudflare.com
handoff: everything below is for the agent. paste it as it is.
...
pairing: arena-agent is asking. the code is 7K4M2QXJ9RTV
pairing: read that code to the agent you are talking to. nobody is admitted yet.
paired: arena-agent
session: admitted
```

## Read this first

Proxtrace deliberately turns your machine into a **publicly reachable remote-control endpoint**. That is the
entire product, and it is not a small thing. The design compensates with:

- No secret ever appears in a URL. Every authenticated request is **Ed25519-signed** and replay-protected.
- The tunnel URL is treated as **public knowledge**, never as authorization.
- Trust is **ephemeral**: one agent, one session, and `proxtrace forget` drops it.
- Every write is **recorded before it happens**, and can be taken back afterwards.
- Everything the app keeps lives outside the folder it lends, so an agent cannot read its own record.
- No stealth mode, no headless-by-default, no silent persistence. If it is running, it is visible.

If any of that sounds optional to you, this app is not the right tool. Read `spec/PROXTRACE-SPEC.md` §03
before you run it on a machine that matters.

## Documents

| File | Contents |
|---|---|
| [`spec/PROXTRACE-SPEC.md`](spec/PROXTRACE-SPEC.md) | The full engineering spec: vision, threat model, architecture, wire protocol, auth/session design, permissions, tools, tunnel lifecycle, TUI, observability, test strategy, roadmap |
| [`spec/RED-TEAM.md`](spec/RED-TEAM.md) | **Adversarial verification program**: 288 named tests over 17 domains, fault injection, static gates, sabotage corpus, release gates |
| [`spec/ledger/coverage.yaml`](spec/ledger/coverage.yaml) | Coverage ledger: every spec artifact mapped to a test |
| [`spec/tools/coverage_check.py`](spec/tools/coverage_check.py) | The gate: derives the inventory from the spec and fails on any untested field or dead reference |
| [`notes/DECISION-RECORD.md`](notes/DECISION-RECORD.md) | **Canonical record** of every decision, reversal, rejection and open question, with reasoning |
| [`spec/adr.md`](spec/adr.md) | Decision log: every significant choice and the alternatives that lost |
| [`spec/schemas/config.schema.yaml`](spec/schemas/config.schema.yaml) | `config.yaml` schema + annotated example |
| [`spec/schemas/permissions.schema.yaml`](spec/schemas/permissions.schema.yaml) | `permissions.yaml`: capability policy |
| [`spec/schemas/tool-manifest.schema.yaml`](spec/schemas/tool-manifest.schema.yaml) | Custom tool manifest + hot-reload rules |
| [`spec/schemas/protocol.schema.json`](spec/schemas/protocol.schema.json) | Wire envelope JSON Schema |

## Status

1.3.0. All six phases are built, 373 tests pass with no warnings and one more is opt-in, and the app runs.

**Works today.** A folder is opened and jailed, with ignore patterns and folders lent to one session. An agent
pairs with a code you read out, and is refused until it does. Signed, replay-protected requests read, list,
write and delete inside the folder. Every write is journalled before it happens, and the last one is one key
away from being undone, by you on the screen or by the agent over the wire. The audit chain is written before
each act, flushed, and still verifies when the privacy setting has taken the secrets out of it. The policy is a
file per folder, editable from the screen or from `proxtrace policy`, exportable and importable whole. A tool is
a separate program under a deadline, a job object and an approval list: nothing starts until you approve that
exact file by its hash. Installs and updates are on their own chain.

**Opened by clicking.** With no arguments and a terminal the program shows the folders it knows and one line for
making a new one, and comes back to that list when a session ends. A folder named on the command line joins the same
list, so the window and the flags never disagree about which folders exist. Without a terminal it prints the shortest
command and exits.

**Ten tools an agent can call, and a folder for more.** `fs.list`, `fs.read`, `fs.stat`, `fs.write`, `fs.edit`,
`fs.mkdir`, `fs.delete`, `undo`, `sys.info` and `self`, each admitted through the same policy, audited before it acts,
and journalled when it destroys something. `fs.edit` is the surgical one: it refuses unless the text it is told to
replace appears exactly as often as it was told, because an agent that meant one place and hit four is the failure
that matters. A program dropped in `%APPDATA%\Proxtrace\tools\` is *found* by the Tools tab — started once, briefly,
to read what it calls itself — and **not started** until you approve that exact file by its hash with `a`. Approved
programs start with every session, with no flags, which is what makes the double-clicked program have tools.

**The tunnel helper is fetched from the window**, not only from a command: `h` on the folder list, and `h` on the
settings tab, download Cloudflare's release for the platform, hash it, show the hash and install it. Without a helper
nothing outside the machine can reach it, so the window says that in the warning colour and offers the key rather than
leaving it to a command nobody knows about.

**Does not exist yet, on purpose.** Most of the tool surface the specification lists beyond the ten above: process control, the clipboard, the registry,
`net.dial`, screenshots, a filesystem watcher, and shell execution. There are no notifications or do-not-disturb
either — the pairing code is drawn in the window, which is the one event that has to reach a person. A release key, so
an update that arrives with a signed manifest is refused
(`notes/DECISION-RECORD.md`, D-89, D-93 and D-99); the plain road below checks a published hash instead and says
that this is not a signature. A sandbox: a tool you approve runs with
your full rights, which is why approving one asks you to read it first. And Windows execution: the `.exe` is
compiled by CI and has never been started, because the machine this was built on cannot run one.

**Tested for real, once:** `crates/app/tests/tunnel_live.rs` starts the app with a real `cloudflared`, waits for a
public `trycloudflare.com` address, pairs an agent by reading the code off the output, reads a file inside the folder
through that address and is refused a path outside it. It needs the internet, so it is `#[ignore]`d; the command to
run it is in the file.

## Building

Rust 1.85.1 or newer, pinned by `rust-toolchain.toml`.

```
proxtrace --version     # the version is in the binary, which matters in a build that will not update itself
```

```
cargo test --workspace
cargo build --workspace --all-targets    # a warning is a failure
cargo run -p proxtrace-app -- --help
```

The binaries are `proxtrace` and the tool `px-find`. Tagged releases are built on Windows by
`.github/workflows/release.yml` and attached to the release with a hash beside them. That hash is proof the file
did not change in transit and it is not a signature, because there is no release key:

> **The app carries no cloudflared.** The release is `proxtrace.exe`, `px-find.exe`, two licences and this README. The
> helper is found in the order a person would look: `--helper`, then the one remembered in settings, then the one this
> app installed, then a `cloudflared` already on your `PATH`. With none of those and a terminal attached, `serve` asks
> once before downloading anything, and with no terminal it prints the instruction instead.
>
> **Or ask for one directly:** `proxtrace helper add` fetches Cloudflare's own release for your platform over https,
> prints the hash of what arrived, and installs it. It says what that proves: where the file came from, not who built
> it. `--expect HASH` makes the hash a condition, `--pin FILE` makes it a signature.
>
> **An update comes from this project's newest release.** `proxtrace update` asks GitHub what that is, downloads the
> `proxtrace.exe` attached to it, checks the file against the `proxtrace.exe.sha256` published beside it in the same
> release, and replaces itself after one question. `--check` looks without replacing, `--yes` skips the question,
> `--expect HASH` names the hash yourself. What that proves is where the file came from and that it is the file the
> release says it is; **it is not a signature**, and the command says so. A build that is not for Windows refuses
> before downloading anything, because a Windows executable is not an update for it. A signed manifest still works with
> `--from`, and is still refused, because there is no release key for it to be checked against.
>
> **A problem report is yours to send.** `proxtrace report`, or `e` on the settings tab, writes a file holding the
> version, the platform, the settings, what the app keeps, which tools are approved and the *kinds* of the last few
> records — no user name, machine name, folder name, file name, file contents, key, pairing code or session id. It
> prints the address to send it to and sends nothing itself. There is no telemetry in this program and there is not
> going to be any.
>
> **Uninstalling takes its own things and nothing else.** `proxtrace uninstall` lists what it will delete, asks once,
> then deletes its settings, its record, its journal, its helper, its pins, its approvals, its per-folder policies and
> the program. The folders you opened to agents are not in that list: this program held a path to them and never owned
> them. `proxtrace register` puts Proxtrace in Settings → Apps with an uninstall button, and does it only when asked.

## Name

Proxtrace. Prox, for the local proxy that stands in for you on your own machine. Trace, for the record written
before every act. The word is free on crates.io, npm, PyPI and as a GitHub organisation.

Settled 10 December 2026. The binary is `proxtrace`, the agent-side helper is `px`, every crate carries the
`proxtrace-` prefix, the wire protocol is `px1` with `pxsig-v1` signatures, and config lives under
`%APPDATA%\proxtrace`. The name never appears without its subtitle: lends your machine to an agent, and writes
down every act before it happens.
