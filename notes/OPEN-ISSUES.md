# Open issues

Not fixed, not investigated, recorded so it is not lost. Nothing here is committed until the issue is either fixed or
judged to be by design, so this file is untracked on purpose.

## O-1. One workspace bleeding into another — **fixed in 1.8.4**

**What was done (1.8.4):** all three machine-wide faces are keyed by workspace now, and the third one is gone.

- `paired.json` → `workspaces/<hash16>/paired.json`, the same folder the policy already used. The second folder now
  starts unpaired unless a person let that agent into *that* folder, and `proxtrace forget` takes `--workspace DIR`
  (without it, every folder's remembered agent is dropped). Tested end to end in `app/tests/app.rs`, test
  `one_folders_admission_is_not_anothers`: pair in one folder, open a second, the same key is refused with 401.
- `audit/session.jsonl` → `audit/<hash16>/session.jsonl`, one chain per folder, so nothing interleaves and a chain
  that verifies still means what it says. `proxtrace report` sums every folder's record and names none of them.
- the journal: **removed**, not keyed. It was one file for the machine and its entries held *relative* paths, so an
  undo in folder B re-admitted folder A's path through B's jail. Copying it per folder would have kept a second copy
  of every replaced file in a place the person has to remember to look; the record is the promise now, not the undo.
  `delete` was already `deny` by default and stays there.

---

## O-1, as reported

**Reported by** the owner, from use, 2026-12-12. Version on the machine at the time: 1.8.2 (1.8.3 was published while
the report was being written down; it is not known whether the machine had updated).

**Their words:** "when i have one workspace on and i open another workspace the first workspace bleeds into the other
one."

**What that means, as far as it goes:** the second workspace's window/session shows something that belongs to the first
— and they are not sure enough to call it a bug, which is fair, because there are two very different things it could be
and only one of them is wrong.

**Not yet established, and needed before touching code:**

1. Was the first window still open and running when the second was opened, or had it been closed and was "on" in the
   sense of "still in the list"?
2. Which tab showed the other workspace's content — Session feed, Journal, Policy, or the header (folder path, agent,
   address)? The answer names the subsystem.
3. Was it the other folder's *files* (visible through `fs.list`/`fs.read`), its *journal* (writes that can be undone),
   its *policy* (capabilities, grants, patterns, tool modes), or its *session* (agent name, pairing code, address)?
4. Did the second window open in a second process (two tunnels, two addresses) or in the same window (one address, the
   folder line changed)?

**Where to look first, as questions rather than conclusions** — nothing below has been checked:

- **The per-machine state that is keyed by nothing.** `audit.log`, the journal directory and the app dir are opened from
  the app dir, and a policy is keyed by workspace path. If the journal is per-machine rather than per-workspace, a new
  workspace's Journal tab would show the previous workspace's writes, and `undo` would offer to take one of them back.
  That is the most likely shape of "bleeds into" and the most serious, because undo crosses the boundary rather than
  just the screen.
- **A `Live` that is rebuilt rather than reset.** If returning to the launcher keeps the process and builds a second
  `Live`, any field not reset (feed, ignoring, tool_rows, expanded, agent_name, session, code, address) carries over.
  `Live::new` builds them all, so this would have to be a path that reuses one.
- **Two processes at once.** There is a single-instance guard for the tunnel helper, and the invariant list says one
  process instance per user. If a second instance is allowed, two windows, two servers and two pairing rooms exist at
  the same time and the user's "bleeds into" may be two windows showing each other's text in one terminal.
- **The launcher's history.** `opened.json` is one list with one `last`, and the cursor starts on `last`. Opening the
  second folder while the first is running could make the first folder the "last" one again on the way back.

**Answers from the owner, 2026-12-12 (the four questions above):**

1. The first workspace was **running** — its window was still up, not merely remembered in the list.
2. The bleed was seen in the **Session feed and the header**.
3. "**i think all**" — files, journal, policy and session all seemed affected.
4. Second process or same window: **unsure**.

**What the code says, read after those answers — no reproduction attempted, nothing changed.**

Three things are kept per *machine* when they should be per *workspace*, and one of them explains the header and the
feed:

- **`paired.json` is machine-wide, and it is handed to the pairing room at startup.** `main.rs` (~line 493) does
  `paths::load_paired(&dir)` and passes the result to `PairingRoom::already_paired(name, public)`. So the second
  workspace starts **already paired with the agent the first workspace admitted**: its name is in the header, the
  handoff note is the "welcome back" variant addressed to it (`live.rs` ~290), and its key is admitted without a code
  and without a person letting it in. That is the header, it is the feed, and it is the session. It also defeats 1.8.2's
  admission default for every workspace after the first.
- **`journal` is machine-wide** (`paths::journal_dir` = `app_dir/journal`), while journal entries name paths *relative
  to their own workspace*. So workspace B's Journal tab lists workspace A's writes, and `undo` in B restores A's bytes
  at B's path of the same name — or deletes a file in B that A created in A. This is the one that is worse than a
  display problem: it is the write guarantee crossing the folder line. **Confirmed** rather than assumed: the kernel
  calls `journal.capture(at_ms, requested, ...)` with the *relative* path the caller asked for, so entries hold
  `docs/readme.md` and not an absolute path, and `undo_last` re-admits that relative path through B's jail — which
  allows it. A side effect: `undo_last` always takes the newest entry, so while A has a newer entry than B, B cannot
  undo its own writes at all; the key refuses or acts on A's.
  **A comment that lies:** `crates/journal/src/lib.rs` line 40 says `path` is "Absolute, as it was written". It is
  not. Reading that comment is how a careful person concludes this issue is harmless, which is very nearly what
  happened here.
- **`audit/session.jsonl` is machine-wide** (`paths::audit_dir` = `app_dir/audit`, one `session.jsonl` per machine,
  appended by both processes). Two hash chains interleave in one file, so verification of that file will report a
  break, and nothing in a line says which folder it happened in.

**The one thing that does not bleed, as far as reading goes:** the policy. `policy_path` is `workspaces/<hash of the
folder>/policy.json`, so capabilities, grants, patterns and tool modes are per workspace. If the owner saw policy
bleed too, that is a fourth finding and a more surprising one.

**Still not known:** whether item 4 was two processes or one window. It no longer matters for the three findings above
— all three happen with two processes, and would happen with one window switching folders too — but it matters for
whether there is a fourth bug in the launcher's `opened.json`/`last` handling.

**What the note is for:** so that the next session starts from the report rather than from a guess, and so that the
answer to "is this a bug?" is written down with the evidence that settled it.

**Do not fix this until the four questions above are answered.** A "fix" for the wrong one of these four would be a
change to the journal, the audit log or the launcher that makes a real problem harder to see.

## O-2. `sys.info` says "nothing about you" and sends your username

Found while playing in a live session, 2026-12-12, by calling every endpoint an agent can reach.

The Tools tab shows, for the `sys.info` row, the summary: *"the operating system, the architecture and how many cores,
and nothing about you"*. The payload is:

```json
{"os": "windows", "arch": "x86_64", "cpus": 12, "host": "<machine name>", "user": "<account name>"}
```

`user` is `USERNAME` out of the environment. Two contradictions, and they point the same way:

- The sentence a person reads to decide whether to allow it is false in its last four words. Nobody reading "and
  nothing about you" expects an account name to leave the machine.
- The tool declares **no capabilities at all** (`caps: &[]`), while `env.get` — the tool whose whole job is reading a
  short list of harmless names out of the environment — is refused on this session because `env` is `deny`. So the
  permission row and the payload disagree: the same fact is refused through one door and handed over through another.

The hostname has a defence in a comment ("a session that is already paired already knows which machine it is talking
to") and it is a real one. The account name has none. Either `sys.info` loses `user`, or it grows a sentence that says
what it sends and a capability row that matches, and the person's Tools tab stops claiming otherwise.

**Fixed in 1.8.4, the way this note preferred:** `user` is gone from the payload — `sys.info` answers `os`, `arch`,
`cpus` and `host`, and `server/tests/server.rs` asserts that exact set, so a field added later has to be argued for in
the test rather than arriving quietly. The catalogue summary reads "the operating system, the architecture, how many
cores, and this machine's own name". The account name was not given a capability row: the capability was for reading
the environment the agent's own process runs in, and this endpoint was never about that.
