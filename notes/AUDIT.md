# The vet, and what it found

One pass over everything this repository contains and everything the workspace around it holds, before 2.2.6. Written
down because a cleanup that only exists in a diff is a cleanup the next person cannot check, and because the interesting
part of an audit is the list of things that were *not* fixed.

**Scope:** all 147 tracked files, all 1 329 objects in the history, the shipped Windows binary, the two workflows, and
the working copy around the repository.

---

## 1. Secrets and sensitive material

| check | how | result |
| --- | --- | --- |
| the release key's private half anywhere in the tree | search every file for the first bytes of `~/.proxtrace-release.key` | **nowhere** |
| the release key in the history | `git rev-list --objects --all` → 1 329 objects, each read and searched | **0 blobs** |
| the PAT used to push | search the same 1 329 objects for its prefix | **0 blobs** |
| SSH or PEM private keys | `BEGIN OPENSSH PRIVATE KEY`, `BEGIN PRIVATE KEY` | **0 blobs** |
| tokens in source | `github_pat_`, `ghp_`, `xoxb-`, `AKIA` | only the *redaction rules* that name them, and two test fixtures that are deliberately fake (`ghp_do_not_print_this`) |
| e-mail addresses | `[a-z]+@[a-z]+\.[a-z]{2,}` over every tracked file | **none** — the repository has no author identity in it at all |
| key-shaped file names | `*.pem`, `*.key`, `*.p12`, `id_rsa`, `*.env` | **none** |
| the development signing key in the shipped binary | search the 2 860 544-byte release `proxtrace.exe` for the 32-byte seed and the 32-byte public key | **absent from both** — it is `#[cfg(debug_assertions)]`, so a release build does not contain it or the command that uses it |

Two things this pass *changed*, both in the working copy rather than the repository:

- **Deleted** `agent/` — the ad-hoc Python harness from earlier sessions, including `px_agent_key.json`, which held a
  private seed. It had been superseded by `clients/proxtrace_agent.py` and by the tests, and a stray private key in a
  snapshot is the kind of thing that outlives the reason it existed.
- **Deleted** `.proxtrace/` (a session's app directory: `paired.json` with an agent's public key, `session.jsonl`, a
  workspace policy, and a `journal/` from a version that no longer has one), and `.px_agent_seed`.

**One thing was deliberately kept, and it is the most sensitive file in the workspace:**
`/home/user/.proxtrace-release.key` — the private half of the release key, fingerprint `04A9 0356`. It is *not* in the
repository and never has been; deleting it would not clean anything up, it would end the project's ability to publish an
update that 2.x will install, because rotating the key needs a new app version. It is mode 600, it was not printed at any
point in this pass, and the only thing it is used for is
`cargo run --release --example sign_manifest`. **It should be backed up somewhere that is not this workspace and not a
repository**: everything under `/home/user` goes into a snapshot, and a snapshot is a copy.

## 2. The binary, and the one key that is in it

`trust.rs` carries two keys by design: the release public key (fingerprint `04A9 0356`, which is what `proxtrace key`
prints) and — in debug builds only — a development seed made of `0x50` repeated. The second exists so the install path
can be walked before a release key signs anything, and the code says so in the file. The check above confirms the
release artefact does not contain it, which is the only claim that matters to somebody running the program. A test
already pins the release fingerprint (`the_release_key_fingerprint_in_the_documents_is_the_one_in_the_binary`).

## 3. What was fixed

| area | what was wrong | what changed |
| --- | --- | --- |
| dead code | `cell_width()` in `crates/screen/src/render.rs` was a one-line wrapper around `width()`, kept alive by an `#[allow(dead_code)]` | deleted, with its allow and the now-unused import. The warning gate caught the import, which is the system working |
| stale claim | the README said the release is "`proxtrace.exe`, `px-find.exe`, two licences and this README" | it says what the archive actually holds — the program, seven tools, the client, `docs/`, `spec/`, `notes/`, the three policy pages, two licences — because the old sentence had been false since 2.2.5 |
| incomplete document | `docs/PROTOCOL.md` listed six `x-px-*` headers in its table while the code defines seven | `x-px-id` has a row, marked optional and explicitly **not** in the signed string, so it is a label and not a claim |
| supply chain | workflows used `actions/checkout@v7`, `actions/cache@v6`, `actions/upload-artifact@v7` — moving major tags that can be repointed | pinned to commits (`@3d3c42e`, `@55cc834`, `@cf430e0`) with the release in a comment beside each (`# v7.0.1`, `# v6.1.0`, `# v7.0.2`), and a comment saying why |
| line endings | nothing enforced them; the program is Windows-only and the CI that reads its documents is Linux | `.gitattributes`: `* text=auto eol=lf`, with the binaries marked. Every tracked file was already LF, so this changed no bytes — it just stops a Windows checkout with `autocrlf=true` from turning a fixture into a different file |
| accidental commits | `.gitignore` covered `/target` and the runtime files | also `/dist`, `/*.zip`, `/*.sha256` — the packaging script's output — and `Thumbs.db`/`.DS_Store` |
| metadata | `Cargo.toml` had no repository; four crates had no description | `repository` at the workspace level; a description on `app`, `server`, `tools` and `tunnel`, in the same voice as the other three |
| history hygiene | `git gc` had never run: five dangling tag objects from deleted tags and unreferenced blobs | `git gc --prune=now`: `.git` went from 12 MB to 1.2 MB, `git fsck` is silent, no reachable object was lost |

## 4. What was checked and found clean

Each of these is a "no" that took a command, so they are listed rather than claimed:

- **No `TODO`, `FIXME`, `XXX` or `HACK` in the source.** The only matches are test fixtures that search for the string
  `TODO` on purpose.
- **No `dbg!` anywhere**, and `println!`/`eprintln!` only in `main.rs` and the seven `px-*` programs, which print to a
  person or to a line protocol by design.
- **No `panic!` outside a `#[cfg(test)]` module** — checked file by file, comparing each occurrence's line number with
  where the test module starts, because a grep cannot tell you which side of the fence a line is on.
- **No `unwrap()` or `expect()` in `crates/server/src/lib.rs`**, the file that turns untrusted bytes into decisions.
- **`unsafe` only in `proxtrace-platform`**, and `proxtrace-core` is `#![forbid(unsafe_code)]`. Two mentions elsewhere
  are a comment and the `forbid` itself.
- **No orphaned module files** — every `crates/*/src/*.rs` is declared by a `mod` or is a binary target in a manifest.
- **No tabs, no trailing whitespace** in any `.rs` or `.md`.
- **One executable bit**, on `clients/proxtrace_agent.py`, which is a script.
- **All 147 files are LF** in the index and the working tree.
- **No binary blobs** in the tree: everything tracked is text, and the largest file is 264 KB of decision record.
- **`cargo build --workspace --release --locked`** succeeds, and leaves `Cargo.lock` untouched.
- **The documents are checked by tests** — links, paths, tools, `px1.` codes and the release fingerprint — so those were
  not re-checked by hand here.
- **`git fsck` is silent** after the gc.

## 5. What was deliberately *not* changed

- **History.** Nothing was rewritten, no commit was squashed, no message was tidied. The record of what was tried and
  thrown away is the reason this project can be audited at all, and a rewritten history would be a different project
  wearing the same name.
- **`notes/pasted-log.md` and `notes/raw-dump.md`.** They are raw conversation, `.gitignore`d on purpose, and a scan for
  tokens, e-mail addresses and phone numbers found none. They are the project's own working material and deleting them
  would not make the repository cleaner, only shorter.
- **Historical "six" statements.** `notes/DECISION-RECORD.md` and `spec/PROXTRACE-SPEC.md` say "the six tools" and "the
  six headers" in places where six was true when it was written. Those are records of a decision at a time, not claims
  abut today; the current count is in `docs/TOOLS.md` and `docs/PROTOCOL.md`, which are checked against the code.
- **`spec/RED-TEAM.md`'s `/v1` ids.** They are stale and O-31 says so; deciding whether to revive the ledger or retire it
  is a design decision, not a cleanup.
- **`#[allow(clippy::too_many_arguments)]` on `Live::new`.** Nine arguments is a smell, and the allow documents an
  accepted one. Restructuring it is a patch with a reason of its own, not a line in a vet.

## 6. Residual risk, said plainly

1. **No clippy and no rustfmt.** CI does not run either, and the toolchain in this environment does not have them
   installed, so a gate cannot be added and honestly verified in the same pass. **This is the largest gap the vet
   found.** It is O-37.
2. **Pinned actions will age.** A pin is only better than a tag if somebody moves it; `.github/dependabot.yml` now
   proposes the moves weekly for both `cargo` and `github-actions`, which turns "ageing silently" into "a pull request".
3. **One person holds the only signing key**, in a workspace snapshot. Documented in `docs/SECURITY.md` §3 and in §1
   above, and not fixable by a commit.
4. **The master branch has no required reviews**, because there is one maintainer and a rule with nobody to satisfy it
   would be theatre.
5. **Nothing here proves absence.** Every "clean" above is "the checks listed found nothing", which is a weaker sentence
   than it looks, and the only honest way to write it down.
