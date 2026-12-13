# Open issues

Not fixed, not investigated, recorded so it is not lost. Committed as of 1.8.4, because an open question that only
exists on one laptop is a question that gets asked twice. Nothing here is built until it is either done or judged to be
by design, and each entry says which questions have to be answered before a line of code.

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

---

## O-3. A session row cannot be opened, and the record does not hold what opening it would show — **fixed in 1.8.6**

**Reported by** the owner, 2026-12-13, running 1.8.5: *"i didnt want it to be in tools i wanted it to be in session.
youd do enter on the audited tool and see the parameters and everything."*

**The request, plainly:** on the **Session** tab, put the cursor on a line — a tool call, a write, an edit — press
Enter, and see what that act actually was: the arguments, the tool's command, the path, the size, how long it took, the
record's sequence number and hash, whether a person was asked and what they said. The Tools tab already has Enter to
open a tool; the Session tab is the one people are looking at when they want to know *what just happened*.

### The half of this that is not a UI problem

The screen cannot show the parameters because **the record does not contain them**, and the record is the only thing
the screen reads. `feed.rs` follows `audit/<hash16>/session.jsonl` from a byte offset and keeps `(at, kind, detail)`.
What `detail` holds today, per act:

| act | what the record says | what it leaves out |
|---|---|---|
| `read.intent` | the path | — |
| `write.intent` | `path (18 bytes)` | the bytes |
| `edit.done` | `path (1 places, 90 bytes)` | the text found, the text put there |
| `tool.intent` | `tool command` | the `args` object |
| `env.intent` | the variable name | — |

That is deliberate and correct: `detail` is a **summary**, because the record must not become a second copy of the
folder, and a `write` body is the folder. So "show the parameters" is a decision about what gets written down, made
before a single key is bound.

### The decision to make (three options, one recommendation)

1. **Widen `detail`.** Cheapest to build, wrongest: every write body and every edit's two texts go into the chain, the
   chain becomes as large as the folder, and a secret pasted into a file is now in `%APPDATA%` twice — once where the
   person put it and once in a file they never open. Also breaks the property that the record is cheap to hand to
   somebody (`proxtrace report` would print a folder).
2. **A bounded echo kept in memory by the server, per session.** The last N calls (N small, 64) as they were sent, with
   text bodies replaced by their size and hash. Not the record, not evidence, gone when the app closes — and that has to
   be said on the screen, in the same breath as the detail, or people will treat it as the record. Costs nothing on
   disk and leaks nothing new: the request already crossed the wire.
3. **A second file, `audit/<hash16>/detail.jsonl`, keyed by `seq`, written after the act.** Survives restart, is not part
   of the chain, may be lossy or dropped without the chain noticing. More useful for "what happened yesterday", more
   work, and it puts arguments on disk — which is option 1's problem at a smaller size unless the same body-replacement
   rule applies.

**Recommendation: 2 now, 3 later if wanted.** The chain keeps saying exactly what it says today — that is the promise
this program has spent five releases making — and the window says *"this is what the app still remembers, not the
record"* above the parameters. Then the Enter key has something true to show.

### What it looks like when built

- Session rows gain a selection that Enter can act on. There is a cursor (▸) and the focused row's detail already
  marquees; Enter is unbound there.
- The detail pane takes the bottom of the tab, the way a tool's detail does on Tools, and closes on Enter again or on
  Escape.
- For a **tool call**: the tool, the command, the arguments as given, the manifest's hash and the version, the deadline,
  the outcome, and how long it took.
- For a **write**: the path, the byte count, whether the file already existed, and the hash of what was written — never
  the text.
- For an **edit**: the path, how many places, the delta in bytes, and the two texts **truncated to one line each**, with
  a character count beside them.
- For a **refusal or an ask**: the code, the reason in words, who was asked if anybody was, and what they said.
- For every row: the `seq` and the `rec` from the chain, so a person can find the same event in the file.

### Not established, and needed before code

1. Is the detail a pane that takes the bottom third, or a full-tab view with Esc to return? (The pane keeps context; the
   full tab fits a tool's arguments.)
2. Does Enter **on the Session tab** need to work when the app is showing a session that has ended (reading back an old
   `session.jsonl`)? Today the feed only follows the current file.
3. When N is exceeded and old calls fall out of the echo, does the pane say "no longer remembered" or simply not offer
   Enter on those rows? (Recommendation: say it, in the hint, and leave Enter bound.)

---

## O-4. Two workspaces in Documents, and the app does not list them — **answered in 1.8.6: not a bug**

**Reported by** the owner, 2026-12-13: *"i have 2 workspaces in Proxtrace in documents and the app doesnt show them."*
No code until the cause is known, at the owner's instruction.

**Two very different bugs share that sentence, and they need different answers:**

1. **The list is right and it is not a list of folders.** A workspace appears on the open screen only after it has been
   *opened* — being created in Documents is not being known to Proxtrace. If the two folders were made by hand (or by
   `proxtrace init` from a terminal) and never opened through the window, their absence is the design working, and the
   fix is the open screen needing a "this folder, by path" entry rather than a list.
2. **The list is wrong.** They were opened from the window before and are missing now, which means the remembered list is
   not being written, or is being written per-workspace and read machine-wide, or is keyed by a hash that changed
   between 1.8.3 and 1.8.5.

**Answered 2026-12-13, so it is case 1 — the list is right and it is not a list of folders.**

The folders in `Documents\Proxtrace` are `abc`, `test` and `yest`. The new one, `yest`, displays. `opened.json` reads:

```json
{"last":"…\\Documents\\Proxtrace\\yest","opened":[{"at_ms":1797106518865,"path":"…\\Documents\\Proxtrace\\yest","times":1}],"schema":1}
```

One entry, one folder, `times: 1` — so `abc` and `test` have never been opened through the window, and the launcher is
showing exactly what it remembers. Nothing is broken and nothing is being lost: **`o` on the launcher already opens any
folder by path** (`Launcher::open_by_picking`), which is how `abc` and `test` get onto the list.

**So the bug is discoverability, not memory.** A person who has made two folders by hand, or with `proxtrace init` in a
terminal, sees a list of one and concludes the app cannot see them. Two candidate fixes, neither built:

1. **Say what the list is.** One line under the heading: *"folders this machine has opened. `o` opens any other by
   path."* Cheapest, and honest about what the list means.
2. **Show the neighbours.** When the folder open last has a parent with other folders in it, list them greyed under a
   heading *"also in Documents\Proxtrace, never opened here"*, and opening one adds it. More useful, and it puts the
   folders a person actually made in front of them instead of behind a key they have to know. Costs a directory read and
   a decision about what counts as a workspace — today there is no marker file, so any folder would qualify, which is
   probably wrong (an agent working in a random folder would see a list of everything next to it).

**Update, 2026-12-13 (O-9 item 2): the sentence this fix added is to be removed.** The key guide at the bottom of the
same screen already reads *"O pick a folder"*, so the sentence explained the list and then repeated a key that was
already visible two lines down; the owner's preference is neither. What stays is the empty-list line — *"No folder has
been opened on this machine yet"* — because a blank body cannot be told from a screen that failed to draw. Nothing
replaces the sentence: the list is the list, and the keys are the keys.

---

## O-5. An agent cannot tell "this will wait for a person" from "this will run now" — **fixed in 1.8.9**

**Found** while testing 1.8.5 over a tunnel, 2026-12-13.

`/px1/self` reports each tool and whether it is **allowed**. It does not report the *mode*, so an agent has no way to
know that a `write` in `ask` mode will hold for up to two minutes until somebody presses a key. The handoff note does
not say it either. A client with a 30-second timeout gives up, retries, and the retry queues behind the first held
request — which from the agent's side looks like a broken app, and from the person's side looks like an agent hammering
the door.

**Two candidates, no decision:**

- One sentence in the handoff note: *"a change may wait up to two minutes for a person; that wait is not a failure."*
- A field per tool in `/px1/self`: `"may wait": true`.

The first tells an agent how the app behaves. The second tells it something about the person's attention, which is a
thing this program has so far declined to leak — worth weighing before it is added, and the recommendation is the
sentence.

**Decided and built (1.8.9): the sentence, and not the field.** Both note forms now carry it: *"A change may stop and
wait for a person: up to two minutes, and a request that has not answered yet is not a failure. Wait for that answer
rather than sending the request again, because a second one queues behind the first."* The field was not added, for the
reason above: it would tell an agent when somebody is at the keyboard, and the sentence tells it what it needs — that
waiting means a person is being asked, and that a retry makes the queue longer rather than the answer arrive sooner.

---

## Decided against: allowing paths outside the workspace

**Asked for** on 2026-12-13 (*"allowed … should reach outside the workspace … allowing it is like its part of the
workspace"*), **withdrawn by the owner on 2026-12-13**: *"forget about this agent allowed and lending idea lets just keep
the ignore one."*

Recorded so it does not get built by accident: **`lend` stays read-only and no policy grant reaches outside the
workspace.** *Kept out* (`--ignore`, the `i` key) stays what it is — things inside the workspace the agent cannot see —
and *allow* stays scoped to the folder that was opened. The design was written up as D-162 in the decision record; that
part stands as the reason it was not done in 1.8.5, not as a plan.

---

## O-6. Copy the door's three lines when an agent is at the door — **built in 1.8.6**

**Reported by** the owner, 2026-12-13: *"another note when the agent is on the door make it also auto copy the 3
liner."* No code until the question at the end is answered.

**What the three lines are.** The Session tab draws this, and only while a code exists (`render::session`):

```
hand this to the agent, all of it:
  Address https://<the tunnel's name>.trycloudflare.com
  Code    000000000000
  Session ses_00000000000000000000000000
```

Today that block is drawn and nothing else happens: the person retypes or hand-selects the address, reads the code
out loud, and hand-selects the session id. The handoff note (the long one, `c` to re-copy) is a different thing, and it
deliberately has **no code in it** — `handoff.rs` says why: *"the code is read out by a human, and a note with a code in
it can be forwarded."*

**The conflict, said plainly.** Auto-copying all three lines puts the code on the clipboard next to the two things the
person is already pasting into the agent — one Ctrl+V and the agent has the code, and the step that was supposed to
prove a person is at this machine becomes a formality the agent can satisfy on its own. Any process running as that
user can also usually read the clipboard, so the code would sit in a place far more readable than a window.

**Three shapes, and what each costs:**

1. **Copy all three lines, as asked.** One paste, no retyping. Cost: the code travels by clipboard, and the pairing rule
   weakens from "a human read it out" to "a human pressed nothing, it was already there".
2. **Copy Address and Session; leave Code on the screen.** Saves exactly the two facts that are painful to retype and
   keeps the one fact that has to cross by voice crossing by voice. Consistent with what `handoff.rs` already decided.
3. **Copy all three, but on a key (`c` or Enter on the door block) rather than automatically.** Same content as 1, but it
   is an act the person took rather than something that happened while they were reading — and `c` already exists for
   re-copying the handoff note, so this extends a key that is already there.

**Recommendation: 2, with 3 as the escape hatch** — auto-copy the two lines that are miserable to retype (address and
session id, and the address changes on every tunnel), and let a key copy all three for the person who has decided that
is what they want. The owner's threat model is the owner's to set; this is what the code says, not a veto.

**If it is built, one detail that will bite:** the door block is redrawn when the tunnel address arrives, because the
address it names changes from loopback to the tunnel. So the copy has to happen again on that change — a clipboard
holding `http://127.0.0.1:…` for an agent on another machine is worse than an empty one, and it looks correct on screen.
The hook is where `self.code = Some(...)` is set in `pump_notices`, and again wherever `self.address` is replaced while
a code is pending.

**Decided 2026-12-13: all three lines, automatically** (shape 1). The owner was shown the tradeoff above and chose it,
which is their call to make — it is their machine and their agent. Recorded here so the code is not later "corrected"
back to shape 2 by somebody reading `handoff.rs` and concluding the copy was an oversight: it was not, it was decided.

What that means when it is built: the clipboard holds the address, the code and the session id the moment an agent starts
asking, and the handoff note (`c`) keeps its own rule — the long note still has no code in it, because the person who
pastes *that* one is pasting into a conversation that may be logged.

---

## O-7. The Policy tab looks bad and small — **fixed in 1.8.6**

**Reported by** the owner, 2026-12-13: *"make the permission much better ui wise … currently it looks bad. and small.
so figure smt out."* No code until the shape at the end is chosen.

### First, "small" is two different complaints and only one of them is ours

- **The type is small.** This app draws into a console window, so the letter size is the terminal's, not the program's.
  `Ctrl` + scroll wheel in Windows Terminal changes it, and Settings → Appearance → Font size sets it for good. A program
  that changed its own console font would be fighting the person who set it. **Nothing to build.** Worth one line in the
  README, because "the app is small" is otherwise read as a bug by everyone who meets it.
- **The tab is mostly empty.** That one is ours, and it is the real problem.

### Why it reads badly now

`policy()` calls `sectioned(...)`, which draws **one section at a time**. The first section is five short rows. So the
tab a person opens to find out what an agent may do shows five lines in a body with room for about twenty-eight, and the
other three quarters of the policy — the paths, the patterns, the ten unasked tools — are behind a rail they have to
notice and a `[`/`]` they have to know. Five rows of `Read Allow` in a mostly empty window *looks* like a broken screen,
and "Deny" in one column is a word with nothing beside it saying what was just turned off.

### What it should be: a page, not four pages

Everything below fits in 100×30 at the Standard breakpoint, and the tab already owns that space.

```
 Policy                                                              this machine · Documents\Proxtrace\test

 This agent may read and write here, and nothing else.
 Nothing is deleted, nothing runs, nothing of yours is lent out.

 WHAT MAY BE DONE AT ALL ────────────────────────────────────────────────────────────────────────────────
 ▸ Read        allow   ask    deny      reads a file it was given                         r
   Write      [allow]  ask    deny      replaces one whole, and makes new ones           w
   Delete      allow   ask   [deny]     takes a file away. there is no undo
   Lend        allow   ask   [deny]     reads one folder you lent it. never writes
   Env         allow   ask   [deny]     reads 12 named variables, and no others          e
   Enter flips the row under the cursor. A, S, D set all three ways.

 PATHS WITH THEIR OWN RULE ──────────────────────────────────────────────────────────────────────────────
   src/                          read, write        R and W choose. X removes the path
   secrets/                      read only

 KEPT OUT: THE AGENT IS NOT SHOWN THESE ─────────────────────────────────────────────────────────────────
   .git      target      *.env                                                      i adds a pattern

 WHAT EACH TOOL DOES WITHOUT ASKING ─────────────────────────────────────────────────────────────────────
   fs.list   ask     lists a folder it may read
   fs.read   ask     reads one file it may read
   fs.write  ask     replaces one file whole
   fs.delete ask     removes one file
   … 10 rows, 4 of them auto
   env.get is not here: the env row above decides it. sys.info and self never ask.
```

Four changes do most of the work, in order of how much they help:

1. **Draw all four sections at once.** The rail becomes an index with counts (`What may be done 5`, `Paths 0`,
   `Kept out 3`, `Unasked 10`) and `[` / `]` jump to a heading instead of swapping the page. The cursor still walks
   straight through.
2. **A verdict line at the top, in English.** Two sentences built from the five decisions plus the count of `auto`
   modes: *"This agent may read and write here, and nothing else."* / *"Nothing is deleted, nothing runs, nothing of
   yours is lent out."* This is the sentence everybody wants and no screen says. It has to be generated from the real
   state, never written by hand, or it becomes a lie the first time somebody flips a row.
3. **A clause beside every decision.** `Delete … takes a file away. there is no undo`. The names are not self-explaining:
   `Lend` and `Env` mean nothing to somebody seeing this tab for the first time.
4. **The decision drawn as three positions, with the live one bracketed** — `allow  [ask]  deny` — so the row reads as a
   switch with three settings rather than a word with a colour. `A`/`S`/`D` already set exactly this.

Smaller things that matter: a blank line between sections, headings with a hairline, `cap_width` 12 → 16 so `Delete`
does not touch its decision, and in a Narrow window the clause wraps *under* the name — the tab has rows to spare, so
two lines per row is a better trade than dropping the clause.

### Not established, and needed before code

1. **Page or page-and-a-half?** All four sections at 100×30 fits, but at 80×24 it does not: the choice there is to clip
   the last section and say so, or keep the one-at-a-time behaviour only on short terminals.
2. Does the verdict line count the *modes* ("4 changes run without asking") or stay to the five capabilities? Counting
   modes is more useful and more likely to go stale on screen — it has to be rebuilt whenever a mode changes, not once
   at startup.
3. Whether a row changed in this session gets a mark. `ModeRow` already carries `changed`; `PolicyRow` does not.

---

## O-3, O-4, O-6 and O-7 as built (1.8.6)

What shipped, and the part of each that is still true:

- **O-3** — `Enter` on a Session line opens the act underneath it: path, size, places changed, a tool's command and
  arguments, done or failed, and the refusal code if there was one. The detail comes from `Notice::Act`, held in the
  window's memory, matched to the record's line by kind, and the pane says *"as the window remembers it, not the record."*
  File text is counted and never kept. **Still not possible:** opening a line from before this window was started, and
  a full-tab view — it is a pane and stays one.
- **O-4** — not a bug. `opened.json` had one entry for the one folder that had been opened through the window; `o` opens
  any other by picking. The list now says what it is a list of, and names `o`.
- **O-6** — all three lines, copied when somebody starts asking and again when the tunnel address arrives. Decided
  against the rule in `handoff.rs`, on purpose, and written down in D-166.
- **O-7** — one page, four headings, a verdict in words, a clause per capability, two bracketed positions. On a short
  terminal the remainder is one line saying how much is left, and the page scrolls to keep the cursor in view.

**O-5 is still open**, and is now more visible than it was: an agent that does not know a request may wait two minutes
for a person will give up and retry, and the retry queues behind the first one. The sentence for the handoff note is
still the recommendation.

---

## O-8. There is no way to delete a directory — **built in 1.8.9**

**Asked for** by the owner, 2026-12-13, running 1.8.7 over a live session: *"add a delete directory"*. **Built in
1.8.9** as described below, with the four questions answered: `expect` counts files *and* folders and never the folder
itself, `delete_tree`'s mode can be `ask` or `deny` and never `run`, a folder that goes mid-walk stops the act with
`px1.fs.tree_partial` and a count of what went, and a symlink or junction is refused rather than skipped. The full
account is spec §8.2x.

### What happens today, exactly

`fs.delete` cannot remove a folder — not an empty one, not a nested one. The refusal is not a special case, which is
what makes it worth writing down: `Kernel::delete` reads the file's bytes first, *"so the answer can say how many were
lost"*, and a folder has nothing to read. So the agent gets

```
403  "there is nothing readable there, so nothing was deleted"
```

which is true about the read and misleading about the cause. An agent that reads that sentence learns "this path is not
a file", not "folders are not deletable", and the two lead to different next moves.

### Why this is not a one-line change

Three promises this program already makes collide at this feature, and the collision is the whole design:

1. **"Every change is recorded before it happens."** A tree delete must write one `delete.intent` line per file. One
   `delete.done demo` line for a folder is a record that says an act happened and cannot say what was in it — which is
   the one thing the record exists to answer. Every file also has to be admitted through the jail individually.
2. **"Nothing is taken back afterwards."** There is no journal (removed in 1.8.4, by decision). Recursion multiplies an
   irreversible act by the number of files, so a mistake at the root of the tree is a large, silent, permanent one.
3. **"A path that leaves the folder is refused."** A walk has to decide what it does with a **junction or a symlink** that
   points outside the workspace. Following one would delete outside the folder — the same class of bug as O-1, arrived
   at from a different direction — so the walk must refuse to follow links rather than reasoning about where they point.

### The shape it should take (three pieces, only two of which are the feature)

1. **`fs.rmdir` — an empty folder only.** One path, no walk, one record line, and a refusal that names the reason
   (*"that folder has things in it: 3 entries"*). This is the one scripts need most and the one that cannot go wrong.
   Cheap enough to do on its own.
2. **`fs.delete_tree` — a walk, with a count the caller has to state.** `{"path": "demo", "expect": 7}`: the caller says
   how many entries it believes are below the folder, the walk counts them first, and a mismatch refuses rather than
   proceeding. A stale count (the folder grew since it was listed) is then a refusal, not a surprise. The answer says
   what actually went: *"12 files, 3 folders, 4,096 bytes"*.
3. **Its own policy row, `delete_tree`, default deny**, rather than riding on `delete`. A person who allowed deleting one
   file has not agreed to lose a folder, and the tab exists to make that distinction visible.

### Questions to answer before a line of it is written

1. **Does `expect` count files, or files and folders?** Whatever it counts, the refusal has to say which number was
   wanted and which was found, or the first thing every agent does is guess.
2. **Is `delete_tree` ever allowed to run unasked?** The mode list would offer `run` for it like any other tool. The
   recommendation is that this one tool's mode is `ask` and stays `ask` — a person can allow the capability without
   being able to make it silent. That is a new idea (a mode that cannot be turned off for one tool) and needs deciding,
   not sneaking in.
3. **What happens to a folder that is deleted while an agent is walking it?** The walk will meet a path that has gone.
   Refusing the whole act half-way is the honest answer, and it means the act is not atomic: some files are gone and the
   record says which. That has to be true of the answer too.
4. **Symlinks and junctions**: refused and recorded as refused, or skipped with a line in the answer saying so? The
   recommendation is refused — a skipped entry is a folder that is still there after a "delete folder" succeeded.

### Not in scope

Undo. It was removed on purpose and this feature is exactly the act that would make somebody want it back; the answer is
the count in `expect` and the record, not a second copy of the folder.

---

## O-9. Five things the window says that it should not, and one place it puts a pane — **built in 1.8.9**

**Reported by** the owner, 2026-12-13, from screenshots of 1.8.7 on Windows. Not built, at their instruction. Five
changes, all small, and three of them are the same complaint from different angles: the window narrates what a key just
did on the line that is supposed to be for the next keystroke.

### 1. The launcher's settings screen has a footer that explains itself

Above the key guide, in grey:

```
these are this machine's settings, not this folder's. policy is per folder.
```

It answers a question nobody asked while standing on that screen — there is no folder open, so there is no folder's
policy for it to be confused with. Remove it. What remains above the rule is the helper line, which says something a
person can act on.

### 2. The folder list has a sentence under it

```
These are the folders this machine has opened. n makes one, o opens any other by path.
```

**This is the sentence 1.8.6 added for O-4, and it should go** — because the line it was apologising for is not the
only thing that names the keys: the key guide at the bottom already reads *"O pick a folder"*. So the sentence explained
the list and then repeated a key that was already on screen two lines down, in a space that is otherwise empty. O-4's
actual question — *why is my folder not on this list* — is answered by the phrase "folders this machine has opened"
being **in the heading or nowhere**, and the owner's preference is nowhere.

What must not be lost with it: an empty list still has to say *"No folder has been opened on this machine yet"*, because
a blank body is indistinguishable from a screen that failed to draw. That line stays.

### 3. `Enter` on a Session line puts a sentence on the key guide

Pressing `Enter` on a line sets the footer to *"open. this act is not remembered: the parameters are held only while the
window is open."* — which is the pane's own heading, said twice, on the line that is about to be needed for the next
key. Remove it: the pane already carries that sentence where the eye is (`as the window remembers it, not the record`,
and *"this act is not remembered: …"* as the pane's body when there is nothing to show).

### 4. Closing an opened line says so

*"closed. Enter opens it again."* The pane disappearing is the message. Remove it.

Both of these leave `Enter` with **no hint at all** on the Session tab, which is a deliberate consequence and not an
oversight: a key whose whole effect is visible in the frame does not need to announce itself, and the hint box is for
things that would otherwise be invisible — a save that failed, a path that was refused, an agent asking for something.

### 5. The pane is at the bottom of the tab; it should be under the line

`Enter` on a line currently gives the bottom two fifths of the tab to a pane across the full width, with the whole
middle of the frame empty between the last feed line and the pane's rule. The act being described and its description
are at opposite ends of the screen.

It should expand **under the line it belongs to**, the way a tool's detail already expands under the tool on the Tools
tab (`render::tools`): indent it, draw it immediately below the selected line, and let the rest of the list continue
underneath — so the list stays continuous and the reader's eye does not travel.

Two things to settle when it is built:

- **What happens when the open line is near the bottom of the feed?** The detail needs rows; either the feed scrolls up
  to make room (recommended — the line stays where the eye is) or the detail is clipped and says so.
- **Does the line's own summary stay visible?** It must. The pane's heading currently repeats `kind` and `detail`
  (`—read.done 230 bytes  as the window remembers it, not the record —`), which exists only because the pane is far from
  the line; once it is underneath, the heading can be the label and nothing else.

### Counting

Five changes, no new capability, no new endpoint. Tests to change: the launcher's footer test for item 2, the Session
pane tests for items 3, 4 and 5, and a new one for the settings footer being gone. The rail, the policy page and
everything from 1.8.6 stay as they are.

---

## O-10. Nine more things about the window, and two that collide — **built in 1.8.9**

**Reported by** the owner, 2026-12-13, from screenshots of 1.8.7 on Windows. Not built.

### Policy tab

1. **Delete the verdict.** The two lines above `WHAT MAY BE DONE` — *"This agent may read, write, delete and env here,
   and nothing else. / 8 of 10 tools run without asking, 2 wait for you, 0 are refused."* — go entirely. Added in
   1.8.6 as the answer to *"what can this agent do"* in English; the owner has seen it and does not want it. The page
   under it says the same thing five rows at a time, which is the form it is being asked to take.
2. **Empty sections must be reachable.** `[` and `]` currently *skip* a section with no rows (`jump_section` steps over
   it, which 1.8.5 did so a key would not look broken). They should land on `Paths` and `Kept out` even when both are
   empty, so the whole page can be walked with the two keys. Note the consequence: the rail keeps its `(empty)` label,
   and the cursor landing on a heading with nothing under it has to be obviously a place rather than a fault — probably
   the empty line (`no path has its own permission, …`) is what the cursor sits on.

### Tools tab

3. **The rows are all the same blue, so the cursor is invisible.** `render::tools` draws every name in `ACCENT`, so the
   selected row is indistinguishable from the other eleven — unlike the Session tab, where the cursor row is lit and the
   rest are not. Fix: name in `ACCENT` only when the cursor is on it, `DIM` or plain otherwise, exactly as the feed does.
4. **`Enter` on a tool should stop opening its detail, and no row should need selecting.**
5. **These two collide, and the collision is `a` and `x`.** If nothing is selected, `a` ("approve this program") and `x`
   ("take it off the list") have no target — and approval is by hash, per file, which is the whole ceremony behind the
   Tools tab in the first place. So the coherent reading is: **do (3), do (4)'s removal of the Enter-expand, and keep a
   cursor**, because a cursor that is visible is the only way two keys can name one row.
   **The consequence needs deciding:** the expanded detail is currently the only place the full hash of a program is
   written down. If `Enter` no longer opens it, the hash has nowhere to be seen. Options: put the hash on the row when
   the cursor is on it (it is 64 characters and will not fit beside a summary), put it in the detail line under the list
   the way `Limits:` already sits there, or move it to `proxtrace tools` on the command line and say so on the tab.
   Recommendation: the third, with the tab saying *"hashes are in proxtrace tools"* — a hash is something a person
   compares against a download page, not something they read in a window.

### Settings tab

6. **Changing a switch must not be announced in the key guide.** *"privacy is full. it applies to the next line written,
   not to the ones already there."* goes from the hint line; the value changing on the row is the message. (Same
   complaint as O-9 items 3 and 4, and the same answer: the hint box is for things that would not otherwise be visible.)
   Whether the row keeps a short note of its own is a separate question and the answer is yes — `full` alone does not say
   what `full` means.
7. **A cut-off detail should marquee rather than ellipsis.** The right-hand note on each settings row is `cells::fit`,
   which ends in `…`; it should slide like the feed's detail does, under the same `motion` setting. Two rows in the
   screenshot are cut (`what the record is allowed …`, `an agent asking may make on…`), and the second one is cut in the
   middle of a word.
8. **The export line should not explain itself.** *"it holds no secrets, so it is safe to keep or share."* stays out of
   the hint; the path is the message. (The claim is also not quite true in the way it reads — the export holds the
   record, which names paths in this folder — so it is not a sentence worth keeping anywhere.)

### Counting

Nine items, one collision, one consequence to decide (the hash). No capability changes. Tests: the verdict's absence,
the jump onto an empty section, the cursor's colour, `a`/`x` still acting on a row, the settings hint staying empty, the
marquee, and the export line.

---

## O-11. Remove the lend feature completely — **built in 1.9.0**

**Asked for** by the owner, 2026-12-13: *"remove the lend feature completely"*.

> **Done in 1.9.0.** Every row of the table below went, and the three consequences were decided as recommended: a policy
> file that says `lend` **loads**, the key is dropped, the file is rewritten, and one sentence says why (on the Policy
> tab and on the command line); `--lend` refuses out loud with a non-zero exit; no dead jail branch was kept — one root,
> one decision. Two things were found while building it: `@name` made a leading `@` mean two things, so with lending gone
> a leading `@` is an ordinary character (and `@invoices/C:\x` is now refused as an alternate stream rather than a drive
> letter, because a colon after a name can no longer be a drive hiding behind a lend); and a doubled separator in the
> middle of a path used to be refused as "rooted" for the same reason and is now just a spelling of the same name. Both
> are tests in `core/tests/jail.rs`. The forum-visible version is 1.9.0 and not 1.8.9 — `v1.8.9` was tagged and pushed
> before the work started, so the sentence says 1.9.0 and the release note begins with it.
>
> What it costs, said in the release note: somebody who was lending a `Downloads` folder has no replacement, and that
> work now means opening that folder as the workspace.

The original entry, kept as written before the work:

| where | what goes |
|---|---|
| `Cap::Lend` in `proxtrace-core` | the capability itself |
| `ENFORCED` in `settings.rs` | the `lend` row on the Policy tab |
| `crates/app/src/lend.rs` | `--lend NAME=PATH`, its parsing and its refusals |
| `Jail` | lent roots, `@name` addressing, `is_lent`, `LentReadOnly` |
| `Kernel::admit_path` | the refusal of a tool's path into a lent folder |
| `/px1/self` | the `lent` list, which is now always empty |
| Policy tab | the `lend` row, the `nothing is lent` note under `UNASKED` |
| docs | spec 8.2b, `notes/LENT.md`, D-... in the decision record |

### Consequences to decide before the first line is deleted

1. **A policy file that says `lend: allow`.** Every folder opened with lending on has one. Options: refuse to load (a
   working setup stops working on an upgrade), ignore the key silently (the file now says something untrue), or ignore
   it *and say so once* in the record and on the tab. Recommendation: the third — load the file, drop the key, and write
   one line saying it was dropped because lending is gone.
2. **`--lend NAME=PATH` on the command line.** This one must refuse out loud, not be ignored: a person who typed it
   believes a folder was lent, and silence would leave them believing it. *"lending was removed in 1.8.9; nothing is
   lent"* and a non-zero exit.
3. **What the deletion does to the jail.** With one kind of root the jail gets simpler — `is_lent`, `LentReadOnly`, the
   `@name` prefix and the "a tool may not touch a lent folder" clause all go. That is the good part of this change and
   it should be taken in full: no dead branch kept "in case".
4. **What the docs have to stop claiming.** Anything that says a folder can be lent: the README's feature list, spec
   8.2b, and the sentence in the handoff note if it mentions it. A removal that leaves the prose behind is a program
   that lies about itself.
5. **Version and release note.** A feature being taken away is the first line of the release notes, not a footnote:
   *"lending is gone; a folder outside the workspace can no longer be reached at all."*

### The one thing that gets harder

Nothing in the protocol reaches outside the workspace after this, so "one folder, and nowhere else" becomes true with no
qualification and no second code path — which is what the whole design wanted, and why the owner is right that the
feature was always the odd one out. What it costs: somebody who was lending a `Downloads` folder to an agent has no
replacement, and `Pictures`-style work now means opening that folder as the workspace instead. That is worth one line in
the release note too.

---

## O-12. Everything that is configuration should be YAML, not JSON — **built in 1.11.0**

**Built in 1.11.0**, as the two decisions below recommended: `serde_norway`, and an old file read-converted-kept. What
was actually built, and where it differs from the plan:

- **Four files, not six.** `settings.yaml`, `opened.yaml`, `workspaces/<hash16>/policy.yaml`,
  `workspaces/<hash16>/paired.yaml`. The `tools/*.json` row in the table below was wrong: a tool describes itself over
  the wire when it starts (`describe`), so there is no manifest on disk to convert. `keys.json`, `tools.json` and
  `helper/installed.json` stay JSON — they are bookkeeping rather than configuration, nothing a person edits, and none
  of them appears in an export.
- **The old file is renamed, not left in place.** `settings.json` sitting beside a live `settings.yaml` is inert and
  therefore a trap: edit it, nothing happens, conclude the program is broken. It becomes `settings.json.migrated`,
  which keeps the promise (nothing disappears on an upgrade) without the lie. **1.12.0 deletes it**, as promised: the first read that finds a YAML that parses removes the
  `.migrated` copy beside it.
- **The conversion happens at load, not at first save.** A person who upgrades has the new file before they have
  touched anything, and the sentence is not conditional on a save that may never happen.
- **One line, two places.** `config: settings.json was read and written as settings.yaml; the old file is kept as
  settings.json.migrated` on stdout, and the same sentence as a `config.migrated` entry in the record, written through
  the chain (`Kernel::note`) before anything is served so the record still verifies. Tested in
  `foundation.rs::a_note_about_a_converted_file_is_a_line_every_later_link_can_be_checked_against`.
- **Export is YAML with a comment at the top**; import accepts YAML and JSON, because every export in existence is
  JSON. A second bug fell out of the rewrite: `export` inserted `"pairing"` twice into the same object.
- **The record did not move.** `session.jsonl`, one object per line, and the reason is in the paragraph below.

The note as it was written before the work follows.

**Asked for** by the owner, 2026-12-13: *"replace everything config with yaml rather than json. check the rawnotes dump
ive mentioned it there."* The rawnotes say it plainly: *"always use yaml. unless json is required."* Not built, and this
entry is why: it is not a find-and-replace, and two of the decisions in it are the kind that should be written down
before they are made.

### What is JSON today, and what of it is configuration

| file | what it is | becomes YAML? |
|---|---|---|
| `%APPDATA%\proxtrace\settings.json` | this machine's switches | yes |
| `%APPDATA%\proxtrace\opened.json` | the folder list | yes |
| `<workspace>/.proxtrace/policy.json` | this folder's policy | yes |
| `workspaces/<hash16>/paired.json` | which agent was let in | yes |
| `tools/*.json` | a program's manifest | yes — the rawnotes wanted this first (*"a .yaml that defines the tool"*) |
| `--export` / `--import` files | settings and policy, moved between machines | **only if** old exports still import |
| `audit/<hash16>/session.jsonl` | **the record** | **no** |

**The record stays JSON, one object per line, and this is not negotiable for style reasons.** It is an append-only
chain: every entry carries the hash of the one before it, entries are written with a single `flush` before the act they
describe, and a partially written line is discarded on the next read. YAML has no such thing as a line — one entry can
span fifty of them — so a crash mid-write would leave something that cannot be told from a valid entry, and the chain
would lose the property that makes it worth keeping. `serde_json` is required here, which is the exception the rawnotes
themselves allow.

### The two decisions

1. **Which crate.** `serde_yaml` is archived and unmaintained; `serde_yml` is a fork whose provenance has been publicly
   questioned; `serde_norway` is a maintained continuation of `serde_yaml`'s API; `yaml-rust2` is a parser without the
   serde layer. This program is about trust and its only dependencies are ones that have been read, so the choice is a
   supply-chain decision and not a convenience: **`serde_norway` is the recommendation** (small, same API as the
   archived one, one maintainer but an explicit continuation rather than a rename), with a hand-written writer as the
   fallback if the maintainer situation looks worse on the day.
2. **What happens to a file that is already there.** The honest options: read JSON when the YAML is absent and write the
   YAML on first save (with one line in the record saying a file was converted); or refuse and tell the person to
   convert by hand. **Recommendation: the first**, and keep the old file for one release rather than deleting it, because
   a settings file that disappears on upgrade is the sort of thing people do not forgive.

### Also needed

- Every test that writes `settings.json`, `opened.json` or a policy by hand, and every test that reads a manifest, moves
  to YAML with it. That is the bulk of the work and the reason this is its own release rather than a fifth item in a
  list of bug fixes.
- The docs say "json" in a dozen places, and the README shows a settings file as JSON. Those become lies the day it
  changes, and a program that lies about its own files is worse than one with the wrong file format.
- `proxtrace export` writes something a person may paste into a chat. YAML's comments survive a round trip and JSON's do
  not, which is a real gain here: an export could say at the top what it is.

### Why it is not in 1.8.8

1.8.8 is three bugs the owner found by using the program (escape not cancelling, timestamps at zero, a sound that never
says what it decided). A configuration-format migration touches every file the app writes, needs a new dependency
chosen for supply-chain reasons, and has to convert existing files without losing them. Shipping that in the same commit
as three one-line fixes would give it the least attention in the release that needs it most. It is 1.8.9, on its own.

---

## O-13. The Policy tab's four sections should be four pages, like Settings — **built in 1.10.0**

**Asked for** by the owner, 2026-12-13, from the Policy tab of 1.9.0: *"why didnt you put stuff into their own section like
in settings? in What may be done you put the sections together seperated with the grey lines but i want them to go into
their own sections js like in settings. note this."*

**Built in 1.10.0.** The note below is what was recorded before the work, and it is kept as written.

### What is there now, and why

The Policy tab draws all four sections — `WHAT MAY BE DONE`, `PATHS`, `KEPT OUT`, `UNASKED` — one under the other on a
single page, each opened by a grey rule with its name in it, with the rail on the left acting purely as an index and
`[` / `]` jumping between them. That was a deliberate change in 1.8.6 (§8.2s): the tab used to draw one section at a
time, so it opened to answer *"what may this agent do"* with five rows in a body with room for twenty-eight, and put the
other three quarters of the answer behind a key nobody had been told about.

Two things have changed since that decision was made, and both weaken it:

1. **The verdict the one page was partly for is gone.** 1.8.6 added a two-line English summary above the first heading to
   make the single page answer the question at a glance; 1.8.9 deleted it (O-10 item 1) because the rows are the same
   answer. What is left is four rules and four headings between a person and the row they came to change.
2. **The rail is not an index any more, it is a table of contents with no pages.** It already lists the four sections and
   already says `(empty)` beside two of them, so it is telling a person *where* something is while the body insists on
   showing everything. Settings has the same rail and gives each section its own page; the two tabs look like they were
   written by different people.

### What to build

The Policy tab becomes four pages through the same `sectioned` / `settings_body` shape the Settings tab uses:

1. **One section per page.** The body draws only `view.active_section()`: its rows, then its own bottom notes, then the
   keys that act on it. The grey rules and the repeated `WHAT MAY BE DONE`-style headings go — the section's name
   belongs on the page's first line, drawn by `heading()`, which the Policy tab currently skips for the same reason the
   headings exist.
2. **The heading line comes back, and stops being a third copy.** `heading()` writes the section's name plus the
   sentence about what it is for, which is what Settings shows. The comment in `sectioned` that suppresses it for Policy
   (`"the policy tab draws its own headings and opens with a verdict"`) is now wrong twice over and goes.
3. **`[` / `]` and the rail select a page**, and `Up`/`Down` move inside it. The cursor must **remember the row it was on
   in each section**, so `]` and `[` are a round trip and not a reset — a person checking `Paths` and coming back to
   `What may be done` should be on the row they left, not at the top.
4. **An empty section is still reachable and still obviously a place.** §8.2x/O-10 item 2 shipped this and it gets
   simpler, not harder: the page shows its own empty sentence at full width (*"no path has its own permission, so the rows
   above cover the whole folder"*) with the parked cursor marker, and `policy_row()` stays `None` there so no key acts on a
   row that is not there.
5. **The notes that belong to a section stay with it.** The `env.get is not here…` line and the policy-migration `notice`
   belong under `Unasked`, at the bottom of that page, above the keys line — the same place Settings puts its keys.
6. **The key guides stay exactly as they are.** The owner, 2026-12-13, with a screenshot of Settings' `The window`
   page open: *"no need to update the control guide to that js no need to change"*. So Policy's footer keeps naming the
   keys it names today, and no line is added for `Enter` or anything else (O-17 adds the `Enter` behaviour without
   announcing it). The one exception is a guide line that says something **false** — see O-16, where the Settings guide
   promises `r open the folder this program is in` and `r` actually registers the program.

### The one thing that has to be decided before coding

**Where does "what may this agent do, at a glance" live now?** That question is what the 1.8.6 single page was for, and
four pages re-open it. Three answers:

- the rail shows a **count** beside each section (`What may be done 5`, `Paths (empty)`), so the glance happens in the
  rail rather than in the body — smallest change, and the rail already carries `(empty)`;
- the capabilities page keeps a one-line summary under its rows (*"read, write and delete here; env is off"*) — the
  verdict by another name, which 1.8.9 deleted on purpose, so this needs the owner's word;
- nothing: the tab is opened to change something, not to audit, and `proxtrace policy` prints the whole picture in one
  screen for the times it is not.

**Recommendation: the first** — the count in the rail — because it answers the question without putting back a line the
owner has already said he does not want.

### Counting

One render function (`policy_body`) and one comment in `sectioned`; `live.rs` cursor arithmetic
(`view.policy.len() + view.grants.len() + …`) becomes a per-section position; the rail gains counts; the Policy footer
splits by section. Tests that change: the three render tests that assert `PATHS`, `KEPT OUT` and `UNASKED` are all on one
page, and the `live.rs` tests that compute a cursor from three list lengths and assert `Enter` flips a row across
sections. No capability, no protocol, no policy-file change — this is the window only, which is why it is a small
release on its own.

---

## O-14. `delete_tree` and `rmdir` fold into `delete` — **built in 1.10.0**

**Asked for** by the owner, 2026-12-13: *"remove delete_tree delete itself allows to delete dir and files"*, and after the
three shapes were put to them: **option 1 — "merge delete_tree with delete. and remove delete_tree. note this"**.

**Built in 1.10.0**, from this note.

### What was true before this entry

`fs.delete` did **not** delete folders. Called on one it refused with `px1.fs.is_a_folder` (*"that is a folder: 3
entries. fs.rmdir removes an empty one, and fs.delete_tree removes one with things in it"*), because a file, an empty
folder and a tree are three different amounts of damage. The owner's wording assumed `delete` already covered folders;
the merge makes that true rather than assuming it.

### The shape after the merge

One tool, one policy row, one route, one amount of ceremony that grows with the target:

| target | what happens |
|---|---|
| a file | removed as today: one `delete.intent` line, then the act, answer is the byte count |
| a folder with `expect` | the walk counts first; a mismatch is a refusal carrying **both** numbers (*"you said 7 entries below demo, and there are 9: 6 files and 3 folders. nothing was deleted"*); a match deletes with one `delete.intent` line **per file**, and the answer is *"12 files, 3 folders, 4,096 bytes"* |
| a folder without `expect` | refused with `px1.fs.expect`, naming the count it found — so the caller learns the number and retries in one more call rather than needing a separate listing |
| the workspace root | refused with `px1.fs.root`, as today: a session does not remove the folder it was given |

**`expect` is mandatory for a folder, and `expect: 0` is how an empty folder is removed.** No special case for empty:
one rule, and a caller that believes a folder is empty says so and is told if it was wrong.

### Decisions taken with the merge (each is a promise that must survive)

1. **`rmdir` goes too.** Not named by the owner, but with `delete` handling folders an empty folder is `expect: 0`, and
   keeping `rmdir` leaves two tools for one act with different refusals. If it should stay after all, it is one line back
   — but the note assumes it is removed, because two ways to say "remove that" is what the merge exists to end.
2. **A folder target always asks, whatever the tool row says.** 1.8.9's rule for `delete_tree` — mode `ask` that cannot
   be set to `auto` — moves onto `fs.delete` for folder targets only. A file delete can still run unasked if the person
   allowed it; a tree can never be removed while nobody is watching.
3. **The `delete` row stays `deny` by default**, and it now covers more than it did: allowing `delete` allows erasing a
   folder and everything in it. That consequence is why (2) exists and should be said on the row's own clause —
   *"takes a file away, or a folder and everything in it. there is no undo"*.
4. **Per-file intent lines stay.** One `delete_tree.done`-style line summarising the act is added beside them, not
   instead of them: the record must still be able to say what was in the folder.
5. **Non-atomic stays said out loud.** A folder that changes mid-walk stops the act, the record names the entries that
   are gone, and the answer is `px1.fs.partial` (renamed from `px1.fs.tree_partial`) with the count it managed.
6. **Links and junctions are still refused** (`px1.fs.link_refused`), and every path in the walk is still admitted
   through the jail on its own and checked against path grants, so a protected path stops the whole act and names
   itself.

### What moves, file by file

| where | what |
|---|---|
| `crates/core/src/policy.rs` | `Cap::DeleteTree` goes; `ENFORCED` is 4 rows (read, write, delete, env) |
| `crates/core/src/caps.rs` | the `fs.delete_tree` catalogue entry goes, and `fs.rmdir`'s; the builtin tool list goes 12 → 10 |
| `crates/core/src/perm.rs` | both `Builtin` rows go; the "cannot be auto" rule attaches to `fs.delete` for folder targets |
| `crates/core/src/kernel.rs` | `delete()` grows the folder branch; `delete_tree()` and `remove_dir()` fold into it; `TreeGone` merges into the delete answer |
| `crates/server/src/lib.rs` | `/px1/fs/rmdir` and `/px1/fs/delete_tree` go; `/px1/fs/delete` gains an optional `expect`. **`PROTOCOL` is bumped** — a removed route is a promise withdrawn, and an agent that still calls one must be told by the version rather than by a 404 |
| `crates/app/src/handoff.rs` | the note's `delete_tree` line becomes one line about `delete` with `expect` |
| `crates/app/src/live.rs`, `crates/screen/src/render.rs` | the `delete_tree` capability row and its `fs.delete_tree` tool row go; the `Delete` clause changes |
| policy files | a file naming `delete_tree` in `allow`, or `tools: {fs.delete_tree: …}`, **loads**, the key is dropped, and one sentence says why — the `notice` channel 1.9.0 built for `lend` is reused as-is, so this costs nothing new |
| docs | spec §8.2x (the O-8 section) gets a "folded into `delete` in 1.10.0" note and keeps its reasoning; README's tool list; D-record new part |

### Tests that change

`core/tests/folders.rs` (all 8, they name both tools), `server/tests/server.rs`
(`a_folder_can_be_removed_empty_and_a_tree_only_when_the_count_matches`,
`a_tree_delete_is_refused_by_its_own_row_and_not_by_delete` — the second one's whole premise dissolves and becomes "the
count is what refuses, not the row"), the `caps.rs` catalogue test, and the window tests that count rows on the Policy
and Tools tabs.

### Counting

Roughly the size of O-11's app half: one capability, two tools, two routes, eight core tests, two server tests, one
protocol bump. **Version 1.10.0**, not 1.9.1: a route disappearing is not a patch, and the last time a feature went the
minor digit carried it.

---

## O-15. The Tools tab's cursor should look like the Session tab's — **built in 1.10.0**

**Asked for** by the owner, 2026-12-13, from a running 1.9.0: *"sorry btw i want the select back in Tools tab. it should be
the same like in sessions. the entries are white and a selected one is blue. the select is needed if the user wants to use
the controls note this."*

**Built in 1.10.0**, from this note.

### What is there now

O-10 item 3 (1.8.9) made the cursor *visible* by reversing which half was loud: the row under the cursor is drawn in
`ACCENT` and **every other name is `DIM`**. It works, and it is the wrong half of the Session feed's trick, which has
always drawn ordinary rows in the terminal's default colour and lit only the cursor. `DIM` reads as "this row is
disabled", which on the Tools tab is a lie about nine programs that are perfectly usable.

### The change

Exactly what Session does, in `render::tools`:

- an ordinary tool name: **no colour**, the terminal's default (white on the owner's theme);
- the row under the cursor: `ACCENT` (`\u{1b}[36m`, cyan — it reads as blue on that theme) plus the same `▸` marker
  Session uses;
- everything else on the row (caps, note, state) keeps the colour it has, because those columns were never the problem.

That is one `DIM` → `""` in the name cell, and the marker stays. The reason the owner gives is the reason O-10 item 5
gave: **`a` and `x` act on the row under the cursor**, so a cursor nobody can see is a control nobody can aim.

### Two things found while writing this down, both have to be decided with it

1. **The marker is suppressed on builtin rows.** `render::tools` computes
   `focused = view.selected == index && item.state.is_custom()`, so when the cursor is parked on `fs.read`, `fs.list` or
   any other builtin, **nothing at all is drawn** — no marker, no colour, and `a` (`approve`) and `x` (`take it off the
   list`) both do nothing without saying so. The list holds builtins and approved programs in one column, so a cursor
   that vanishes on half of them is the same fault one row further along.
   - **Recommended:** the cursor lands on every row, the marker is drawn on every row, and `a`/`x` on a builtin refuse
     with one line — *"that is a builtin, so there is nothing to approve or take off; the rows you can change are the ones
     in the tools folder"*. One list, one cursor, and a key that does nothing says why.
   - The alternative is a cursor that steps over builtins, which makes half the list unreachable by arrow key and
     re-creates exactly the "a key that does nothing" confusion this is trying to end.
2. **Waiting rows are also blue.** `NeedsApproval`, `Changed` and `NotATool` draw their **state word** in `ACCENT` today,
   and once the cursor is `ACCENT` too a row can carry two blues. They are different columns saying different things (the
   name says *here*, the state says *this one needs you*), so the recommendation is to **keep both** and let a screenshot
   settle it; if it reads as one thing, the fallback is a warn colour of its own (`\u{1b}[33m`) for the state word — a
   new constant, deliberately not `ACTIVE`, which is reverse video and already means "the pane that has the keyboard".

### Tests

- A render test that asserts a non-focused tool name is written with **no escape prefix** and the focused one with
  `ACCENT` — the same shape as the Session feed's.
- A test that the marker is drawn when the cursor is on a **builtin** row, and that `a`/`x` there refuse with the
  sentence above rather than silently doing nothing.
- The existing live test that `a` approves the row under the cursor must still pass unchanged: the cursor's meaning does
  not change here, only its visibility.

### Counting

One colour token in `render::tools`, one condition (`item.state.is_custom()`) revisited, one refusal sentence for the two
keys, one new colour constant at most, three tests. Window only — no capability, no protocol, no file format. **Ships
with O-13** if both are wanted: they touch the same two files and are the same complaint (a list that does not show you
where you are) from two tabs.

---

## O-16. The register key goes, because the app registers itself — **built in 1.10.0**

**Asked for** by the owner, 2026-12-13, from the Settings tab's `Trust and tools` page: *"remove the R option. the app
automatically registers in installed app. notethis (img1)"*.

**Built in 1.10.0.**

### Why the owner is right

`main.rs` calls `removal::ensure_registered` **before anything else**, on every run, for exactly this reason: a portable
zip registers nothing, so without it the answer to *"how do I uninstall this"* is *"find the folder yourself"*, and an
entry left by an older version may point at a file that is not there. So the `r` key on the Settings tab asks a person to
do by hand what the program has already done twice before they found the page.

### And there is a second fault under it

The key guide on that page says **`r open the folder this program is in`**, and `r` has not opened anything for some
time — `Key::Character('r') if self.tab == Tab::Settings` calls `removal::register`. No action anywhere in the tree
opens that folder (`grep "open the folder this program is in"` finds the guide string and nothing else). So the line is
**false today**, independently of this request: it promises an action with no code behind it and hides the action that
is there.

### What to do

1. Delete `Key::Character('r') if self.tab == Tab::Settings` and its three-line body — including the `"it is in installed
   apps now, with an uninstall button."` hint, which is the one thing on that page that says a person did something they
   did not.
2. Delete `r open the folder this program is in` from the Settings guide, leaving
   `k type a key   x export   i import   U uninstall`.
3. **Keep `proxtrace register` on the command line.** It is not the same thing: `ensure_registered` is for the person who
   double-clicked, and the subcommand is for somebody who runs Proxtrace headless or wants to re-point an entry at the
   binary they just replaced. Nothing in the window calls it any more.
4. Nothing else moves. `removal::register` and `ensure_registered` stay; the startup call in `main.rs` stays.

### Counting

One arm of the key match, one guide string, one test (the guide no longer names `r`, and `r` on Settings does nothing —
with the O-17 rule that a key which does nothing says why, if that rule lands first, `r` must not fall into it).

---

## O-17. `Enter` changes the row under the cursor — on every tab — **built in 1.10.0**

**Asked for** by the owner, 2026-12-13: *"and btw rather than clicking P or all that you do enter to change the option js
like in policy in what may be done. same goes in unasked. and everything else. note these"*.

**Built in 1.10.0.**

### The rule

**`Enter` changes the thing under the cursor. If the thing under the cursor cannot be changed, `Enter` says why.** That
is Policy's `What may be done` behaviour (there `Enter` flips `allow`/`deny`) applied as the general rule for every list in
the window, so a person never has to learn a different key per tab.

The letters stay. `P`, `M`, `S`, `A`, `R`, `W`, `A`/`S`/`D` are shortcuts that still work, because the guides name them
and O-13 item 6 says the guides do not change — `Enter` is an addition, not a replacement, and the only reason to remove a
letter would be a guide line that has to change with it.

### What `Enter` does, row by row

| tab | row | `Enter` |
|---|---|---|
| Policy | a capability (`Read`, `Write`, `Delete`, `Env`) | flips `allow` ↔ `deny` — **as today** |
| Policy | a path row (`R W`) | cycles its two flags; see the decision below |
| Policy | a kept-out pattern | nothing to change — says *"a pattern has no value to change; `x` takes it away"* |
| Policy | a tool mode (`fs.write`, `tools.call`) | cycles `auto` → `ask` → `deny` → `auto`; see the decision below |
| Policy | a section heading / an empty-section line | says why there is no row (the parked cursor is already handled by `policy_row()` returning `None`) |
| Settings | `Privacy` | cycles `full` → `redacted` → `full` |
| Settings | `Motion`, `Sound` | on ↔ off |
| Settings | `Admission` | cycles `manual` → `auto` → `manual` |
| Settings | a **fact** row (`Session`, `Address`, `Folder`, `Tunnel helper`, `Release key`, `Accepted key`, `Tools`, `Problem`) | nothing to change — and it says where the thing is acted on (*"the address is copied with `c`"*, *"`k` types another fingerprint"*) instead of doing nothing quietly |
| Tools | any row | **nothing**, deliberately: `a` approves a program by hash and that is a ceremony, not a keystroke (O-10 item 4 settled this) |
| Session | a line | opens it — **as today**, and it is the same rule: `Enter` acts on the row it is on |

The Settings rows are the interesting case, because four of the nine are switches and the rest are facts. A fact row that
swallowed `Enter` silently would be the exact fault O-10 item 6 was about (a hint for something already visible) in
reverse: no arrival, no feedback, and no idea whether the key is broken.

### Two decisions to take before coding

1. **A path row's two flags need an order.** `R W` has four states and `Enter` is one key, so it cycles:
   **`R W` → `R -` → `- W` → `- -` → `R W`**. Reading it as a sentence: *"let it read and write → make it read only →
   let it write but not read → shut it → let it back"*. `G` still adds with both flags, and `R`/`W` still set one flag on
   its own, so the cycle never *has* to be walked. The alternative — `Enter` toggles write only — is fewer presses for the
   one case people actually want (`make this read only`) but leaves `- W` unreachable by `Enter`, which is the asymmetry
   the rule exists to remove.
2. **The tool-mode cycle goes stricter first, not looser.** `auto` → `ask` → `deny` → `auto` means a single `Enter` can
   never turn a program loose without asking; it can only make it ask, then refuse. The other order (`auto` → `deny` →
   `ask` → `auto`) puts the widest state one press from the strictest, which is exactly the accident `A`/`S`/`D` being
   separate keys was protecting against. Same reasoning as O-14's "a folder target always asks".

### What this costs elsewhere

- `flip_row` in `live.rs` grows from "flip a capability" to a dispatch on what the row is (capability, path, pattern,
  mode), and each branch saves and forces the policy as it already does. Nothing about the policy file changes.
- The Settings switches get a second way in, and **must not** announce themselves in the hint when they flip (1.9.0's
  O-10 item 6): the value on the row is the message. The `Enter` on a *fact* row is the only new hint text this adds.
- Tests: one per row kind on the Policy tab, three on Settings (a switch, `Admission`, a fact row), and one asserting
  `Enter` on Tools still does nothing.

### Counting

One dispatch in `live.rs`, no rendering change at all (nothing new is drawn, so no test of the screen changes), the guides
untouched per O-13 item 6, and about eight tests. Window only.

---

## O-18. The native picker everywhere, not just where it was easy — **built in 1.10.0**

**Asked for** by the owner, 2026-12-13: *"and by the way please. use the native windows file/folder picker everywhere
rather than making the user type the path."*

`proxtrace_platform::picker` already asked Windows for a folder (grants) and for a file (kept-out patterns), so this was
an audit rather than a build: **three** places in the window could take a path, and one of them still wanted it typed.
`i` (import a settings or policy file) now opens the file dialog, and falls back to the keyboard where there is no dialog
— not Windows, or no PowerShell — because a key that opens nothing would be worse than the typing it replaced.

What is left typed, and why:

- **the word `uninstall`** — not a path. Typing it is the ceremony.
- **a release key's fingerprint** — not a path, and typing it *is* the confirmation (D-…: a key change is one deliberate act).
- **a kept-out pattern** — the dialog fills it in, and typing stays as the way to write `*.key` and `logs/2024`, which no
  file dialog can express.
- **the export path** — nothing is typed: the file is written into the app's own folder and the hint names it.

---

## O-19. The arrow keys did nothing on Session and Tools — **fixed in 1.11.0**

**Reported by** the owner, 2026-12-13, minutes after 1.10.0: *"weird why cant i use arrow keys up and down in sessions and
tools? note this"*. Not weird at all — **1.10.0 broke it**, and this entry is the record of how.

### What happened

O-13 made the Policy tab one section per page and taught the arrows to stay inside the page they are on. The handler it
replaced was the old one-list code:

```rust
Key::Up => { self.section_cursor = None; self.selected = self.selected.saturating_sub(1); }
```

The new one asks `active_page()` where the page starts and ends — and `active_page()` is built on `active_section()`,
which answers `None` for a tab with **no sections**. Session and Tools have no sections (that is deliberate: a session is
a session). So both arrows fell into `None` and did nothing on exactly the two tabs that had never asked for pages.

The worse half is Tools. `a` and `x` act on the row under the cursor, so with the cursor frozen at row 0 there was no way
to approve or remove anything but the first built-in row — the fault O-15 had just fixed the *visibility* of.

### The fix, and the shape of the mistake

The arrows now ask whether there is a page at all: inside one they clamp to its edges, and on a tab with no sections
they are the plain list they always were, with `section_cursor` cleared and the row count as the end stop.

The mistake is worth naming because it is a pattern rather than a slip: **the new rule was written as the only rule.** A
paged tab was added and the shared handler was rewritten in terms of pages, without asking what "pages" means on the
tabs that have none. The test that would have caught it is three lines long and now exists
(`the_arrows_move_on_the_two_tabs_that_have_no_sections`), moving the cursor on both tabs and checking it stops at the
end — the kind of test that only gets written when somebody notices the key does nothing, which is exactly what happened.

### Counting

One handler, two `match` arms, one test. Nothing new, nothing removed, and no file format touched: it was written as a
patch on its own (1.10.1) and then rode an hour behind the YAML migration into 1.11.0, which is why the release number is
a minor one. 1.10.1 was never published.


---

## O-20. Two key guides stacked on each other, and a window that talks — **built in 1.11.0**

**Asked for** 2026-12-13: *"remove `p privacy m motion s sound` … and keep the rest … please de ai ify the app. you can
tell that i hate this footer stuff. so figure something out. note this"*. Two things, one after the other.

### 1. The Settings body printed a second key guide

Under the last row of whatever section was open, the body drew `p privacy   m motion   s sound` (`a admission`,
`h fetch a helper   e write a report`, `k type a key   x export   i import   U uninstall`). One row above a footer that
already says `P M S A switches   K key   H helper   X export`. Two guides, one above the other, disagreeing about how
much of their own sentence they each spend on the same keys.

It existed for a real reason, once: one guide for all twelve switches named keys that did nothing on the row the person
was looking at. But the answer to that is the footer's job, and the footer does it per tab. The body line is gone
(`render.rs`, `settings_body`), and the Settings tab now draws its rows and stops — the test
`the_settings_body_draws_its_rows_and_then_stops` walks all four sections and fails if anything answers to a key guide.
**The footer is the only place keys are named.** Everything else in the list stays: the Tools `Limits:` line, the
Policy `▾ N more lines`, the Session block, the ask line, the typing prompt.

### 2. The window narrated, and that is the AI part

The other half of the same complaint, and it is not about length. The bottom line said things like:

- *the tools folder was read again.* — after `r`, on a tab whose rows had just been redrawn in front of you
- *nothing was chosen* — after cancelling a file dialog that closed visibly
- *cancelled. nothing was changed.* — after pressing Escape, having been told Escape would cancel
- *the section you are on: what may be done here* — on every `[`/`]`, under a heading that says the same words
- *`R W` is `R W` inside this folder* — under a row that now reads `R W`
- *the sound is on, and it just made one. an agent asking may make it again, if the machine has been quiet*

That voice — reassuring, explanatory, narrating its own actions, adding a sentence where a fact would do — is what makes
a program read as *generated*. Nobody asked it to be friendly; it was the default of writing sentences instead of labels.

**The rule now written at the top of `hint.rs`, because that is where the next person will be tempted:** the line may
carry two things and only two — **what to type next** (a prompt, while something is being typed) and **why the last key
did nothing** (a refusal, a name that is not the word, a value that is not a fingerprint). Everything else is silence,
including every success, because a success is already drawn somewhere on the frame.

**Eighty-one `hint.set` calls became sixty-seven; fourteen are gone outright and the rest are shorter** — average
argument 66 characters down to 42, and the sentence-shaped ones are now fragments (`not a switch`, `no rows in this
section`, `outside this workspace`, `not the word; nothing deleted`). Fragments rather than sentences on purpose: no
trailing full stop, lowercase, nothing to be polite about.

What stayed and why: **a no-op still speaks**. A key on a row with no row under it, a built-in nothing can approve, a
value that is already the accepted key — these leave the screen exactly as it was, so silence would be
indistinguishable from a dead key, which is O-19 all over again. And the ask line and the typing prompt are untouched.

### Counting

One render block deleted, one doc comment grown, sixty-eight text edits, four tests (`the_settings_body_draws_its_rows_and_then_stops`, `what_happened_in_front_of_you_is_not_announced`, `a_hint_is_a_fragment_and_not_a_paragraph`, and
the three existing tests that asserted the old wording, which now assert the silence instead). Nothing on the wire, no
file format, no key changed. 1.11.0.

---

## O-21. The note handed to an agent names a code that does not exist — **fixed in 1.11.0**

**Found** 2026-12-13, by pairing a real agent with the running app instead of by reading it. The note ended:

> A refusal comes back with a code you can act on — px1.policy.denied, **px1.jail.escape**, px1.request.bad_request.
> That code is the whole answer: asking again in a different spelling is asking again.

Asking for `../../` answered:

```json
{"error":{"code":"px1.jail.parent_escape"}}
```

`px1.jail.escape` does not exist. The jail emits twelve codes — `empty`, `control_character`, `illegal_character`,
`rooted`, `drive_letter`, `unc_path`, `parent_escape`, `reserved_name`, `alternate_stream`, `trailing_dot_or_space`,
`component_too_long`, `ignored` — and the note named a thirteenth that nothing sends.

### How it happened

`wire::codes::JAIL_REFUSED` is `"px1.jail"`, and it is **never sent by anything**: every refusal from the jail carries a
reason. The sentence was written against that constant plus `.escape`, which looks like a code and is not one. The
constant was dead, so nothing failed when it was read; a document is not compiled.

### What changed

1. The sentence names `px1.jail.parent_escape` — a code that exists and is the one a person is most likely to provoke —
   and says that a refused path names its reason.
2. `codes::JAIL_REFUSED` is **deleted**, with a comment where it stood saying that a refused path is answered with
   `px1.jail.<kind>` and pointing at `jail::RefusalKind`.
3. `RefusalKind::ALL` exists, so the list of reasons has one home rather than being copied into prose.
4. The test that should have existed: `every_code_the_note_names_is_one_the_program_sends` parses every `px1.…` token
   out of the note and asserts the program can send it — gathering the known codes from `RefusalKind::ALL` and
   `wire::codes` rather than from a list written in the test, because a list written twice drifts twice.

It also asserts the note names **at least three** codes, since a note that names none has quietly stopped promising
anything at all.

### Counting

One sentence, one deleted constant, one `ALL`, one test. No wire change: the codes were already what they were; only the
description was wrong.

---

## O-22. The end of a section said so — **fixed in 1.12.0**

**Asked for** 2026-12-13, from the Settings tab of 1.11.0: *"remove the 'theres no section that way' thing."*

`[` and `]` at the first or last section answered `no section that way` on the line above the keys. It was written as
part of O-20's rule — a no-op speaks, because silence at a keypress is indistinguishable from a dead key — but this is
the case where the rule is wrong, and the screenshot is why: the rail on the left already shows four sections with the
current one lit and a marker on it. A person pressing `]` on the fourth page is looking at the answer.

The two cases are not the same and the difference is worth keeping straight:

| the key | what the frame shows | what the line says |
|---|---|---|
| `]` on the last section | the rail: four sections, the last lit | **nothing** |
| `Enter` on a row with no row | nothing at all changes | `not a switch` |

A no-op speaks when the screen is **identical** afterwards. Here it is not identical: the eye is on a rail that says
"that is the end" in the only way a rail can. Deleted, and the test now asserts the silence.

---

## O-23. A bar for the two long waits, and a question after the update — **built in 1.12.0**

**Asked for** 2026-12-13: *"when getting the cloudflared tunnel btw use a loading bar with percentage"* and *"when
notified of an update. show progress of the app downloading. after give an option if the user wants to launch the new
one and close the old one or not."*

### The bar

`cells::bar(got, total, width)` — full blocks, a half block at the moving edge, and a percentage. **A missing total is
not a zero:** Cloudflare's release comes through a redirect chain that does not always say how heavy the file is, so
when there is no denominator the bar fills by nothing and says the bytes (`41 MB`) instead of inventing a percentage.
`sizes` are `512 B`, `1.5 KB`, `55 MB` — one decimal where it means something, never `55.0 MB`.

It is drawn in three places:

| where | what it says |
|---|---|
| launcher, `h` | `fetching Cloudflare's release for this platform  ███████░░░░░░  62%  34 MB of 55 MB` |
| window, `h` on Settings | the same, on the line above the keys |
| launcher, `u` then `y` | `downloading 1.12.0  ███████░░  62%  1.1 MB of 1.8 MB` |

The window's bar needed a home, so `View.busy` exists: one line at `rows - 2`, the same slot a held request uses, with
the ask outranking it (an agent stopped is a person who must answer; a download can wait for a frame). Not the hint
line, because a hint ages out after six seconds and a download that takes a minute is not a moment — a bar that
disappears while the download is still running is worse than no bar.

### The download no longer freezes the window

`Upkeep::install` ran on the window's own thread, so the panel stopped dead for the length of a download. It is now
`start_install`, which spawns: `release::fetch_one_reporting` → `source::read_reporting` → curl to a `.part` file, and
the window watches that file grow. A stalled download is a bar that stops, which is a different thing from a program
that has hung.

### The question afterwards

When the swap is done the panel asks **`y` closes this window and opens it; any other key keeps working and it starts
next time**. `y` starts the new program (same path — the old one was renamed to `.previous`) and ends the window, so two
windows are never open on one session. Any other key keeps the running program, says so, and the new version is what
opens next time. A launch that fails does not close the window that still works.

### Counting

`cells::bar`, `cells::humans`, `source::read_reporting`, `source::promised_length`, `release::fetch_one_reporting`,
`fetch::Progress::Got`, `View.busy`, `Upkeep::{start_install, poll_download, launch_installed, waiting,
forget_the_launch}`, three tests on the bar, two on the upkeep, one on the launcher's answer.

---

## O-24. The release key — **not built; this is what it needs**

**Asked** 2026-12-13, looking at the Settings tab: *"when will we do the release key?"* The row says *none in this
build*, and that is accurate: `trust::release_key()` answers `None` in every build that is not the development one.

What that means today, in order of how much it costs:

1. **Updates are checked by hash, not by signature.** `proxtrace update` fetches the newest release, compares the file
   against the `.sha256` published beside it, and says so plainly when there is none: *"nothing signed this. the address
   and the transfer were checked and the file was not."* That is the honest state of it.
2. **`--from` with a signed manifest is refused**, because checking a signature needs a key and this build carries
   none. The code path exists and is tested from the development key; the key a release would trust does not.
3. **The row is not a to-do the program can do alone.** A release key is a keypair whose private half lives wherever
   releases are built and whose public half is compiled in. That is a decision about custody — this project's whole
   argument is that its dependencies and its trust path have been read — and it is not a thing to generate in an
   afternoon and paste into a CI variable.

What it would take, as three pieces of work:

- **A keypair, and a sentence about where the private half lives.** If it lives on the machine that builds the release,
  then the machine that builds the release can sign anything, which is the same as no signature against somebody who
  has the machine. It wants to be offline, or on a token.
- **A signed manifest per release** (`latest.json` + `latest.json.sig`), published beside the `.exe`, with the version,
  the hash, the platform and the date — so the version an agent's machine updates to is the version the publisher
  meant, and not merely whatever answered at that address.
- **Pinned continuity** (`keys::compare`) is already written and tested: the first update a machine takes pins the key,
  and a later update signed by a different key is refused with a sentence rather than accepted. That mechanism is
  waiting for the key it protects.

Until then the Settings row should keep saying *none in this build*: it is true, and a row that said "coming soon"
would be the first lie on that screen.

### O-24 addendum — **built in 2.0.0**

All three pieces exist now, and one of them was decided differently from the sketch above.

1. **The keypair, and where the private half lives.** The release key's public half is compiled in
   (`trust::RELEASE_KEY`, fingerprint `04A9 0356`). The private half is a 32-byte seed in a file outside this
   repository, mode 600, and it is not in CI, not in a workflow secret, and not derivable from anything here. That is
   the decision: **the build machine cannot sign.** CI produces bytes; a person holding the key signs them afterwards.
   The cost is that the moment between "release is published" and "manifest is uploaded" is a window in which the
   release exists and is not installable, which is the right way round for it to be broken.
2. **A signed manifest per release.** `latest.json` names the version and the blake3 of `proxtrace.exe` and carries a
   signature over that sentence. The updater reads it first, before the program, so an unsigned or misdirected release
   costs no bandwidth.
3. **Continuity pinning.** `keys::compare` now runs on the update road as well as on `--from`, and `keys::remember`
   runs after a successful swap. A release signed by a key this machine has never seen is refused with both
   fingerprints and the command to accept the change on purpose.

What this does *not* have, and why it is its own entry rather than a footnote: **the root key.** See O-26.

---

## O-26. The root key, and what a rotation would cost — **not built**

The release key exists. The key that would sign a *successor* release key does not, and 2.0.0 says so on the Settings
tab and in `proxtrace key`: *root key: none in this build, so a key change is accepted by hand only*.

Without a root key, rotating the release key is:

1. build a new app with a new `RELEASE_KEY`;
2. publish it, signed by the **old** key, which this machine has pinned and will accept;
3. that version carries the new key, so every subsequent release is signed by the new one — and the first such update
   looks like a key change and is refused until a person types `proxtrace key trust <new> --yes`.

That works, and it is slow in exactly the way that matters: every machine has to reach step 2 before the old key is
gone, so the old key cannot be retired until it has been used to hand over. Which means a leaked release key stays
useful until every machine has taken the handover, and a machine that was offline for a year has to be talked through
the change by a person.

A root key shortens that: the new release key arrives with a signature from a key that never signs releases, so the
handover is a fact a build can check rather than a sentence a person has to believe. It is the same shape of work as
this entry — a keypair, a statement domain, a file in the release, one more check — and it is deferred because the
custody question it raises (a key used twice a decade, in a drawer, with no way to know it still exists) is a question
for a year with more than one release in it.

**When this becomes urgent:** the first time we want to retire a key that might have been exposed. Until then the
honest state is on the screen.

---

## O-27. The tool pack — six new programs in 2.1.0 (released again as 2.1.1)

**Asked for** 2026-12-13: *"do edit and run.* and powershell. make a screenshot tool. make apull and push tool."*

Six new tools beside `px-find`, so seven programs, each approved by the hash of its own bytes. The reasoning for each,
and the one row that is a reversal, is in spec §8.2zs; this entry is the list of things that are still open about them.

**What is built**

| tool | what it settled |
|---|---|
| `edit` | `expect` makes every write a compare-and-swap; ambiguity refused; one level of damage per command |
| `run` | four named acts, argv from this source, four project kinds, 240 s |
| `pwsh` | the exec reversal: arbitrary code, asks every time, whitelisted environment, question names the command |
| `shot` | the screen through PowerShell / `screencapture` / `grim`…, always written inside the folder |
| `pull` | read-only, paged, base64 for bytes that are not text |
| `push` | writes what the agent is holding, refuses to land on a file nobody read |

**The two things the app had to change to make them usable**

1. **The question names the argument.** `run pwsh run` was a question a person could not answer; it is now
   `run pwsh: Remove-Item -Recurse -Force ./src`, shortened to 72 characters with an ellipsis. The field it picks is
   `command`, then `path`, then `from`, `text`, `content` — the ones that change what the call *is*.
2. **Tool codes stopped being flattened.** Every refusal from a tool used to reach an agent as `px1.tool.refused`, which
   made "no project here" and "that file changed since you read it" the same answer. The codes this build's tools use
   are now passed through by name, and `proxtrace tool --call` prints the hint as well as the message.

**Still open**

- **`shot` captures the whole screen**, which includes every other window. A region or a single-window capture would be
  a smaller act, and neither is offered yet.
- **`run` covers four project kinds.** No `make`, no `dotnet`, no `bundle`, no `mvn`. A project of one of those kinds
  says `px1.run.no_project` and names what it looked for, which is honest and not the same as helpful.
- **`pwsh` has no allowlist or denylist.** Every call is a person's decision, which is the safe end of the design and
  also the tiring one: somebody who answers twenty `Get-ChildItem` questions will answer the twenty-first without
  reading it. A pattern-based "always allow these three" is the obvious next thing, and it is a decision about trust
  rather than a code change.
- **No tool has been through the red team.** `crates/tools` has its own tests, including the escapes, but `shot` and
  `pwsh` are the first tools whose authority is *outside* the folder and they deserve a pass in `spec/RED-TEAM.md`.

## O-31. The red-team ledger does not run, and has not for a while — **not fixed**

**Found** 2026-12-13, while writing `docs/ADVERSARIAL-TESTING.md`. The document that says what is tested is the one
nobody reads until they need it, which is why this took a documentation pass to notice.

**What is wrong.** Three things, in order of how much they matter.

1. `spec/tools/coverage_check.py` cannot run. It parses `PROXTRACE-SPEC.md` looking for markers the spec no longer has
   and stops at `section end not found: '**Universal limits'`. It has no inventory, so it checks nothing.
2. It is not in `.github/workflows/ci.yml`, which is why (1) was never noticed. It now refuses to report a pass over
   an empty inventory (`return 2`, with a line naming O-31), because a green run over nothing is the output this file
   could most easily produce and the least useful thing it could say. The ledger's promise — "adding a
   config key, tool, cap, error code, endpoint or state without adding a ledger row is a CI failure by construction" —
   is therefore not true, and has not been true for as long as the two have disagreed.
3. The addresses and names in `spec/ledger/coverage.yaml` are from the pre-1.0 protocol (`/v1/session`, `hx0`), so even
   a working checker would be checking an inventory that no longer exists.

**What is true instead.** 627 tests, named after what they refuse, and a documentation set whose `px1.` codes are
checked against the source by a test (`crates/app/tests/docs.rs`). What is not true is the mechanical claim that *every*
artifact has an adversary.

**What it needs before a line of code**

- A decision on whether the ledger is revived against today's spec or retired in favour of the test-naming convention.
  Reviving it means writing a parser that follows the spec's current shape, which is a maintained thing rather than a
  one-off.
- If it is revived, it goes in CI in the same commit, or it will drift again in exactly the same way.
- Either way, `spec/RED-TEAM.md` needs the ids that were written against `/v1` corrected or marked `⊘`, because a
  document full of test ids that no longer correspond to anything teaches the next reader that the ids are decorative.

## O-33. The community files, and what they do not fix — **written in 2.2.1**

**Asked** 2026-12-13: *"also add a code of conduct. issues. contributing"*

**Written.** `CODE_OF_CONDUCT.md` (modelled on Contributor Covenant 2.1, with three additions that are specific to this
project: criticism of the security posture is a contribution and not a violation; overstating what the program defends
is the most damaging thing a contributor can do; and sending somebody an unread program to run is not acceptable here).
`CONTRIBUTING.md` (the four non-negotiable rules, what CI actually runs, where a test lives, the two traps that have cost
time, how to change behaviour the spec decided, how to get a tool accepted, and what will be rejected and why). Four
issue forms under `.github/ISSUE_TEMPLATE/` — something is wrong, a change to behaviour, a tool or a client — plus a
chooser that puts the private advisory and the documents above the forms.

**What it does not fix**

- **One maintainer is one maintainer.** The conduct document says so, in its own section, including the part that
  matters: a conflict involving the maintainer has no internal remedy, and the honest options are to say so in public or
  to fork. A code of conduct that implied a committee would be worse than none.
- **The forms are unvalidated by GitHub until somebody opens one.** They parse as YAML and the fields are what the
  schema expects (checked locally), but an issue-form schema change is only visible when a form is rendered.
- **There is no `GOVERNANCE.md`, no `CONTRIBUTORS` file and no triage process**, because inventing them for a project
  with one maintainer would be paperwork. If a second maintainer appears, the conduct document's limitation section and
  this entry are the two places to start.
- **The issue forms are not in the release archive.** They are repository furniture, not something a person running the
  program needs, unlike `docs/` and `SECURITY.md`.

## O-32. The documentation, and what it cannot promise — **written in 2.2.1**

**Asked** 2026-12-13: *"now document the whole app and repo. tools etc. trademark it. document the security and jail and
red teaming and privacy. and how the app isnt malware and is safe to use. (we need to build trust)"*

**What was written.** Eight documents in `docs/` (index, architecture, protocol, tools, security, jail, privacy,
adversarial testing, trust), a root `SECURITY.md` for reporting, and `TRADEMARK.md` for the name. `README.md` points at
all of them. Five of the checks a person would otherwise make by hand are made by a test: every link resolves, every
path a document names exists, every tool that is built is described, every `px1.` code a document names is one the
source contains, and the release-key fingerprint the documents quote is the one the binary prints.

**What it cannot promise**

- **Documentation is not verification.** `docs/TRUST.md` is written as claims a person can falsify rather than as
  assurances, because a page that says "this is safe" is a page nobody should believe. The claims in it are the ones
  that can be checked with Process Monitor, `Get-NetTCPConnection`, the record, and `cargo test`.
- **No screenshots and no video.** The documents describe the window in words; the terminal UI is the one part of the
  program that a reader cannot verify from the page. The design page the window was drawn on (`ui/tui-mockup.html`) was deleted in 2.2.7 along with the rest of `ui/`, so
the terminal UI is now described in this folder and nowhere else — which makes this gap slightly worse than it was.
- **`spec/RED-TEAM.md` is not the red-team document** a reader might expect it to be: it is a program, largely
  unimplemented, and O-31 above says so.
- **The trademark is asserted, not registered.** `TRADEMARK.md` says that in its first sentence. Registration is a
  legal step with a fee for the project owner, and no repository can take it.

## O-29. A workspace stayed open between runs — **fixed in 2.2.0**

**Asked** 2026-12-13: *"when reopening a workspace in a new session always start unpaired. people wouldnt catch the f
to unpair"*

**What was wrong.** The pairing file was read at startup, so a folder that had admitted an agent kept admitting it
across restarts. The only way to take it back was `F` on the session tab — a key that has to be known about before it
can be looked for, and one that nothing on screen advertises. So a person who reopened yesterday's workspace was
running a session they had not agreed to, and had no way to notice.

**What was done.** Every run builds an empty room. The old file is no longer consulted for admission at all; what it
held is reduced to a name in `workspaces/<hash16>/last-agent.yaml`, used only to word the note handed to the next agent
("you were here before; the session id is new"), and the admission-shaped `paired.yaml` is deleted the first time this
build writes the name down. The startup line reads `pairing: unpaired, as every run starts; NAME was here last time and
has to ask again`.

**The cost, which is real.** One paste per run. Somebody who restarts the app ten times a day pairs ten times.

**Still open**

- **Nothing distinguishes a restart from a crash.** Both start unpaired, which is right, but a session that died
  halfway through a long job comes back with the agent locked out and no note about what it was doing.
- **The name is not verified.** `last-agent.yaml` records whatever name the agent asked for last time, so a note that
  says "you were here before" is repeating a claim rather than making one. It is not a permission, so this is cosmetic
  — but the sentence reads more confidently than the file deserves.
- **`F` still exists and is still unfindable.** Unpairing mid-session is a real need (a person wants the agent out
  now), and the key for it is unchanged because the guides were not to be touched. A visible "unpair" row on the
  session tab would be the honest fix.

## O-30. The agent was told to sign and not what over — **fixed in 2.2.0**

**Asked** 2026-12-13: *"make the documentation or a client for the agents to use to connect. or explain in the prompt
etc. whatever it is do it."*

**What was wrong.** The handoff note said every request is signed and never said what over. The canonical string, the
blake3 body hash, the header names, the base64, the thirty-second clock and the two-minute nonce window lived in
`crates/core/src/auth.rs` and nowhere else. An agent with the note and no repository had two moves: guess, or ask the
person — and the person cannot answer, which turned the first ten minutes of every session into a conversation about
a protocol neither party could recite.

**What was done.** Both halves, because either alone is a half.

- `clients/proxtrace_agent.py` — keygen, pair, hello, read, list, call, tool. One file, Python 3.8, `blake3` only;
  Ed25519 is the RFC 8032 reference included inline. It keeps the session id beside the key so it is typed once per
  session, and it asks the person for the code on stdin rather than taking it as an argument by default.
- `proxtrace guide [--address URL] [--write] [--into DIR]` — the same thing in prose, with every endpoint and every
  refusal code, and `--write` leaves it in the folder as `AGENTS.md`.
- The handoff note now points at both instead of half-describing signing.
- `clients/` travels in the release archive.
- `crates/app/tests/agent_client.rs` pairs the shipped client against the real program through the real signing code.

**Still open**

- **One dependency is still one dependency.** `pip install blake3` is a wheel on most platforms and a compile on a
  few. A pure-Python blake3 is the obvious next step and is a hundred and fifty lines of someone else's reference code;
  it was not worth putting in the same file as the protocol before anybody has asked for it.
- **No client in any other language.** Everything here is Python, which is the lowest common denominator of "an agent
  can run this", and it is not the lowest common denominator of "an agent is written in this".
- **The guide is not a conformance suite.** It says what to do; nothing checks that a third-party client did it except
  the server, which answers 401 without saying which line was wrong (deliberately — the alternative is a probe oracle).
- **`AGENTS.md` is written only when asked.** A person has to think of `--write`. Writing it into every folder at
  pairing time would be friendlier and would also put a file in somebody's repository that they did not ask for.

## O-28. The seven tools had no rows on the Policy tab — **fixed in 2.1.2**

**Asked** 2026-12-13, after 2.1.1 shipped: *"why do i not see them in policy?"*

**What was wrong.** Two things, and the second is why the first mattered.

- `ToolPerms::rows()` returned the fixed built-ins plus the rows somebody had changed. Nothing else had a row, so
  `px-find`, `px-edit`, `px-run`, `px-pwsh`, `px-shot`, `px-pull` and `px-push` appeared nowhere on the Policy tab —
  and since a mode can only be changed on a row that is shown, there was no way to give one a row. The list was
  showing configuration while calling itself policy.
- Even with rows, the gate judged every program by the route it arrived on. `POST /px1/tools/call` has one name, so
  one row governed all seven tools, and `pwsh: deny` beside `find: auto` would have been two entries with one answer.

**What was done.** `register(name, what, default)` is called from `crates/app/src/main.rs` with the manifests the tool
host actually started; `rows()` lists registered tools with their manifests' summaries, seeding `read` tools at
`auto` and `write` tools at `ask`. The server reads the `tool` field out of the call body and asks about that name,
falling back to `tools.call` when the body has none. `tools.call` stays as the catch-all so a folder that once said
"no tool runs unasked" keeps saying it. A refusal now names the tool (`pwsh is set to deny`) rather than the route.
`set()` compares against what the tool would do with no row, not against its bare default, so `find: auto` under a
`deny` catch-all is a stored decision rather than a no-op.

Tested in `crates/core/src/perm.rs` (four cases: registered rows and their defaults, two tools with two answers, a
catch-all still governing, a row set back being forgotten), in `crates/server/tests/server.rs`
(`two_tools_can_have_two_answers_...`), and in `crates/app/src/live.rs`
(`a_tool_that_is_running_is_a_row_on_the_policy_tab_without_being_touched_first`).

**Still open**

- **No bulk answer.** With seven rows, the first run of a folder asks seven times before it knows what this person
  wants. "Would you like to run every read tool without asking?" is one question and would be a kindness; it is also
  one press that grants six things, which is the shape of every mistake this layer exists to prevent. Not built.
- **A tool that fails to start leaves no row.** Its problem is printed and the row is absent. That is consistent —
  there is nothing to permit — but a person looking for `pwsh` after a failed approval will not find it, and the line
  explaining why scrolled past in the console.
- **Row order is manifest order.** The seven tools appear after the built-ins in the order the host listed them, which
  is alphabetical today and is not a promise. Grouping by what a tool touches (reads first, then writes) would read
  better and is a presentation change nobody has asked for.

**2.1.1 exists for one line.** The `process` and `shell` modules' test imports were `use super::*` above tests that are
all `#[cfg(unix)]`, so on Windows the import was unused and `-D warnings` made it an error: the Linux job was green and
the Windows job failed. The shipped binaries were unaffected — a test-only import cannot change a build — so 2.1.0's
artifacts were correct and 2.1.1 is that fix with nothing else in it. It is recorded here because "the release is green"
is one of the promises, and a tag whose check is red is a tag that gets explained once rather than noticed later.

## O-34. The archive was a set of documents with links that went nowhere — **fixed in 2.2.3**

**Found** 2026-12-13, by extracting the 2.2.2 archive and running the same link rule the broken-link test runs on the
repository. Fifteen relative links in the archive pointed at files that are not shipped: `spec/PROXTRACE-SPEC.md`,
`notes/DECISION-RECORD.md`, the schemas, the ledger. The README had been doing that since the first release, and nobody
noticed because the repository is where links are checked and the repository has everything.

**Fixed** by shipping `spec/` and `notes/` in the archive — about 150 KB zipped, and the reasoning behind every decision
is now readable in the download by somebody who will not clone anything. `CONTRIBUTING.md` points at the release
workflow as a code span rather than a link, because that file is machinery for the repository and not something a person
running the program needs.

**Guarded** in the release job itself: after staging `dist`, every markdown link in every markdown file is resolved
against the file's own folder, and the job fails if one goes nowhere. The archive is a document, so it now has to stand
alone. Code spans and fenced blocks are stripped first, because a document describing a link contains something that
looks like one — a false positive this guard produced on its first run, against this very paragraph (O-35).

**What it still does not cover.** The check runs on Windows in the release job, so a broken link is found at release time
rather than at pull-request time. Moving it into `ci.yml` would cost one more job on every push, and the honest reason it
is not there yet is that a release-time failure is loud enough for a project that releases rarely.

## O-35. The link guard failed on its own documentation — **fixed in 2.2.4**

**What happened.** The 2.2.3 release job failed in `package`, on `notes/OPEN-ISSUES.md`, at O-34's own paragraph: the
guard read the sentence `` `](…)` `` — where that file was describing what the guard does — as a link whose target is the
character `…`.

**Why it is worth writing down.** The guard was right and the document was wrong in the way that matters: a naive
scanner cannot tell prose about markdown from markdown, and the first thing it caught was a claim about itself. That is
the shape of every false positive this project will produce if it keeps adding checks — the answer is not to weaken the
check but to teach it the one thing it must know.

**Fixed** in three places, so the rule lives once and is understood everywhere:

- the release guard strips fenced blocks and inline code before it looks for links;
- `crates/app/tests/docs.rs` does the same, and now checks **every** markdown file in the repository rather than the
  handful it owned, because `spec/` and `notes/` travel in the archive and a broken link in them is one a downloader
  clicks;
- O-34's paragraph was reworded, because a document that has to be read by a naive scanner should not contain the one
  construction that defeats it.

**2.2.3 was never released** — the tag exists and points at a commit whose archive could not pass its own check. It was
deleted rather than re-pointed: a tag that identifies a build nobody could download is worse than no tag, and re-pointing
a pushed tag is the one thing this project does not do.

## O-36. Two releases were lost to a packaging step that only ran on a tag — **fixed in 2.2.5**

**What happened.** v2.2.3 failed in `package` because the new link guard read its own documentation (O-35). v2.2.4 fixed
that and failed in the same step for a different reason: `Compress-Archive -Path dist/*` resolved the staged `spec/`
directory to `D:\spec`, which exists nowhere, and threw. Neither tag produced a release; both were deleted rather than
re-pointed.

**The common cause, which is the entry worth keeping.** Neither failure was a bug in the program. Both were bugs in a
step that had never been executed anywhere except on a tag — the one place where the cost of finding out is a deleted
tag and a version number burned. The guard I wrote to prevent shipped mistakes was itself unshipped and unrun, twice.

**Fixed** by moving the whole package step into `spec/tools/stage-archive.ps1` — staging, the link check, the zip and its
hash — and calling it from two places:

- `release.yml` runs it once, on Windows, against `target/release`;
- `ci.yml` runs it on **every push** with `-FakeExes`, which puts empty files where the Windows programs would be, so the
  staging and the link check and the zip are all exercised on Linux in seconds. The job then opens the zip and asserts
  that it carries the program, a tool, the client, the documents, the spec and the record.

Also fixed in the same place: the zip is written with .NET's `ZipFile::CreateFromDirectory` instead of `Compress-Archive`,
because `Compress-Archive -Path dist/*` is provably not able to handle this tree.

**The rule this leaves behind**, in the same spirit as the rest of the file: *a step that only runs at release time is a
step that does not work.* If something can only be tested on a tag, it will be tested on a tag, which is the worst time
to find out.

**What it still does not cover.** The Windows-only part is the copy of the seven `px-*.exe` files and the real exe hash;
the archive's *contents* are checked on Linux with placeholders, so a Windows path-handling bug in the staging script
would still reach a release. It is a much smaller surface than before, and the release job is the only place that can
test it.

## O-37. There is no lint gate, and the vet could not add one honestly — **not fixed**

**Found** 2026-12-13, in the vet recorded in [`AUDIT.md`](AUDIT.md). This is the largest gap that pass found.

CI runs `cargo build --workspace --all-targets` under `RUSTFLAGS=-D warnings` and `cargo test --workspace`, on Linux and
Windows. It does not run `cargo clippy` and it does not run `cargo fmt --check`, and the toolchain in the environment the
work was done in has neither component installed, so a gate cannot be added and shown to pass in the same pass. Adding a
gate that fails on its first run, or adding one that is commented out, are both worse than saying so here.

**What it costs.** `rustc`'s warnings catch unused code and imports — that is how the dead wrapper removed in 2.2.6 was
found — but they do not catch the class of thing clippy catches: a `&PathBuf` parameter that should be `&Path`, a
`clone()` on a `Copy` type, an `if` chain that reads better as a `match`, an `unwrap` after a check that already exists.
None of those are security bugs; together they are what makes a 33 000-line codebase tiring to read, and readability is
a security property in a program whose argument is that it can be read.

**What the next person needs, in order**

1. Pin clippy and rustfmt in the same way the toolchain is pinned, so the gate cannot drift under the code.
2. Turn them on at `-D warnings` and fix what they say — a patch per crate, in the order `core`, `platform`, `server`,
   `tunnel`, `screen`, `tools`, `app`, with the tests run after each.
3. Add both to `ci.yml`'s Linux job, in a step of their own so a lint failure is named rather than buried in a build log.
4. Record the first-run count in this entry, because "clippy is clean" with no number behind it is the kind of claim this
   project exists to avoid.

**Two `#[allow]`s exist today** and both should survive the pass: `#[allow(clippy::too_many_arguments)]` on `Live::new`
(nine arguments, and the shape is deliberate), and `#[allow(dead_code)]` on `_platform_is_named` in the server tests,
which exists so that an unused import in that file is a compile error rather than a warning somebody silences.

## O-38. The program had no icon — **fixed in 2.2.7**

**Found** 2026-12-13, when the mark was finally drawn: `proxtrace.exe` had **no resource section at all**. Every release
from 1.0.0 onwards shipped the default Windows program icon in Explorer, in the taskbar, in shortcuts and on the Start
menu — which is exactly what a program that was dropped on a machine looks like, from a program whose whole argument is
that it is not that.

**Fixed** in three parts, because the icon is three problems:

1. **The mark** — `assets/build_icon.py` sets "PT" in Liberation Sans Bold (outlines extracted with fontTools and baked
   into the path, so no font is needed at render time), squeezes it 12% horizontally, and stands an isometric cube on the
   bottom right of the T. It writes `logo.svg`, `logo-small.svg`, `logo-256.png` and a `proxtrace.ico` with eight frames:
   16, 20, 24, 32, 48, 64, 128, 256. The three smallest use a frame with no cube and a slightly larger cap height,
   because at 16 px the cube is a smudge in the corner that also eats the T's foot.
2. **The resource** — `crates/app/build.rs`, Windows only, asks the resource compiler for the icon and four strings, so
   Explorer's properties dialog says what the file is instead of showing an empty description.
3. **The check** — `spec/tools/check_icon.py` parses the PE, walks the resource directory and prints the icon group's
   frames. A build script that "worked" is not a binary with an icon in it: the resource compiler can be missing, the
   `.ico` unreadable, and the build still succeeds. Run on the release job, because that is the only place a Windows
   binary exists — and it is also how this entry was proved: run against the 2.2.6 executable it reports *"no resource
   directory at all"*, which is what made the bug worth writing down.

**The release that did not happen.** The tag `v2.2.7` was pushed with all of the above and the release job failed on
part 3, its own check, reporting *"RT_ICON entries 1, RT_GROUP_ICON groups 0"* — which was the checker's fault and not
the binary's. Two bugs, both in the traversal: a language-level entry points at an image resource data entry, so the
group header was read out of the wrong bytes; and the verdict was a single sentence, so a run could say no without
saying what it saw. The checker now prints every resource type in the file with its entry count and byte size, then
each group's frames and the icon ids they name. Built again from the same source it prints eight frames, 16 through 256,
and exits zero, so the mark was in the executable the first time. `v2.2.7` stays where it is — it has no release and no
assets, and re-pointing a pushed tag is the one thing that makes a tag worthless. The work went out as **2.2.8**, or it did not: see O-39.

**Why the cube is geometry and not type.** It is not a character in any font, it has to sit on the T's foot with its own
right vertex past the letters, and it is the only part of the mark that has to be dropped at small sizes. Everything
about it is a decision about the icon rather than about a letterform, so it lives in the same vector pass and nowhere
else.

## O-39. A version bump without the lock file passed every check and failed the release — **fixed in 2.2.9**

**Found** 2026-12-13, one tag after O-38. Bumping `Cargo.toml` to 2.2.8 left `Cargo.lock` modified, and the commit was
made by path — `git add Cargo.toml notes/OPEN-ISSUES.md` — so the lock change stayed behind in the working tree. Every
job on `main` was green, because `ci.yml` built and tested without `--locked`, and the release was red within a minute
of its first step:

```
error: the lock file Cargo.lock needs to be updated but --locked was passed to prevent this
```

**Fixed** in two places, because there are two mistakes. `ci.yml` now builds and tests with `--locked`, in both jobs, so
a version bump that forgets the lock fails on the branch instead of on a tag. And this is the reason *why* it now
passes `--locked`, written where the next person editing the workflow will read it. The commit discipline did not
change: stage by path, and a version bump stages two paths.

**Cost** two tags. `v2.2.7` failed on a checker that was wrong about a binary that was right, `v2.2.8` failed on a lock
file, and neither published anything. Both tags remain where they were pushed. **2.2.9** is the first release with the
ouroboros closed: the check that a build is checkable, and the lock that a build is buildable.

## O-40. Four majors are waiting, and the one that matters verifies releases — **open, deliberately**

**Found** 2026-12-13, as dependabot PR #4 (previously three, #1 to #3, before the bot grouped them). It asks for four
major bumps in one diff:

| crate | from | to | what it is here |
|---|---|---|---|
| `ed25519-dalek` | 2 | 3 | the check that a downloaded binary is ours |
| `sha2` | 0.10 | 0.11 | hashing in the signing path |
| `getrandom` | 0.2 | 0.4 | the bytes a token is made of |
| `windows-sys` | 0.59 | 0.101 | the Windows API the jail and the job object use |

CI fails on it in two of three jobs, which is the correct response to a compile that no longer compiles. **Closed**, and
recorded here instead of merged, because a bot pull request is the worst possible way to find out that the code which
decides whether an update is signed by us has changed shape underneath it.

**What a bump actually has to survive.** Not "it compiles" — that it still answers *yes* to the manifests already
published. `ed25519-dalek` 3 moves to `digest` 0.9 and `block-buffer` 0.12, and `sha2` 0.11 moves with it; the statement
that is signed is assembled in `proxtrace_tunnel::verify`, so the acceptance test for any upgrade is a real one:

1. Take the published **2.2.9** `latest.json` and its `proxtrace.exe`.
2. Build the new tree and check that `verify_update_claim` still accepts that manifest against key `04A9 0356`.
3. Check that it still *rejects* a manifest whose `version` or `blake3` was edited, and one signed by another key.
4. Only then re-run the 616 tests, and bump `windows-sys` separately, because the Windows-only failures are a
   different afternoon from the crypto ones.

**Why the bot keeps asking.** `.github/dependabot.yml` groups majors into one pull request on purpose, as information.
That is still the right setting: a major bump held back is a decision with a date on it, and an `ignore` rule would turn
"we chose not to" into "we never saw it". Closing the pull request is the reminder; this entry is the plan.

