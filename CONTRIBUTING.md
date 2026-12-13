# Contributing

This is a small project with one maintainer and a strong opinion about what it is. Contributions are welcome, and the
fastest way to have one accepted is to know the four rules below before writing code.

Read [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) too — it is short, and it is not boilerplate. A security problem goes to
[`SECURITY.md`](SECURITY.md) privately, not to the tracker.

## The four rules that are not negotiable

1. **The folder line holds, or the change does not go in.** Nothing reaches outside the workspace except `px-pwsh`
   (documented, honest, visible in every ask) and `px-shot` (captures the screen into the folder). A patch that widens
   that surface by accident is a bug; a patch that widens it by design is a conversation about the spec first, and the
   answer will usually be no. [`docs/JAIL.md`](docs/JAIL.md) is the current answer in detail.
2. **`session.jsonl` stays JSONL.** One object per line, appended, never rewritten. No YAML, no batching, no "let's make
   it readable".
3. **Every capability is visible in the policy.** A tool or operation an agent can ask for must appear in the policy
   list a person can read and change. A hidden capability is a security bug even if it is convenient.
4. **Never build the two things that were ruled out**: granting a tool access outside the workspace, and the journal.
   `notes/DECISION-RECORD.md` says why, at length; the short version is that both trade a boundary a person can see for
   a promise they cannot check.

## Getting it running

```sh
rustup show                     # rust-toolchain.toml pins 1.85.1; CI installs from the same file
cargo build --workspace --all-targets
cargo test --workspace
cargo run -p proxtrace-app -- --help
```

**A warning is a failure.** CI builds with `RUSTFLAGS=-D warnings`, and the work is done under the same flag:

```sh
RUSTFLAGS="-D warnings" cargo test --workspace
```

There is no clippy gate and no rustfmt gate in CI today. That is a gap rather than a policy — do not take it as licence
to leave a warning-heavy patch; the next person will not thank you and neither will the build.

What CI does, exactly (`.github/workflows/ci.yml`): **Linux** runs the whole suite; **Windows** builds everything
including tests but does not run them. That asymmetry matters — a test that compiles on Linux and fails to compile on
Windows is a real failure that Linux alone will not show you, and `-D warnings` failures from `use` placement above
`#[cfg(unix)]` modules have happened before. If your change touches the platform crate, look at the Windows job's log
before you call it done.

The shape of the workspace is in [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md). The short version:

| crate | if your change is about |
| --- | --- |
| `proxtrace-core` | the folder line, policy, the record, session states, the wire, signing — no I/O, no platform code |
| `proxtrace-platform` | Win32: final paths from handles, job objects, the screen capture, the clipboard — **the only crate allowed `unsafe`** |
| `proxtrace-server` | HTTP on loopback, the auth gate, routes, the ask, the host that runs tool programs |
| `proxtrace-app` | the command line, the session in the middle, settings, approvals, updates, `guide`, the report |
| `proxtrace-screen` | the window: one pure function per frame, cells in and cells out |
| `proxtrace-tools` | the `pxtool1` protocol and the seven `px-*` programs |
| `proxtrace-tunnel` | cloudflared supervision and the address in its output |

## The shape of a patch

- **Small, and one concern.** The history is the documentation for this project; a commit that does four things has a
  message that explains none of them. Fifteen small commits are easier to review than one large one, and this project
  has that many in a documentation pass on purpose.
- **A test, named after the thing it refuses.** `a_path_that_escapes_is_refused_by_the_folder_line`, not `test_jail_3`.
  If you are fixing a bug, the test name should be the sentence you would say to the person who reported it. There are
  627 of them and they are named this way because the name is what a reader greps.
- **No new dependency without a reason in the pull request.** `Cargo.lock` has 71 packages; that number is a feature. A
  crate that saves fifteen lines and adds a transitive tree is usually a no.
- **`unsafe` stays in `proxtrace-platform`.** `proxtrace-core` is `#![forbid(unsafe_code)]` and that is load-bearing.
- **Comments say why.** The code already says what. A comment that restates the line is noise; a comment that records
  the case that broke an earlier version is the reason somebody will not break it again.

## Tests, by where they live

| kind | where | how to run |
| --- | --- | --- |
| anything in the kernel | `#[cfg(test)] mod tests` in the file | `cargo test -p proxtrace-core` |
| the app's internals | in the module | `cargo test -p proxtrace-app --bin proxtrace` — **the app has no lib target**, so `-p` alone will not do it |
| the app end to end | `crates/app/tests/app.rs` | `cargo test -p proxtrace-app --test app` |
| the server over a socket | `crates/server/tests/server.rs` | `cargo test -p proxtrace-server` |
| the shipped Python client | `crates/app/tests/agent_client.rs` | same suite; it skips if `python3` is missing |
| the documents | `crates/app/tests/docs.rs` | same suite |

Two traps that have cost this project time, so they are written down rather than rediscovered:

- **`crates/app/tests/app.rs` cannot reach `paths`.** Tests about paths live in `paths.rs`'s own `mod tests`.
- **Nothing in `process::run` may pipe stdout or stderr.** The child writes to temp files and the parent reads a tail.
  A pipe that fills deadlocks the tool host, and it will do so on somebody's machine, at the worst moment.

## Documents are checked, so a document is part of the patch

If your change alters a command's wording, a refusal code, a file name on disk, a limit or a default, the documents that
say so are part of the same pull request. `cargo test --workspace` will tell you when you forget, because
`crates/app/tests/docs.rs` checks that every link resolves, every path a document names as code exists, every built tool
is described in [`docs/TOOLS.md`](docs/TOOLS.md), and every `px1.` code any document names is a string literal in the
source.

That last check is the one to understand: **do not write a refusal code into a document from memory.** If the build
cannot send it, the test fails, and that is the point — a note telling an agent to expect a code that never arrives is a
bug that once shipped (O-21 in [`notes/OPEN-ISSUES.md`](notes/OPEN-ISSUES.md)).

## Changing behaviour the spec decided

The spec is not a decoration and it is not rewritten to match the code after the fact. If your change contradicts it:

1. Say so in the pull request, in the first paragraph.
2. Amend the spec section itself — do not delete the old decision, mark it overturned and give the reason. The spec keeps
   its reversals visible; §8.2zzb is a refusal of PowerShell that was later overturned, and both halves are there.
3. Add a `D-` entry to [`notes/DECISION-RECORD.md`](notes/DECISION-RECORD.md) in the same voice as the others: what was
   decided, what was rejected, and what it costs.
4. If it leaves something undone, add an `O-` entry to [`notes/OPEN-ISSUES.md`](notes/OPEN-ISSUES.md) — including the
   honest kind, like O-31, which says the red-team ledger does not run.

## Adding a tool

The full protocol is in [`docs/TOOLS.md`](docs/TOOLS.md) and the wire is one JSON line per request with `describe`
first. What the maintainer will ask before accepting one:

- **What does it do that the twelve built-ins cannot?** `fs.read`, `fs.write`, `fs.edit`, `fs.list`, `fs.stat`,
  `fs.search`, `fs.mkdir`, `fs.move`, `fs.delete`, `env.get`, `sys.info`, `self`.
- **Can it be made smaller?** One program per capability is the design, because approving `edit` must not approve
  `pwsh`. A tool with subcommands is a tool whose approval means less than it looks like it means.
- **Does it stay inside the folder?** A tool that cannot is a `px-pwsh`-class exception and has to say so in its own
  manifest, in the ask, and in [`docs/TOOLS.md`](docs/TOOLS.md).
- **What is its timeout, and why that number?** Declared in the manifest, under the 300 s ceiling, and the job's 30 s
  wall clock still beats it.

## What will be rejected, and why

Not because the work is bad, but because the answer is a decision this project already made:

- A tool that reaches outside the workspace "with the user's permission".
- Anything that makes the record readable-but-not-appendable, or that batches it.
- A capability that appears in the session but not in the policy list.
- Telemetry of any kind, including "anonymous" usage counts. There is none and there is not going to be any.
- A change that makes a security claim in the README that the code does not support. This is the one that gets a patch
  reverted rather than reviewed.
- Support for a platform the folder line cannot enforce. A jail that half works is worse than a clear "this is Windows
  only".

## Pull requests

- Fork, branch, and make the smallest change that does the thing.
- Say **what you observed before the change** — the command, the refusal, the test output. A patch with a reproduction
  gets read first.
- CI must be green, including the Windows build.
- One maintainer reviews, which means days rather than hours, and sometimes a question you will find annoying because it
  is about a case you already thought about. The answer is usually "put that in the comment".

Releases are not delegated: they are signed with a key that is not in this repository, and `latest.json` is published by
whoever holds it. The archive itself is staged by `spec/tools/stage-archive.ps1`, which `ci.yml` runs on every push with
`-FakeExes` — a packaging step that only runs on a tag is a packaging step that does not work, and two releases were lost
learning that (O-36). [`docs/README.md`](docs/README.md) describes the release path and
the workflow `.github/workflows/release.yml` is the build half of it, and it is the one file the documents name that
is not in the archive — it is machinery for this repository, not something a person running the program needs.
