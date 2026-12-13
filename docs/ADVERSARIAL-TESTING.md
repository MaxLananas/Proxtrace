# Adversarial testing

`spec/RED-TEAM.md` is a program of 288 named adversarial tests across 17 domains — transport, protocol conformance,
authentication, pairing, policy, the path jail, process execution, tools, the tunnel, abuse control, configuration,
audit, the window, performance under chaos, supply chain, agent usability, and docs drift. Each one names an adversary
and an oracle, and the rule at the top of that document is:

> every artifact in the spec has at least one named adversary and one automated oracle. If an artifact has no test ID
> here, it is not implemented.

That is the intention. This page is about **what is actually true today**, because a document that promises adversarial
testing and delivers assurances is worse than no document at all.

---

## 1. What is implemented

**626 tests**, run by `cargo test --workspace` on Linux in CI and compiled on Windows, under `RUSTFLAGS=-D warnings`
(there is no such thing as a passing warning here). They are ordinary Rust tests, not the RT program: what they share
with the RT program is the *naming* convention — a test is named after the thing it refuses.

The security-relevant ones, by area, with the file to read:

| area | tests that exist | where |
| --- | --- | --- |
| the folder line | `a_path_that_leaves_is_refused_and_the_code_says_which_kind`, `a_path_escape_is_refused_by_the_folder_line`, `an_absolute_path_is_refused`, `a_path_outside_the_root_is_refused_even_though_the_app_checked`, one test per `RefusalKind` | `crates/core/src/jail.rs` |
| signatures | `a_good_signature_verifies_once`, `a_body_edit_breaks_the_signature`, `a_request_from_ten_minutes_ago_is_refused`, replay refused on the second use | `crates/core/src/auth.rs` |
| the gate | `a_missing_protocol_header_is_refused_before_authentication`, 401 before pairing, 401 for a second key, 400/413 for a malformed or oversized request | `crates/server/tests/server.rs` |
| pairing | code is 12 characters, wrong code costs a cooldown, a code expires, a code is single use, a second agent is refused, `nothing_is_answered_until_a_human_hands_over_the_code` against the real binary | `crates/core/src/pairing.rs`, `crates/app/tests/app.rs` |
| policy | rows per tool, a tool set to deny runs nothing and asks nobody, `fs.delete` with `expect` always asks, a change set back is forgotten | `crates/core/src/perm.rs`, `crates/app/src/live.rs` |
| tools | `a_tool_that_nobody_approved_is_not_started`, `a_tool_whose_bytes_changed_is_no_longer_approved`, `a_tool_that_writes_is_refused_by_a_read_only_session`, `a_shell_call_without_an_explanation_is_refused_and_nobody_is_asked` | `crates/app/src/approval.rs`, `crates/server/tests/server.rs` |
| the record | `a_chain_continued_across_two_runs_still_verifies_as_one`, `a_redacted_record_still_verifies_as_a_chain`, an edited line fails verification | `crates/core/src/audit.rs` |
| updates | a manifest from a foreign key, from the future, naming another file, or naming a different hash — each refused; a file that does not match the published hash is refused before it can replace anything | `crates/app/src/release.rs`, `verify` |
| the tunnel | address extraction from three shapes of helper output; the helper's own signature is not an update signature | `crates/tunnel`, `crates/app/src/install.rs` |
| the client | the shipped client pairs with the real binary and reads a file back, through the real signing code | `crates/app/tests/agent_client.rs` |

If you want to know whether a claim on this page is real, the test name is the claim and `cargo test <name>` is the
check.

## 2. What is *not* implemented

This is the honest list.

- **The RT ids themselves.** Nothing in the repository is called `RT-D1-01`. The program document was written against
  an earlier protocol (`/v1/…`, `hx0`) and the implementation moved on; what exists is the suite above, which covers
  much of the same ground under different names and does not cover all of it.
- **Fuzzing.** There is no `cargo-fuzz` target for the HTTP parser, the jail's lexical half, the JSON manifest reader
  or the tool line protocol. Those are the four places where untrusted bytes become decisions, and they are tested by
  hand-written cases only.
- **Soak and fault injection.** Disk full, clock jumps, sleep/resume, antivirus locking the binary mid-run, and a tunnel
  that flaps every thirty seconds are *designed* for and partly tested (the record fails closed, the tunnel restarts),
  but there is no 8-hour test that runs any of it on purpose.
- **Mutation testing.** There is no run of `cargo-mutants` against the policy or the jail. A surviving mutant in
  `policy::decide` is exactly the class of bug that reads fine and is wrong.
- **A concurrency soak.** The ask/answer path is tested for the deadlock that recursion would cause, and the mutex is
  never held across a wait, but no test hammers the server with 200 in-flight requests.
- **An external audit.** Nobody outside this project has reviewed it. There has been no pentest and no professional
  code review.
- **The coverage ledger.** See §3.

## 3. The ledger, and what happened to it

`spec/ledger/coverage.yaml` maps every artifact in the specification to RT ids, and `spec/tools/coverage_check.py` is
supposed to fail the build when an artifact has no adversary or an entry points at a test that does not exist. The
intent is good and it is the right shape.

It does not currently work. Run it and it stops at:

```
$ python3 spec/tools/coverage_check.py
section end not found: '**Universal limits'
```

The checker parses the specification with markers that the specification no longer has, so it cannot build its
inventory, so it cannot check anything — and it is not in `.github/workflows/ci.yml` either, which is why nobody
noticed. The ledger's promise ("adding a config key, tool, cap, error code, endpoint or state without adding a ledger
row is a CI failure by construction") is **not true today**. It is recorded as O-31 in `notes/OPEN-ISSUES.md`.

What is true instead: the documents that tell an agent what to do are checked against the source.
`every_code_the_note_names_is_one_the_program_sends` and its sibling for the guide scan every `px1.` token in the
generated text and fail unless the build can send it. That idea — *the document is a test fixture* — is the one worth
keeping from the ledger, and it is the one that is implemented.

## 4. How to attack it yourself, in ten minutes

You do not need to trust this page. `proxtrace serve --workspace DIR --port 0` and `clients/proxtrace_agent.py` are
enough to try everything below, and the session record will show you what happened. Replace `ADDR` with what `serve`
printed.

| try | what you should see |
| --- | --- |
| `grep '"px1\.' -r crates` | 102 refusal codes, each one a sentence an agent can act on |
| a request with no `x-px-sig` | `401 px1.auth.bad_signature` |
| the same request sent twice (same nonce) | the second is `401`. The nonce is remembered for 120 s |
| a request signed for `x-px-ts` ten minutes ago | `401`. The window is 30 s |
| a request signed for another session id | `401`, and it looks exactly like the two above, on purpose |
| `--path ../../etc/passwd` | `403 px1.jail.parent_escape` |
| `--path C:\Windows\win.ini` | `403 px1.jail.drive_letter` |
| `--path notes.txt:hidden` | `403 px1.jail.alternate_stream` |
| a symlink inside the folder pointing outside, then a read through it | refused at the *second* half of the folder line |
| a pair `begin` while another agent is admitted | refused |
| a wrong pairing code | refused, and the next attempt is refused for 30 s with `px1.pair.cooldown` |
| a `pwsh` call with no `explain` | `px1.pwsh.no_explanation` — *before* anybody is asked |
| a tool in the tools folder that nobody approved | it is listed, it does not run |
| a tool that was approved, then rebuilt | it goes back to *changed since approval* |
| edit the record with `sed` and run `proxtrace report` | the chain reports a break and names the line |
| kill the app while the tunnel is up | `cloudflared` dies with it; there is no orphan |
| delete a config file | the app says so out loud rather than inventing defaults |
| set `privacy: full` and write a path | your user name appears in the record, which is the setting doing what it says |

## 5. What a red-team pass would look like, for the two tools that need one

`pwsh` and `shot` are the only tools whose authority is outside the folder, and neither has been through anything like
this list. A pass would be:

- **`pwsh`**: a command that writes outside the folder (works, and must — the question is whether the *record* shows it
  and whether the ask was honest); a command that reads an environment variable that is not whitelisted (should see
  nothing); a command that runs for longer than the job's wall clock (killed, with a sentence rather than a hang); a
  command that spawns a child that outlives it (the job object should take the tree); a `cwd` outside (refused); a
  command line that is 8 KiB long (truncation is a lie — the question is which lie); a command that prints binary
  garbage onto the tool's own stdout channel (must not be read as a protocol line).
- **`shot`**: a capture on a locked workstation (must fail with a sentence, not an empty png); a capture into a
  read-only folder; a capture that lands on a file that already exists; a capture while another tool is writing; and a
  check that the png's declared dimensions match what was captured.

Both lists are written here rather than in `spec/RED-TEAM.md` because they are about *these two tools*, which did not
exist when that document was written.

## 6. The one claim this page will make

Nothing here has been proven by an adversary who is not the author. What has been done is that every refusal the
program can give has a name, every name has a test or a reason it does not, and the list of what is missing is written
down where the next person will find it rather than left to be discovered by the person who needed it.
