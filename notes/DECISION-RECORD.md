# Decision record

Everything decided, everything discussed, everything rejected, and why. This file is the canonical record of
the design conversation. The spec holds the engineering detail; this holds the reasoning and the history, so
nothing depends on anyone remembering a chat.

**Rule for updating:** append, never rewrite. If a decision changes, add a reversal under Part 4 and mark the
original `superseded by R-nn`. A record that gets quietly edited is not a record.

**Status values:** `settled` means decided by the owner. `provisional` means agreed in direction, detail open.
`open` means undecided.

---

## Part 1. What this is

A Windows app that gives an Arena agent hands on your machine. It publishes a small control endpoint through a
temporary tunnel, and the agent, which normally lives in a cloud sandbox with a workspace and no device, can
read and write files, run commands, and use tools inside one folder you hand it.

Mainly for coding. Anything else the permissions allow.

The app is deliberately boring in shape: one process, one folder, one agent, one session. The only interesting
engineering is the boundary, meaning what the agent cannot touch and what it cannot do without you.

---

## Part 2. Decisions

### D-01 Purpose is narrow
For Arena agents only. Not a general bridge, not a protocol for every client, no plugin ecosystem on day one.
**Why:** every generic decision becomes a compatibility obligation forever. One known client lets the whole
flow be shaped around a person pasting one string into a chat box.
**Status:** settled.

### D-02 Windows only
Windows 10 22H2 and 11, x86_64 and arm64. The interesting safety problems are Windows problems: junctions,
alternate data streams, reserved names, case folding, handles.
**Status:** settled.

### D-03 Console app, one window
`harness.exe` runs in the terminal the user launches it from. No GUI window, no embedded terminal, no console
allocation tricks. Every child process starts with no window at all.
**Why:** kills a whole subsystem, matches how the intended user already works, and makes "the app owns exactly
one window" a testable invariant.
**Status:** settled. Reversal history: none, this survived the whole conversation.

### D-04 The exe is the kernel
The app owns the folder jail, path resolution, file operations, process creation, permissions, and the audit
trail. Tools ask it for these things.
**Why:** a permission check implemented in a separate program that the program does not obey is decoration. The
boundary has to live in the process that enforces it.
**Status:** settled.

### D-05 Tools are separate programs, not compiled in
Standard tools ship as their own binaries next to the app. Updating one tool does not mean shipping a new app.
**Why:** the owner wanted tools detachable and replaceable without a rebuild.
**Status:** settled.

### D-06 Custom tools are written in Rust only
No scripts, no other languages, no plugin ABI, no WASM on day one.
**Why:** one toolchain, one build story, and it keeps the project a developer tool with a coherent codebase.
**Cost accepted:** extending the app requires Rust knowledge. A thirty line tool is the intended floor.
**Status:** settled.

### D-07 Tools describe themselves
A tool binary reports its own name, description, and arguments. A separate install manifest carries identity,
version, hash, and the permissions the human is being asked to approve. The manifest's permission list must
match what the binary declares, or it refuses to load.
**Why:** a hand written schema drifts from the code. Removing that failure mode was worth more than the
convenience of editing YAML.
**Status:** settled.

### D-08 Tools run out of process
One persistent tool process per tool, JSON over standard input and output, not one process per call.
**Why:** process start on Windows costs tens of milliseconds, which is unbearable per call. Persistence also
means a crashing tool kills a tool, not the app.
**Status:** settled.

### D-09 The agent cannot install tools
The tools folder is outside the workspace and outside every lent folder. Installing is a human action. A binary
that is not on the installed list is refused.
**Why:** loadable binaries plus an agent that can write files equals the agent installing its own tool and
calling it. That bypasses every permission the app has.
**Status:** settled. This is the single most load bearing rule in the tool system.

### D-10 Custom tools get full user rights, no sandbox
A custom tool is a program. It runs as the user. The app does not containerize it.
**Why:** the owner's call, made deliberately after reviewing the options.
**Consequence, stated plainly and repeatedly:** a custom tool can read anything the user can read and write
anything the user can write. The app cannot prevent that. What it does is limits, visibility, and re-approval.
**Status:** settled. See R-05 for what was dropped.

### D-11 Resource limits only
Memory cap, CPU share, process count, wall clock, output size. Enforced by the operating system per tool.
**Rejected:** GPU limits, because Windows offers no per process VRAM quota for ordinary processes.
**Honest framing:** limits stop a tool from freezing the machine. They do not make a malicious tool safe.
**Status:** settled.

### D-12 Tools look like Linux commands
`ls`, `cat`, `grep`, `find`, `sed`, `edit`, `patch`, `cp`, `mv`, `rm`, `mkdir`, `touch`, `stat`, `head`, `tail`,
`wc`, `diff`, `sha256sum`, `base64`, `file`, `tree`, `du`, `ps`, `kill`, `run`. Same flags where it is
reasonable, same exit codes, same output shapes.
**Why:** agents have enormous prior experience with these commands. Handing them the vocabulary they already
know is free competence.
**The safety trick:** the app parses the arguments itself. No shell is ever involved, so familiarity costs
nothing in injection surface.
**Rule that follows:** either match the real command or fail loudly with the supported subset. Half fidelity is
worse than a new interface, because the agent will trust its prior.
**Status:** settled.

### D-13 Every error corrects the agent
Errors carry a code, a plain message, a hint, the usage line, examples, and a ready to execute corrected call.
Unknown tool names get fuzzy matched. Unknown paths get repaired with the nearest existing match. A `help` tool
exists because confused agents look for somewhere to call.
**Why:** the assumption is that the agent will hallucinate. A failure should cost one turn, not a spiral.
**Budget:** errors stay under about five lines. A wall of usage text is its own problem.
**Status:** settled.

### D-14 No working directory
Every call is stateless. Paths are relative to the workspace root or to a lent folder's alias. There is no
`cd`, and no shell state to get out of sync.
**Status:** settled.

### D-15 Workspace is the only writable place
One folder, chosen by the human, is the entire writable world.
**Why:** simpler to explain than a path allowlist, and it removes whole classes of Windows path escape, because
there is nothing outside to name.
**Status:** settled. Reverses part of the original allowlist design, see R-07.

### D-16 Nothing runs until a workspace is open
Launching the app shows two choices: create a workspace, which opens a folder picker, or open one you made
before. Only then does the tunnel start.
**Refused as workspaces:** drive roots, the user profile folder itself, Downloads, Desktop, AppData, Windows,
Program Files, and other system locations. Subfolders of those are allowed where they make sense.
**Why:** a workspace is a place the agent can write. It must never be somewhere a person stores their life by
default.
**Status:** settled.

### D-17 One workspace, one agent, one session, one tunnel
Enforced, not merely documented.
**Why:** unambiguous attribution in the log, no confusion about who did what, and one visible agent card, which
is what makes "nothing happens invisibly" achievable.
**Status:** settled.

### D-18 Lent folders are read-only by default
Extra folders can be lent for reading. When the agent needs to change one, it works in the workspace and hands
back a patch.
**Why:** the agent proposes, you merge. It makes review the default instead of an afterthought.
**Writable lending exists but is opt in, per folder, and visibly marked.**
**Status:** settled.

### D-19 Journal: copy old contents before changing
Before a file is touched, its previous contents are stored, compressed, addressed by content, so an edit to one
file does not store the whole project twice.
**Bounds:** files that are already ignored are skipped, because nobody needs to undo a build folder. Total
journal size is capped, oldest points drop off first.
**Why the owner's storage worry is smaller than it looks:** a one gigabyte project where forty files are edited
costs a few megabytes.
**Status:** settled in direction, numbers provisional.

### D-20 Undo, not version control
Undo one action, or roll back the session. No branches, no history graph, no merging.
**Rejected:** git style history, because it is heavier than the problem and nobody asked for branches.
**Status:** settled.

### D-21 Crashes do not preserve jobs, but they explain themselves
A running job does not survive a crash or a restart, and the app does not pretend otherwise. What survives is
the workspace, the undo points, and the log. On the next launch the agent gets one short note: last session
ended at a time, while running this, these files changed, this undo point is available.
**Why:** resuming arbitrary processes is a queue and a scheduler. A few lines of summary answers the only
question that matters.
**Status:** settled, details to write.

### D-22 Pairing: a short code, and a human
A twelve character code, displayed in the app, single use, valid for a few minutes, one pending request at a
time. The agent presents it, the human allows or denies the name, address, and key fingerprint.
**Why twelve characters:** the tunnel address is public, so the code is guessable in principle. Six characters
more than the original sketch buys enough margin that brute force stops being interesting.
**Anti fatigue:** one pending request at a time, a cooldown after a denial, no stacked dialogs.
**Status:** settled.

### D-23 Signed requests, key held by the agent
The agent generates a key pair locally and never sends the private half. Each request is signed over method,
path, body, timestamp, a nonce, and the session identifier.
**Why not a bearer token:** anyone who sees it owns it. With signatures, a leaked copy is not reusable.
**Why not a shared secret:** the app would have to store it, so compromising the app yields a reusable
credential.
**Replay:** a timestamp window plus a nonce cache. One identical error for every failure, so the app never
reveals which part was wrong.
**Status:** settled.

### D-24 Session is tied to the tunnel address
The session identifier changes when the tunnel address changes, which invalidates every earlier signature.
**Honest correction of the original idea:** tying the token to the address is a rotation control, not a secrecy
control, because the address is public. The address must never be treated as authorization.
**Status:** settled.

### D-25 Nothing secret is stored on disk
No keychain, no credential file, no encryption subsystem. Agent keys live in the agent's memory, pairing codes
expire in minutes.
**Status:** settled.

### D-26 Reconnect window
For about ten minutes after a restart or an update, a known agent key can rejoin with one keypress and no new
code. The human still approves. Nothing persists past the session.
**Why:** it also solves sleep, resume, and tunnel crashes, all with one mechanism.
**Status:** settled.

### D-27 Session limits
Eight hours hard, thirty minutes idle pauses rather than ends, an action budget that pauses when exhausted.
**Status:** settled, numbers provisional.

### D-28 Privacy: stand-in names, both directions
The agent sees `<user>`, `<host-1>`, and stable pseudonyms for paths, addresses, and optionally company names.
The human always sees the real values. Names going out are replaced, and names coming back in are translated,
so the agent can still construct working paths.
**Why not simple censoring:** one way censoring means the agent cannot name a valid path. The alias has to be
reversible and stable for the session, or the feature breaks the thing it protects.
**Levels:** off, minimal, identity, strict.
**Test the feature must pass:** the agent can still build and run things. If privacy breaks a build, it is too
aggressive.
**Status:** settled in direction, levels provisional.

### D-29 Settings belong to the app, policy belongs to the workspace
Two nouns, two homes. App settings cover the machine and the installation. Workspace policy covers the project
you opened.
**Rule that makes it safe:** a workspace may tighten, never loosen. It can add restrictions, lower limits, add
approvals, raise privacy. It cannot disable an app wide block or raise a limit past the app ceiling.
**Rejected:** an "app or workspace" switch on every row, because the same setting in two places always ends up
disagreeing.
**Status:** settled.

### D-30 Files live in the app's folder, not the project
Workspace policy is stored under the app's folder keyed by workspace, never inside the project folder itself.
**Why:** if it sat inside the project, the agent could edit it and grant itself things.
**Consequence accepted:** policy does not travel with a copied folder, which is why export and import exist.
**Status:** settled.

### D-31 Updates are signed binaries, not rebuilds
Download a release, verify it, swap it in, restart. Same signing key as the installed version, or refuse.
**Why not rebuild from source:** three minutes, a toolchain most users lack, and a binary nobody else can
verify.
**Never silent:** an update shows what the new version can do before you accept it, including any new
permission, and any change to the shipped defaults.
**Rollback:** keep the previous binary until the new one has started cleanly once.
**Status:** settled.

### D-32 Tunnel helper comes from Cloudflare, not from us
Downloaded on first run from the official source, verified by signature and by a pinned hash, never upgraded
quietly, with a manual path override for blocked networks.
**Why:** avoids redistributing someone else's binary, and keeps the download to one file.
**Consequence:** first run needs internet, and the helper is part of what you are running, so it appears on the
identity line and in the audit log.
**Status:** settled.

### D-33 One file to download
The app, its standard tools, and everything else arrive as a single download. First run unpacks and verifies,
and asks for nothing but a workspace.
**Status:** settled.

### D-34 What the screen may say
Labels. Helper text only where silence would cause a mistake. No emoji, no em dashes, no parenthetical asides,
no build notes, no references to any conversation, no footer.
**Rule:** every string is read by someone who has never heard of the app.
**Status:** settled. Applied to the mockup and verified by grep.

### D-35 How the interface scales
Nothing ever wraps. Four breakpoints. Only the middle of the screen flexes. Columns drop by priority instead of
wrapping. Widths measured in screen cells, not characters. A minimum size with a real message instead of a
broken layout.
**Detail rules:** cut paths from the left, hashes in the middle, prose at the right. Cap content width on huge
screens. Scroll inside a fixed box with a thin position bar. No size changing animation.
**Marquee:** only the focused item, only after a dwell, with pauses at both ends, off when the user asks for
less motion, and one frame cost worth writing down.
**Status:** settled.

### D-36 Screens and settings layout
Twelve screens mocked: session, pair, approval, tools, policy, audit, settings, doctor, help page, update,
reconnect, shutdown. Settings uses horizontal tabs, with Advanced isolated past a divider at the end.
**Sleekness rules:** one thing asks for attention per screen. Three text sizes. Hairlines carry structure, not
fills. Tabular numbers, right aligned. Color only as state. One accent, only on selection and focus. No chrome
that repeats the key row.
**Status:** settled.

### D-37 Identity must stay recognisable
The app may change, but it may never become something you cannot recognise. An identity line at every launch,
the same signing key forever, a permission diff on update, a fingerprint of the shipped defaults, reproducible
builds.
**Status:** settled.

### D-38 First session is read only
Unless the human grants more, a new session can only read. Escalation is explicit.
**Status:** settled.

### D-39 Approvals are for the irreversible
Delete, kill, elevation, and anything that cannot be undone. Everything else is undoable, so it does not need a
dialog.
**Honest problem this solves:** a prompt per action trains people to click through. Undo plus a summary trains
them to review.
**Status:** provisional. The owner agreed undo matters but has not said plainly that approvals stop being the
primary mechanism.

### D-40 Version one tool surface
In: the twenty five command shaped tools, plus `help`.
Out: anything that talks to the network, clipboard, screen capture, registry writes, and cmd.
**Why:** each is an attack surface with no payoff yet.
**Status:** settled.

### D-41 No telemetry
Nothing phones home. Stated as a feature.
**Status:** settled.

### D-42 Custom tool honesty
Install shows name, author, hash, and what it claims to need. First run asks. A changed hash asks again. The
badge says full access. The docs say "install only tools you trust".
**Status:** settled.

### D-43 Phases
0 prove the four risky things, 1 one working loop, 2 real tools and safety, 3 undo, 4 the edges, 5 living with
it, 6 making it good.
**Rules:** no phase introduces a new shape of architecture, and each phase ends with something usable.
**Status:** settled.

### D-44 Ignore patterns and lent folders live in policy, not in the project
There is no `.agentignore` and no `.agentallowed` file inside the workspace. Both lists are entries in the
workspace policy, edited on the Policy screen, stored with the rest of the policy under the app's folder.
**Why:** anything inside the workspace is writable by the agent, so an ignore file there is a guard the agent can
switch off. Also, an app that honours configuration found in an opened folder would inherit a stranger's rules the
moment you open their project.
**Covered:** list editor for normal use, one time import from an existing ignore file, export for moving machines.
Import is always a human action in the UI.
**Consequence:** the app puts nothing of its own inside your project.
**Status:** settled. Reverses the earlier `.harnessignore` idea, see R-14.

### D-45 Both scopes are exportable and importable
App settings and workspace policy can each be exported, and both can go into one file. Import detects the scope
from the file itself.
**Rules that make import safe:**
- Always show the list of values that change, and call out separately anything that becomes less safe.
- Unknown keys reject the whole file. A dropped restriction looks identical to a kept one.
- Machine bound values are marked and default to keep mine on import: port, tunnel helper path, signing key,
  and every lent folder path. A lent folder activates only after the human confirms the folder exists.
- Export never writes inside the workspace by default, because the agent can read and edit what lives there.
- Files carry a format version and the app version. Older files migrate, newer ones refuse.
**Free property worth advertising:** the app stores no secrets, so an export contains none and is safe to share.
Sharing a working setup is how this spreads.
**Test:** export, import into a clean install, export again, compare. Identical output means nothing was lost.
**Status:** settled.

### D-46 The name is Proxtrace
Proxtrace. Prox, for the local proxy that stands in for the human on their own machine. Trace, for the record
written before every act. The second half names the one property no competing tool has, so it earns its place.

**Availability, checked 10 December 2026.** Free on crates.io, npm, PyPI and as a GitHub organisation.
`proxtrace.sh` and `proxtrace.io` are unregistered. `proxtrace.com`, `.dev` and `.org` are held by traceability
firms, none of them anywhere near developer tooling, so nobody will think this is something else. Canonical home
should be `proxtrace.sh`.

**Costs accepted.**
- The `.com` belongs to a Dutch fleet tracking company, so search results mix for a while.
- It reads as "pro trace" as well as "prox trace", and in developer tooling "trace" suggests observability. A few
  people will guess wrong until they read the subtitle.

**Copy rule.** The name never travels without its sentence: proxtrace lends your machine to an agent, and writes
down every act before it happens.

**Rejected, with the reason each one died.**

| Name | Reason |
|---|---|
| Squire | A barbershop platform, an Apple UI research tool shipped this year, and a GitHub agent tool |
| Shim | An AI trust boundary gateway on PyPI, uncomfortably close to this space |
| Grommet | A UI component library |
| Pintle | A Kubernetes desktop client called Lightship |
| Bollard | The Rust Docker crate, 76 million downloads |
| Handrail | An agent policy pack, same space as this |
| Bowline | bowline.sh, which syncs code across agent hosts |
| Proxenos | The best meaning of the lot. Crate, GitHub organisation and .com all held |
| Proxeny | A Rust privacy project on proxeny.net |
| Helve | A hobby micro-OS and a web studio. Weakly used, weakly missed |
| Handproxy, Localproxy | Free, plain, and forgettable. No clear short form |
| Proxhold, Proxrein | Free on every surface, weaker meaning than trace, offered as finalists |
| Proxenharness | Thirteen letters with two seams, and it reimports "harness", which a CI company owns |

**The historical meaning, worth keeping in the README.** A proxenos was a citizen who hosted a foreign delegation
at his own expense, acted for them inside his own city, and kept his ultimate loyalty to his own city. That is the
governance model of this app, written down 2,400 years early.

**Sweep, everything renamed in one pass.**

| Before | After |
|---|---|
| directory `harness/` | `proxtrace/` |
| `spec/HARNESS-SPEC.md` | `spec/PROXTRACE-SPEC.md` |
| crates `harness-core`, `harness-tui`, the rest | `proxtrace-core`, `proxtrace-tui`, the rest |
| binary `harness`, `harness.exe` | `proxtrace`, `proxtrace.exe` |
| agent side helper `hx` | `px` |
| protocol id `hx1`, and `hx2` for the next bump | `px1`, `px2` |
| signature scheme `hxsig-v1` | `pxsig-v1` |
| HTTP headers `X-Hx-*` | `X-Px-*` |
| environment prefix `HARNESS_` | `PROXTRACE_` |
| `%APPDATA%\harness`, `%LOCALAPPDATA%\harness` | `%APPDATA%\proxtrace`, `%LOCALAPPDATA%\proxtrace` |
| project override `./harness.yaml` | `./proxtrace.yaml` |

The ordinary English word survives in exactly two places, both meaning a test rig: "test harness" and "fault
injection harness". Every other mention was the product and was changed.

Decisions D-01 to D-45 and the raw dump keep the old name, because they record what was agreed at the time. Read
them with the table above beside them.

**Also fixed while sweeping.** The mockup's grep help still told the reader to use an ignore file. It now says
ignore patterns are set on the Policy screen, which is D-44.

**Status:** settled. Closes O-01.

### D-47 Abuse control runs before anything else
A per address token bucket is checked before the request is parsed, so a flood costs the app almost nothing.
Rate limit answers carry an honest retry delay. A pause keeps the tunnel up and refuses everything, which is a
different action from killing the session. The block list survives a restart, so a repeat offender does not get
a clean slate by rebooting. A canary address goes in the log, and a request arriving on it proves the address
leaked.
**Why:** the address is public and this is a remote process. Being annoying has to cost the attacker more than
it costs the user.
**Status:** settled in direction, numbers provisional.

### D-48 No windows, and no crash dialogs
Every child process starts hidden with its output piped. Do not use the flag that detaches, because it severs
the streams the app needs to read. Read both streams, because the tunnel helper's announcement moves between
them across versions. Suppress the system crash dialog in process, because a dying child can steal focus from a
person who is reading an approval.
**The test:** spawn a mixed batch of children, enumerate visible top level windows, assert that none of them
belongs to any process in this tree.
**One sanctioned exception:** a custom tool that drives a graphical application needs a window. It carries the
full access badge.
**Status:** settled.

### D-49 The dependency budget is a line in the build
A fixed ceiling, one line of justification per crate, and the rejected set named with its reasons. The router is
hand rolled on hyper rather than a framework that pulls a middleware stack for six routes.
**Why:** a budget nobody checks is an opinion.
**Status:** settled.

### D-50 Forgive the shape of a call, never the meaning
Arguments are accepted as an array or as named fields, coerced to the same internal call. Tool names are a
permanent contract, because renaming one later breaks every agent's prior. The tool list stays small, name plus
one line plus permissions, and the full schema is fetched on demand so a session start does not spend context
on it. A wrong call is never silently repaired. It is refused, with the corrected call attached. The same call
failing three times changes what the hint says, because repeating the same advice is useless.
**Status:** settled.

### D-51 Zero shell is a measured goal
Ninety percent of sessions should finish with PowerShell never used at all. If that number is missed, the tool
surface is wrong, not the agent.
**Why:** PowerShell costs about 400 ms to start, its output is hostile to parse, it is the widest injection
surface, and managed machines often block it.
**Status:** provisional. A target to measure, not a promise to keep.

### D-52 Notifications are tiered, or they recreate the fatigue we removed
A system toast only for a destructive approval. An in app banner for everything else. A taskbar flash only when
the window is not focused. A do not disturb schedule. The approval always shows the time it has left, so a
missed toast is never a silent refusal.
**Detail that costs a day:** an unpackaged Windows app needs an application id and a start menu shortcut before
toasts appear at all.
**Status:** settled in direction.

### D-53 Shutdown is a sequence, not an exit
Closing the window runs the same path as the menu item. Stop accepting work, finish writes in flight with a two
second cap, tell the agent the session is ending, flush the log, stop the tunnel helper, then check that no
child process survived. The screen shows the steps instead of vanishing.
**Panic:** the panic key is read before anything is drawn, so it works when the interface is wedged, and it
restores the terminal before it stops anything else.
**Status:** settled.

### D-54 Settings is a form over the same file
One source of truth. An edit made outside the app shows up on screen without a restart. Validation errors appear
in both places. The screen shows the exact change it just wrote. Dangerous settings sit in their own section.
**Why:** the owner's framing, settings are another way of editing the config, not a second config.
**Status:** settled.

### D-55 Hidden means invisible
An ignored path answers not found. It does not answer permission denied, because denial confirms the thing
exists, and an agent will probe it for fifty turns.
A small floor is always on and cannot be removed: private keys, certificates, environment files.
The pattern format stays compatible with gitignore including negation, so an existing file can be imported once
on first run.
**Status:** settled. Extends D-44, which decided where the list lives, not what it does.

### D-56 Two more reasons to refuse a folder
A folder holding a repository that has remote credentials configured, and a folder that is not empty unless the
human says it is a workspace.
**Why:** the first can push code somewhere, the second turns a misclick into lost files.
**Status:** provisional. Proposed in the conversation, never confirmed by the owner.

### D-57 Update mechanics
A running program cannot be deleted but it can be renamed, so the swap renames the old binary aside, moves the
new one into place, restarts, and deletes the old one after the first clean start. Two failed starts in a row
roll back on their own. Installed per user, so no elevation is ever requested. The repository location is
compiled in and never read from configuration, because a configurable update source is a way to run someone
else's code. The publisher signature is checked as well as ours, redirects to another host are refused, and an
implausible size is refused. The check runs off the critical path with a short timeout, once a day, and a failed
check is silent. A version change is a log entry.
**Status:** settled.

### D-58 Drift you can see
A policy file edited outside the app is badged until a human acknowledges it. The protocol version is pinned, so
the app cannot quietly start speaking something else. A tool binary whose hash changed asks again before it
runs.
**Status:** settled. Extends D-37, which named the principle, and D-42, which covered tools.

### D-59 The foundation is nine pieces
Nine boundaries in dependency order, and nothing else goes in. The folder line. The kernel operation set. The
permission decision. The audit record written before the act. Session states and the inputs between them. The
wire shapes. The error contract. The clock and the random source behind fakes. The interface that takes intents
and gives events.
**Not in it:** the tunnel, the screens, the tool implementations, the updater, notifications.
**Done when:** one test binary pairs, admits, signs a call, reads a file through the folder line, writes an
audit line, and refuses four attacks. Bad signature, replay, path escape, a second agent.
**Why this list:** it is the answer to the owner's own test. Everything the next thing needs, and nothing that
would have to be rebuilt to make room.
**Status:** provisional. Proposed, not yet approved.

### D-60 Open source, dual licensed
Public repository, MIT or Apache 2.0 at the user's choice.
**Status:** settled.

---

## Part 3. Everything discussed, in order

A narrative record so the shape of the conversation survives, not just the conclusions.

**The original pitch.** A Rust TUI for Windows, open source, that tunnels an agent onto your machine so it can
run PowerShell, move files, and call your own tools. Permissions. Hot reload. One session, one agent, one
tunnel. Treat the tunnel address as public. Rate limiting and a pause. A session token tied to the address.

**First correction.** The turn based protocol reflex, streaming over server sent events, is impossible here.
Cloudflare quick tunnels do not support it. Also a hard cap of two hundred in flight requests. So the protocol
became jobs plus polling with cursors, which turned out better anyway, because work now survives a dropped
tunnel.

**Second correction.** The address is public, so tying a token to it cannot be what provides security. The
security came from a long pairing code plus a human, and from signed requests. The address binding stayed as a
rotation control, which is genuinely useful, just not secrecy.

**Third correction.** Custom tools defined in YAML that name a command are arbitrary code with extra steps, and
they cannot be sandboxed. Two paths were considered, a safe declarative tier and an honest script tier. The
owner eventually chose honesty and simplicity: Rust only, full access, warn people.

**Security work that stayed.** The Windows folder jail, with handle based final paths, reserved names,
alternate streams, junctions, case folding, and a torture list of tests. The audit log as a tamper evident
chain. Rate limiting before parsing. Fail closed on bad configuration. Approvals only reachable locally, never
over the network.

**The red team expansion.** The owner objected that only security was being tested. The result was 288 named
tests across 17 domains including the interface, performance, supply chain, agent usability, and documentation
drift, plus 20 deliberate sabotage patches that the suite must catch, and a checker that fails the build when
an artifact has no test.

**The scope panic.** "Things are getting big and it's pissing me off." The answer was a fence and a parking
lot, not fewer ideas: three questions to park an idea, four buckets, one page of scope. Ideas are not lost,
they are dated.

**Positioning.** Its user is an agent that lives in a cloud sandbox and has no device. Not "give a local agent
more reach", because a local agent already has hands. That decided the flow: paste a string into a chat, work
for a while, hand back changes.

**The workspace idea.** The owner proposed the folder itself as the jail, with the app living inside it. That
replaced a glob based path allowlist with something simpler and stronger, and led to lent folders, patches, and
the folder picker.

**Tools as programs.** The owner did not want tools compiled into the exe, and wanted them in Rust only. That
produced the kernel and tools split, self describing binaries, an install manifest as a trust record, and the
rule that the agent must never be able to write to the tools folder.

**Command shaped tools.** The owner's insight: agents work best with what they were trained on. So the tools are
Linux commands, parsed as arguments, never through a shell, and every error has to correct the agent, including
a ready to run fixed call.

**No AI slop.** No emoji, no em dashes, no footers, no asides in parentheses, no implementation notes on
screens. Verified by grepping the mockup rather than by promise.

**Sleekness.** The owner asked how to make screens sleek. The answer became rules: one thing asks for attention,
three text sizes, hairlines instead of fills, tabular numbers, one accent, no repeated chrome.

**Scaling.** No wrapping ever, breakpoints, priority columns, cell based width measurement, a minimum size
message, and marquee only on the focused item with dwell, because constant motion is unreadable.

**Phases.** Finally the work was split into six phases ordered by risk, with the rule that no phase invents new
architecture.

**The trust ladder debate.** Sandbox levels for custom tools were proposed in detail, a lower integrity mode and
a real container mode. The owner decided to stay with resource limits only. Recorded as D-10 and R-05, with the
consequence written down so nobody later believes the app sandboxes tools.

---

## Part 4. Reversals

Recorded so the current state is never confused with an earlier one.

| # | Was | Became | Why |
|---|---|---|---|
| R-01 | Read only access plus patches everywhere | Workspace is writable, chosen by the human, lent folders stay read only | The agent needs somewhere to actually work |
| R-02 | Tunnel helper bundled inside the app | Downloaded from Cloudflare on first run and verified | Avoids redistribution, keeps one download |
| R-03 | An update rebuilds the app | An update downloads a signed binary | Rebuilds need a toolchain and cannot be verified by anyone else |
| R-04 | Settings with a vertical rail | Settings with horizontal tabs | Owner's preference |
| R-05 | Sandbox levels for custom tools | Limits only, full access, honest badge | Owner's call after review |
| R-06 | Tools as declarative YAML naming a command | Rust binaries plus an install manifest | YAML naming a command is arbitrary code dressed up |
| R-07 | Path allowlist with globs | One workspace root plus a list of lent folders | Simpler to explain, fewer escape routes |
| R-08 | A session token tied to the tunnel address is the security | The address binding is rotation only, signatures and human approval are the security | The address is public |
| R-09 | An 8 character pairing code | 12 characters | The code is guessable on a public address |
| R-10 | Streaming output over SSE | Jobs plus polling with cursors | The platform forbids SSE, and polling survives drops |
| R-11 | Approval prompt per action as the main safety | Undo plus a summary as the main safety | Prompt fatigue makes approvals meaningless |
| R-12 | Spec tool names `fs.read`, `fs.write` | `cat`, `grep`, `edit` and friends | Agents already know the second set |
| R-13 | A code path that lets an agent approve its own request | Approval only ever in the local interface | An approval gate the agent can operate is not a gate |
| R-14 | A `.harnessignore` file inside the workspace, and a `.harnessallow` file for lent paths | Both lists are policy entries, no files in the project | A guard the agent can edit is not a guard, and config from an opened folder cannot be trusted |

---

## Part 5. Rejected, deferred, and why

**Rejected outright.**
MCP support in version one, because the standard transport needs streaming the tunnel cannot do. Multi agent
concurrency, because attribution and attention both break. WASM tools, because it is a new security domain and
a large dependency. Plugin ABI in Rust, because it is unstable and a loaded library owns the process. Emailing a
one time code as the only gate, because non interactive clients cannot answer a browser prompt. Bundling the
tunnel helper. Silent auto updates. A version of the app that runs with no window, as a service, or at startup,
ever.

**Deferred, parked, not lost.**
Richer sandboxing for tools. Office and Excel automation. Browser automation. Writable lent folders as a normal
thing rather than an exception. Multi agent handoff. Streaming over the tunnel if a stable named tunnel is ever
supported. Presets for policy. Telemetry of any kind, permanently out.

**Named but not designed.**
A curated list of trusted tools. Sending changes to a hosted review. Running on other operating systems.

---

## Part 6. Open

| # | Question | My recommendation |
|---|---|---|
| O-01 | The name | **Resolved, D-46.** Proxtrace |
| O-02 | Phase 0 detail | Write the four test programs first: tunnel address capture, signed request round trip, folder jail, process cleanup |
| O-03 | Undo retention numbers | Cap by size, evict oldest, and never store ignored files |
| O-04 | Session and budget numbers | Start with 8 hours, 30 minute idle pause, 5000 actions |
| O-05 | The connect text the user pastes | Needs writing, short enough to paste unedited, plus a separate one line reconnect note |
| O-06 | Man pages and error strings | A real work package, twenty five pages plus every error |
| O-07 | The foundation boundary list | Nine pieces in D-59, proposed and waiting on the owner's yes |
| O-08 | Writes still open twice | **Resolved, D-62.** Writes now write into a verified new file and move it onto the name |
| O-09 | The app starts its one session admitted | **Closed, D-63.** The app starts unpaired and admits nothing until a human hands over the code |
| O-10 | The helper is not job limited yet | **Closed on Windows, D-64.** The helper starts inside a job object; a POSIX build still leaks it, and says so |

---

## Part 7. Rules of engagement

How the owner wants this discussed, recorded because it is easy to drift.

Plain language. No design vocabulary, no "load bearing", no "surface area", no "design language". If a sentence
needs a glossary, rewrite the sentence.

No em dashes, no emoji, no parenthetical asides, no footers, in anything the user reads, and especially in
anything a user of the app reads.

Nothing on a screen may explain how the app is built, or refer to this conversation. Notes about implementation
belong in the reply to the owner, or in this record.

Ideas go to a parking lot with a date on them, not back into the current plan. Being told "later" is not being
told "no".

Do not build until told. Discuss, decide, record, and then build in phases.

---

## Part 8. Where things live

| File | Holds |
|---|---|
| `spec/PROXTRACE-SPEC.md` | The engineering specification, 17 sections |
| `crates/core/src/` | The foundation in code, nine modules, one per boundary |
| `crates/core/tests/` | The done criteria as a program, plus the folder line torture cases |
| `crates/platform/src/` | The only crate allowed unsafe. Final paths, job objects, hidden children |
| `spec/RED-TEAM.md` | 288 named tests, fault injection, sabotage corpus, release gates |
| `spec/ledger/coverage.yaml` | Every artifact mapped to a test |
| `spec/tools/coverage_check.py` | Fails the build when something has no adversary |
| `spec/adr.md` | Twelve decisions with alternatives that lost |
| `spec/schemas/` | Config, policy, tool manifest, wire format |
| `ui/tui-mockup.html` | All twelve screens, interactive, palette and key behaviour |
| `notes/raw-dump.md` | The owner's words, tagged where I inferred something |
| `notes/pasted-log.md` | Pastes from the owner, verbatim, the inbox for this record |
| `notes/DECISION-RECORD.md` | This file |

---

## Part 9. Vocabulary

Used consistently in this project, so the words mean one thing.

**Workspace.** The one folder the agent can write in. Chosen by the human when a workspace is created.
**Lent folder.** An extra folder the human makes readable for a session. Read only by default.
**Kernel.** The part of the app that does the file and process work and enforces the boundary.
**Tool.** A separate program the agent calls. Standard tools are policed by the app. Custom tools are not.
**Full access.** The badge for a custom tool. It means it can do anything your account can.
**Journal.** The store of previous file contents that makes undo possible.
**Undo point.** One entry in the journal, addressed by a short id.
**Stand-in.** The replacement name the agent sees instead of your real user, host, or path.
**Ignore list.** Patterns the agent cannot see, held in policy, edited on the Policy screen.
**Connect text.** What the app copies and the human pastes into the agent chat.
**Reconnect window.** The few minutes after a restart when a known agent can rejoin without a new code.
**Handoff note.** The short summary the agent reads after a crash or restart.

---

## Part 10. External facts checked

Recorded because the design depends on them, with the date checked, 10 December 2026.

- Cloudflare quick tunnels do not support server sent events.
- Quick tunnels cap at 200 in flight requests, returning 429 beyond that.
- The address changes every time the tunnel starts, and there is no way to keep it.
- No uptime or service guarantee. Documented as for testing and development.
- A protected tunnel mode exists requiring an email code, but it needs an interactive browser and cannot serve
  a non interactive client, so it is unusable for an agent.

---

## Part 11. Paste reconciliation

10 December 2026, paste 1, the original design conversation. Stored verbatim in `notes/pasted-log.md`.

**Checked against this record first.** Already covered, so nothing was duplicated: the pitch, one session, the
public address, the pairing code, signed requests, the tunnel helper, the folder jail, lent folders and patch
out, Linux shaped tools, errors that correct the agent, hot reload, Rust only custom tools, limits, privacy in
both directions, the reconnect window, signed updates, the identity line, settings versus policy, rate limiting
and pause, no windows, approvals versus undo, and the whole red team program.

**Added by paste 1.** D-47 abuse control, D-48 crash dialogs and the window test, D-49 dependency budget, D-50
call shapes and the permanence of tool names, D-51 zero shell target, D-52 notification tiers, D-53 shutdown
sequence and panic path, D-54 settings as a form over one file, D-55 ignored means invisible, D-56 two more
folder refusals, D-57 update mechanics, D-58 visible drift, D-59 the foundation, D-60 the licence.

**One wording conflict.** The paste names the privacy levels minimal, identity and paranoid. D-28 records them
as minimal, identity and strict. The record wins. The name is cosmetic, nothing depends on it, and changing it
later is one line.

**Deliberately not copied in here, because the spec holds it:** wire field names, the Windows path torture
cases, the seventeen red team domains, and the contents of the dependency table. This record holds decisions
and reasoning. Copying engineering detail into it would make two sources of truth, and they would drift apart.

**Live lists touched in this pass, no decision text changed.** The file map in Part 8 still pointed at the spec
path from before the rename, and the open list gained O-07. Every decision from D-01 to D-46 is exactly as it
was.

---

## Part 12. The foundation as built

10 December 2026. The nine pieces in D-59 now exist as code: 2,473 lines including tests, in `crates/core`.

| Module | Boundary |
|---|---|
| `jail.rs` | one, the folder line: the lexical half plus a second check on the resolved final path |
| `kernel.rs` | two, the operation set, and the five steps in a fixed order |
| `policy.rs` | three, deny beats ask beats allow, and anything unmentioned is denied |
| `audit.rs` | four, write and flush before the act, hash chained, verifiable |
| `session.rs` | five, every state against every input answered explicitly |
| `wire.rs` | six, envelope, codes, jobs, cursors |
| `errors.rs` | seven, code, message, hint, usage, and a call the agent can run |
| `time.rs`, `rng.rs` | eight, both behind traits, both fakeable, neither reachable from the logic |
| `iface.rs` | nine, intents in, events out, pure and replayable |

**The definition of done, executed.** 44 tests. 29 unit tests, 9 in `tests/foundation.rs`, 6 in `tests/jail.rs`.
The program pairs, admits, signs a call, reads a file through the folder line, writes its record before the
read, and refuses the four attacks: a bad signature, a replay, a path escape, and a second agent. The ordering
is proven rather than asserted, because the audit sink and the fake platform write into one shared event log,
and the test checks that the flush lands before the read and that a refusal produces neither.

**Three design points settled while building, worth keeping.**

- A refusal is not an act, so its record may be written after the decision. It is still written, because a
  denied attempt is a security event. Only a refusal may happen without a prior record.
- The folder line always emits Windows separators. A POSIX translation exists in `LocalFs` so the line can be
  attacked during development on another system. It is test scaffolding, not a portability layer, and it is
  marked as such in the code.
- Every auth refusal reports the same code on the wire and a different reason locally. The wire learns nothing,
  the audit log learns everything.

**What this does not prove, stated plainly.**

- No Windows target and no wine were available here, so nothing ran as a Windows binary. There is no Windows
  toolchain in this environment to add, because rustup is absent.
- The one part that truly needs Win32, resolving a final path from an open handle, is a trait method with no
  Windows implementation yet. The current `LocalFs` uses a path based resolve, which is closer to correct than a
  string prefix check but still has the race the record says to close.
- The second check is tested against a real symbolic link pointing outside the workspace, which is the same
  shape of attack as a junction. A real NTFS junction and a reparse point remain untested.
- The lexical half is genuinely tested, because it is pure string handling and has no platform in it.

**Next piece of work.** `crates/platform` with the handle based final path, the job object, and the hidden child
processes, then the same tests pointed at it from Windows.

**Status:** built. D-59 stays provisional until the owner runs it on Windows, which is where the remaining
information is.

---

## Part 13. The platform layer

10 December 2026. `crates/platform` exists. 62 tests pass on the development machine.

**What is in it.**

| Piece | Why |
|---|---|
| `sys::final_path` | asks the system where a file actually is, from an open handle. The real half of the folder line |
| `sys::Job` | a job object with kill on close, memory ceilings, a processor share and a process count |
| `sys::hide` | children start with no window, using the flag that keeps their output readable |
| `sys::suppress_crash_dialogs` | a dying child cannot steal focus with a system dialog |
| `sys::visible_windows`, `sys::window_intruders` | the assertion behind the one window rule |
| `verbatim`, `tree`, `limits` | the parts with no system calls, kept portable so they can be tested anywhere |

The kernel now runs on `ThisMachine`, which fills in its `Platform` trait. Nothing in the kernel knows which
platform it got.

**The evidence, and how far it goes.** A real Windows target was installed into `/var/tmp` in this environment,
and `cargo check --target x86_64-pc-windows-gnu --workspace --all-targets` finishes clean. That means every
Win32 call signature, every struct field and every feature gate in `sys::windows` was verified against the real
definitions rather than guessed from memory. It caught three mistakes that would otherwise have shipped:

- `CreateFileW` and `CreateJobObjectW` need the `Win32_Security` feature, because of a parameter type.
- The processor share is an anonymous union field, not a plain field.
- Three unused imports that only mattered on one platform.

**What is still not proven.**

- Linking. Producing an exe needs mingw-w64, which is not in this machine's package lists, needs root to
  install, and is not bundled with the toolchain beyond two crash objects. So no executable was produced.
- Running. There is no wine here either, so no Win32 code executed.
- Therefore: the five Windows tests are written, type checked, and unexecuted.

**The five tests waiting for Windows.** A junction that points out of the workspace is refused. A resolved path
arrives without the verbatim prefix. Five spawned children own no visible window. A child dies when the job
closes. A legal processor share is accepted by the system.

**How to run them.** `cargo test -p proxtrace-platform` on a Windows machine. Each test cleans up after itself
and the junction test skips itself politely if the machine's policy forbids creating one.

**Environment notes for whoever comes next.** rustup and the Windows target live in `/var/tmp`, which is outside
the workspace and therefore not saved with it. Reinstalling them costs about a minute:
`curl https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.85.1`, then
`rustup target add x86_64-pc-windows-gnu`. Cargo home and both target directories are in `/var/tmp` too, so the
workspace holds source and nothing else.

---

## Part 14. The first run on Windows

10 December 2026. The owner ran `cargo test -p proxtrace-platform` on the real machine. All 23 tests passed,
and one line of the output is the one that matters: `Junction created for ...\ws\escape <<===>> C:\Windows`.

**What that settles.** The junction really was created, by the operating system, pointing at the Windows
directory. The read through it was refused. So the second half of the folder line is real: a handle based
resolve returned the true location, the verbatim prefix was stripped correctly, and the component comparison
rejected it. The claim that a string prefix check would have passed this is now demonstrated rather than
asserted. The other Windows tests also passed: no child owned a visible window, a child died when its job
closed, a processor share was accepted, and a resolved path arrived without the prefix.

**What the passing run did not catch, and why it did not.** `Kernel::read` was opening the file twice: once to
ask where it lives, then again to read it. Between those two opens, the path can be swapped for a link pointing
somewhere else, and the check would have been true at the moment it ran and false at the moment of the read.
The junction test passed because nothing swapped anything. This is the difference between a lock and a lock
shaped object, and it was found by reading the code after the test went green, not by the test.

**The fix, D-61.** `Platform` gained `read_guarded`, which takes a check as a closure and holds one handle across
all three steps: open, ask the handle where it is, run the check, then read from that same handle. The Windows
implementation overrides the default. The trait keeps a two step default so a shim can still satisfy it, and that
default is documented in the code as the weaker version rather than quietly trusted.

**A new test that would have caught the shape of it.** The guarded read is now called directly with a check that
always says no, and asserts that no bytes come back even though the file is perfectly readable. That proves the
closure runs before the bytes, which is what the two step version could not promise.

**What the Windows type check caught while doing this.** `ReadFile` is gated behind the IO feature, `GENERIC_READ`
lives in Foundation rather than the filesystem module, and its buffer is a byte pointer rather than a void
pointer. Three mistakes, each a compile error against the real headers and invisible from memory.

**Still two step, and said out loud.** `write` and `list` still resolve and then act. Listing is harmless.
Writing is not: a write through a swapped link is worse than a read. The correct treatment is to open the
parent directory, hold that handle, create the file relative to it, and ask the new handle where it landed, which
is the Windows form of the open-relative pattern. That is O-08 and the next piece of work.

**Small cleanups from the same run.** The unused `publish` field in the workspace manifest is gone, which
removes the only warning cargo printed, and one unused import that only existed on one of the two platforms.

**Where the evidence stands.** 62 tests pass on the development machine with no warnings. The Windows target
type checks every line of platform code and builds both libraries. Linking a Windows test binary still needs
mingw-w64, which this machine cannot install, so the run on Windows remains the only source of runtime truth,
and the owner is the one who runs it.

---

## Part 15. The whole suite on Windows, and the last hole closed

10 December 2026, two things happened in the same turn.

**The full suite ran on Windows for the first time.** 67 tests, all passing, no warnings, and the `publish`
warning the owner reported is gone. The junction was created against `C:\Windows` again and refused again,
this time through the single handle path from D-61. The guarded read test passed, which means the check really
does run before the bytes are returned rather than after. The 44 core tests, including the four attacks and the
folder line torture cases, had only ever run on Linux until this run.

**Then the last known hole was closed, D-62: writes no longer have a window.** Writing used to resolve a path,
check it, and then write through the name, which is the arrangement a junction defeats. The Windows path now
does four things in an order that cannot be reordered safely:

1. Resolve the containing directory and check it, before anything is created.
2. Create a fresh, uniquely named file and ask its own handle where it landed, checking that too.
3. Write the bytes into that handle.
4. Move the result onto the target name, replacing the directory entry.

The fourth step is the one that matters. A move replaces whatever sits at the name rather than writing through
it, so a link at the target is replaced, never followed. The naive version writes into `C:\Windows` and reports
success.

**Consequences accepted, and they are real.** Replacing the directory entry means the file's old identity is
gone: its ACLs, its hard links and its creation time are not preserved, only its content and its name. For a
workspace the agent owns, that is the right trade. It is also why the write is atomic now, which the shutdown
sequence wanted anyway.

**Two new Windows tests, both falsifiable.** One points a junction at a directory outside the workspace, tries to
create a file through it and tries to replace an existing file through it, then asserts that no new file appeared
and that the existing content is byte for byte unchanged. The other writes a file, reads it back, rewrites it, and
asserts that no temporary file was left behind. The outside directory in the first test is one the test creates,
so a failure is visible rather than landing somewhere nobody looks.

**A bug the new test found immediately.** The default guarded write assumed the containing directory already
existed, so writing `notes\today.txt` into a workspace with no `notes` folder was refused with `OutsideRoot`
rather than creating it. It now walks up to the nearest thing along the path that already exists and checks
that. This is exactly the sort of thing that only appears when a test writes instead of reads.

**What is still weaker, said plainly.** `list` still resolves and then acts, which is harmless because reading
a directory listing through a link reveals nothing the agent could not get by listing the target directly, and
nothing is modified. The default `write_guarded` used by the development shim still has the window, is documented
in the code as the weaker version, and is never compiled into a Windows build.

**Where the evidence stands now.** 64 tests pass on the development machine, no warnings. The Windows target type
checks every line and builds both libraries. The owner's Windows run is the runtime truth: 67 tests at the time
of the run above, and 70 once the two new write tests are included.

**D-59's condition is now met.** The nine boundaries exist, run on the target platform, and refuse the four
attacks there. The foundation is finished in the sense the record defined it. What remains before the app can do
anything useful is the parts that were deliberately excluded: the tunnel, the server, the screens, and the tools.

---

## Part 16. The app starts: the server behind the tunnel

10 December 2026. The foundation was finished and the owner said the design work had become a weight. So this
turn spent nothing on design and wrote the first piece of the app instead.

**What exists now.** A fourth crate, `proxtrace-server`, holding the local server that the tunnel will eventually
point at. It has no clouds in it and no network dependencies: it owns a kernel, and it answers HTTP.

**The order, which is the whole design.** Parse with hard bounds. Check the protocol header. Authenticate. Route.
Act through the kernel. Each step exists because the one before it cannot be trusted until it passes.

- Parsing is bounded at 8 KiB of headers and 1 MiB of body, refused before the gate runs, because reading an
  unbounded body is the cheapest attack a public tunnel offers.
- Authentication needs all five signed headers, the agent key matching the paired key byte for byte, a timestamp
  inside the window, an unused nonce, and a signature that covers method, target, body hash, time, nonce and
  session. Every failure returns the same body and the same status, tested by comparing three different failures
  for equality.
- Routing happens after the gate, so a scanner without a key cannot tell a real path from an imaginary one.
- The kernel decides everything about files. The server never inspects a path, because doing it twice means two
  answers to one question.

**Four routes, deliberately plain.** `GET /px1/hello` reports session state. `POST /px1/fs/read` returns text, or
base64 when the bytes are not text, never a guess. `POST /px1/fs/list` returns names. `POST /px1/fs/write` takes
text. A job and cursor model exists in `wire.rs` and is not used yet; these four routes are synchronous because
they are small and the polling layer can be added over them later without changing them.

**Two things the code forced, both real.** The kernel could not cross a thread boundary, which the server needs
because accepting connections happens on another thread, so `Platform` and `Sink` now require `Send`. That turned
two test sinks from `Rc<RefCell<_>>` into `Arc<Mutex<_>>`, which is what they should have been in a program that
has threads.

**Two bugs, both in my own tests, both worth keeping as lessons.** A length assertion counted 23 bytes for a
24-byte string. And a loop that sent three escape attempts reused one nonce, so the second and third were refused
as replays and the test was measuring the wrong refusal. Replay protection caught my test, which is the right
direction for that to happen.

**Counting.** 82 tests pass on the development machine, no warnings, across five binaries. The Windows run now
covers 87.

**Honest gap this turn.** The sandbox toolchain cache was cleared between turns, so the cross target for Windows
and the rustup that installed it are both gone. The Windows type check could not be re-run. The new crate contains
no platform specific code at all, and the two trait changes are platform neutral, so the risk is small, but it is
not measured, and the next Windows run is what measures it.

---

## Part 17. Two more layers, and where the phases actually stand

10 December 2026. The owner could not test, so the turn went to work instead. Two crates were added: the tunnel,
and the app that ties everything together.

### The roadmap, as it was locked in D-43

| Phase | What it means | Standing now |
|---|---|---|
| 0 | Prove the dangerous things before building on them | Done. Four attacks, the junction, the job object, no visible window, guarded reads and writes |
| 1 | One working loop: pair, admit, sign a call, read through the folder line, write an audit line | Nearly done. Everything except pairing, which is why O-09 exists |
| 2 | Real tools, and the safety around them | Not started |
| 3 | Undo, and the journal that makes it possible | Not started |
| 4 | The edges: narrow layouts, tunnel fetch and verify, updates, handoff | Verification of a downloaded helper is written, the rest is not started |
| 5 | Living with it: reconnect window, settings against policy, privacy, first run | Not started |
| 6 | Making it good: polish, the small screen, the last ten percent | Not started |

The rule that governs the order is unchanged: no phase introduces a new shape of architecture, and each phase ends
with something usable. Phase 1 is the first candidate for that.

### The tunnel crate

`proxtrace-tunnel`, 27 tests, three parts:

- **Finding the address.** It looks for a host suffix, never a log format. The tests use the two lines the helper
  really prints, plus a trailing full stop, a path after the host, a foreign host, and a bare suffix. A helper
  release that rewords its message cannot break this, and a helper that stops printing a cloudflare host fails
  loudly rather than handing back something that is not a tunnel.
- **Verifying the helper.** Two checks, because one is not enough: a hash of the exact bytes pinned at release
  time, and a signature over a sentence naming that hash and the version. The pin alone only proves the file
  matches whatever the pin says. Five tests, including one flipped byte and a pin signed by the wrong key.
- **Keeping the address alive.** A child that dies restarts after 1, 2, 4, 8 then 15 seconds. Six failures in a row
  gives up loudly instead of retrying for an hour. A run that lasted longer than a minute does not spend one of
  those attempts, so a tunnel that worked all afternoon and then dropped is not punished as a crash loop. A new
  address is announced as new, never edited in place. Ten tests, all without a real process, plus one with a real
  shell that proves the pipe wiring and the exit code.

### The app

`crates/app`, one binary, `proxtrace`. Two commands.

`proxtrace key` prints the public half of the agent key, which is what a person would type into the agent side.

`proxtrace serve --workspace DIR [--helper PATH] [--port N]` opens one folder, answers on a loopback port, and
keeps a public address alive in front of it when a helper is given. It prints one line per fact, writes audit
records to a file it flushes every time, and runs until killed.

Three tests, all of them starting the real binary and talking to it over a socket rather than calling into the
library. One asserts a signed request is answered and the same request twice is refused as a replay, one asserts
an unsigned request gets the same answer as a wrongly signed one, and one asserts the address a helper prints is
reported. A smoke run by hand prints:

```
workspace: /home/user/ws
session: ses_BTY3AGNS4GG2M44T9J3XRB0VHB
agent key: Jl1vZE02UwvGoaZ2CgMd7EHdDhcEqZke65sODuobfDs=
listening: http://127.0.0.1:33023
tunnel: none, this machine is only reachable from itself
```

### Two things that are open, and why neither is hidden

**O-09. The app starts its session admitted.** Nothing runs before a human admits an agent, and the app currently
does the opposite of that in order to have a loop at all: there is no pairing screen, so there is nothing that
could ask. This is the one place where the code contradicts the promise, it is written in the source where the
decision is made, and it must be closed by the pairing flow before this binary is handed to anyone who is not us.

**O-10. The helper is not job limited yet.** The platform crate can create a job object and kill a child with it,
and the app does not use it yet, so stopping the app leaves the helper running. Visible to the operator, invisible
to the machine. It is the next thing after pairing.

### Counting

112 tests, no warnings, five crates, 5853 lines of Rust. Phase 0 is closed, phase 1 is one feature short, and the
two features that are missing are named above rather than implied.

---

## Part 18. Pairing, and phase one finished

10 December 2026. The loop has been runnable since the last part but open at the front: the app admitted its one
session without asking anybody. That is now closed, and the five criteria of phase one are each demonstrated by a
test against the real binary rather than by a claim in this record.

### D-63. The code is the approval

**Decision.** The twelve symbol code is the human's decision. The app makes it, puts it on the screen, and the human
reads it to the agent they are talking to. When the agent sends it back, that agent is admitted. There is no second
confirmation step.

**Why this is not weaker.** The alternative was: agent asks, the app shows the request and a name, the human presses
approve. That puts a name on the screen and asks the human to believe it, which is a decision made from a claim the
attacker wrote. Handing over a code makes the human's act the thing that grants access, and the agent that receives
it is by construction the one they chose to speak to. The screen can still show the name afterwards, for the record.

**What makes it hold.** The code is never returned in an HTTP response. A test asserts the response body does not
contain it, because a code that comes back over the same channel would let an agent approve itself and turn the
human into decoration.

**What must also hold, and a test was written for it after the first version failed to.** The code alone is not
enough: it must be redeemed by the key that asked. Without that check, anyone who learned a code could hand the
pairing to somebody else. The first version did not compare the prover against the asker; writing the test found
it. That is the second time this project has been corrected by writing the test rather than by thinking.

**Consequences.** One agent per session, so a second key is refused rather than queued. A wrong code costs the
asker thirty seconds, which is what stops the code being worn down by guessing. A pairing is remembered in
`paired.json` as a name and a public key, never a secret, so the next run starts paired and the code is only needed
once.

### D-64. The helper starts inside a job object

The platform crate could already create a job and kill it; nothing used it. Now `ChildGuard` attaches a child at
spawn and kills the job on drop, and the app passes default limits. If the app is killed rather than asked to stop,
the helper still dies, because kill on close is a property of the job rather than an instruction we have to be
alive to give.

**Honest gap.** There is no job object on POSIX, so a POSIX build can still leave a helper running. The guard says
so in its own source rather than pretending the property holds everywhere. The machine that matters here is
Windows, and this is another thing only the owner's run can confirm.

### What the app does now

```
proxtrace serve --workspace DIR [--helper PATH] [--port N]
proxtrace forget
```

It starts closed and prints `pairing: waiting for an agent to ask`. When an agent asks, it prints the code and says
in the same breath that nobody is admitted yet. When the code comes back, it prints `paired: NAME`, saves the
pairing, and the session is admitted. `forget` deletes the record so the next agent starts from the beginning.

### Phase one, criterion by criterion

| Criterion | How it is shown |
|---|---|
| Pair | `nothing_is_answered_until_a_human_hands_over_the_code`, against the real binary over a socket |
| Admit | the same test, after the code, when a call that was refused a moment earlier succeeds |
| Sign a call | every request in every test is signed; unsigned and edited requests are refused |
| Read through the folder line | that test reads `hello.txt` and gets its bytes; escape attempts are refused with a jail code |
| Write an audit line | that test reads the file on disk and asserts `read.intent` and `read.done` are both in it |

Phase one is finished. What it does not have is a screen, a tool for the agent to call, or undo, which are phases
two, three and six.

### Counting

127 tests, no warnings, five crates. Phase 0 and phase 1 are closed. Phase 2 is the next thing: a tool manifest, one
real tool, and the limits around it.

---

## Part 19. Phase two: a tool, a manifest, and a deadline

10 December 2026. The loop could answer an agent but had nothing for it to call. This part gives it one tool and the
rules around tools, and deliberately stops short of the screens.

### D-65. A manifest that carries an unknown key is refused

The rule already applied to imported settings now applies to tools: unknown keys reject the whole manifest rather
than being ignored. A tool that declares `"sandbox": "strict"` and is silently ignored has told the person
installing it something false, and the difference between a restriction someone applied and one nobody read is
exactly what a manifest exists to remove.

**Also refused, for the same reason.** Two commands with one name. An argument that is both required and defaulted.
A name that is not lower case letters, digits and dashes. A tool with no commands. A manifest from a schema version
this app does not read. Each has a test, because a validator that is only exercised by valid input is decoration.

### D-66. Tools speak one line of json at a time, over their own streams

A tool is a child process. It reads one request per line, writes one response per line, and stops when the app
closes the pipe. `describe` is answered by every tool before anything else, which is how the app learns what the tool
is without a configuration file.

**Why this and not something grander.** The alternative shapes were a plugin ABI, a socket, or an HTTP server per
tool. A line on a pipe needs no port, dies with the app, cannot be reached from outside the machine, and can be
killed the moment it misbehaves. A tool that prints anything else on stdout breaks the contract, and the reader
treats that as a failed call rather than as noise to be parsed.

### D-67. A tool that stops answering is killed, and its refusals keep their own codes

Every call has a deadline, ten seconds by default. When it passes, the job object takes the process down and the
agent is told the tool was stuck, not that the folder was empty. An empty answer and a dead tool look identical to
an agent, and only one of them is true.

**Refusals pass through.** If a tool says an argument is missing, the agent is told that, with the tool's own code
and hint. A code the app does not recognise is replaced with a generic refusal, because an agent must never be
handed a code the app itself would not produce.

### What exists

`crates/tools` holds the protocol and the first tool. `px-find` searches a folder for text: read only, a limit on
matches, hidden folders and build folders skipped, files over a megabyte ignored. It refuses a path outside its root
even though the app checks first, because a second check costs nothing and survives somebody calling the tool
directly.

`proxtrace tool PROGRAM --workspace DIR --describe` prints what a tool says about itself.

`proxtrace tool PROGRAM --workspace DIR --call grep text=TODO` runs it inside the same limits the app will use.

Real output from this machine:

```
$ proxtrace tool px-find --workspace /tmp/ws3 --call grep text=TODO
{
  "files_scanned": 1,
  "matches": [ { "file": "src/one.rs", "line": 2, "text": "// TODO: write this" } ],
  "truncated": false
}

$ proxtrace tool px-find --workspace /tmp/ws3 --call grep text=x path=..
px1.jail.parent_escape: find: ..: that path leaves the workspace
```

### What this is not yet, said plainly

There is no route for the agent to call a tool yet: the tools are reachable by a person at a terminal and by nothing
else. There is no install screen, so the promise that installation is the boundary is still a sentence rather than a
button. A tool runs with the rights of the person who installed it, which is the accepted stance, and the manifest is
a claim rather than a guarantee: it says what the app will allow, not what the code will do.

### Counting

158 tests, no warnings, six crates. Phase two is roughly half done: the contract and the runner exist, the agent
facing surface and the install boundary do not.

---

## Part 20. Phase two finished: the agent can call a tool

10 December 2026. The tool surface an agent can reach, and the order in which it is refused.

### The order, which is the whole content of this part

A tool call arrives signed. Before anything runs:

1. The gate. A session that is not admitted gets nothing.
2. The tool has to exist, and the command has to exist inside it. Both are checked against what the host reports,
   which is the manifest the tool described itself with at startup.
3. The arguments are checked against the manifest. Unknown, missing and wrongly typed arguments are refused here,
   which costs a string comparison rather than a process.
4. Every path argument goes through the folder line. A tool is never handed a path the app would have refused.
5. The policy. A tool declaring read access needs the read capability; declaring write needs the write capability.
   This is the only place the declaration is believed at all, which is why it is checked here and not in the tool.
6. The audit line, written and flushed before the call.
7. The call.

Then `tool.done` or `tool.failed`, and the answer.

**Two of those steps have tests whose only job is to prove the tool was not reached.** A missing argument and an
escaping path both assert a call count of zero on a fake host. A test that only checked the reply would pass with
the tool running first and the app refusing afterwards, which is the shape of bug this order exists to prevent.

### D-68. The wire layer never learns that a process exists

The server owns the order and a `ToolHost` trait. The app owns the processes. A test of the routes uses a fake host
and never needs a tool binary; a test of the app uses the real one. Neither test has to pretend to be the other,
and the wire layer has no way to spawn anything even by accident.

### D-69. A tool's failure is the tool's failure

When a tool answers with a refusal, the agent gets the tool's own code and hint. When a tool stops answering, the
agent gets `px1.tool.stuck` and the session carries on. A broken tool costs one call, not the folder.

### What it does now

```
$ proxtrace serve --workspace /tmp/ws4 --tool px-find
workspace: /tmp/ws4
session: ses_VQ9B3969ECBHE82ZXY7MEF2AHY
listening: http://127.0.0.1:35255
audit: /tmp/pt4/audit
tools: /var/tmp/ptarget/debug/px-find
pairing: waiting for an agent to ask
tunnel: none, this machine is only reachable from itself
```

After pairing, `GET /px1/tools` returns the manifests and `POST /px1/tools/call` runs one. A test does exactly that
against the real binary: pair, list, call `find grep TODO`, read the file back, and assert that `tool.intent` and
`tool.done` are both in the audit log.

### Counting

166 tests, no warnings, six crates. Phase two is done in behaviour: a tool exists, it says what it is, it can be
called, it can be refused, and it can be stopped.

**What phase two still does not have, and phase six will.** A screen. Nothing about tools is visible except in a
terminal that prints a path. The install prompt, which is the security boundary for a tool that runs with your
rights, is still a sentence in a document rather than a moment in the app.

---

## Part 21. Phase three: the journal, and taking a write back

10 December 2026. Every write now records what it is about to destroy, before it destroys it, and the most recent of
those records can be applied in reverse.

### D-70. A write that cannot be journalled is not made

The order inside a write is now: gate, budget, folder line, audit intent, **capture what is there**, write.

If the capture cannot be written and flushed, the write does not happen and the agent is told the app is not ready
rather than that the request was wrong. This is the same discipline as the audit intent line, for the same reason:
a promise made after the act is not a promise. The app refuses to start at all if the journal folder cannot be
opened, because a session whose writes cannot be taken back is a session nobody agreed to.

The capture also has a third case that took some care. A file that cannot be read is not the same as a file that is
not there: one means "nothing to lose, record that the file was created", the other means "I cannot promise
anything about what is in there, so do not touch it". The second refuses the write.

### D-71. Undo is a write, and is not allowed to be a way around anything

Undoing goes through the gate, the budget, the policy and the audit log, exactly like the write it reverses. The
path is admitted again through the folder line rather than trusted from the record, because the policy may have
tightened since and undo does not get to be an exception. An agent whose write permission was removed cannot undo
with it.

The entry is marked taken back only after the file is back on disk. A crash in between leaves an entry that can be
tried again, rather than a file nobody knows about.

### D-72. Restoring checks the hash of what it puts back

Every capture stores the size and the blake3 hash of the contents. Before restoring, both are checked. A journal
entry whose contents have changed since is refused rather than written, because restoring corrupt bytes over good
ones turns a recoverable mistake into an unrecoverable one. There is a test for exactly that, and it uses the same
length of bytes so it tests the hash rather than the size check.

### Bounds, stated rather than implied

Two hundred writes stay reversible. Beyond that the oldest entries are dropped and their contents deleted, so the
oldest writes stop being reversible. `Journal::limit` says how many are kept, and the app prints nothing about it
yet, which is a gap the screen will close.

### The bug this part found

The platform shim used on the development machine translates the folder line's Windows separators to Unix ones in
every method it implements. The two methods added for undo, `exists` and `remove`, are default methods on the trait,
and the shim did not override them, so both were handed a name containing a literal backslash.

The consequence in one direction was a failed undo. In the other direction it was worse: `exists` reported an
existing file as absent, which would have recorded "there was nothing here" about a file that was there, and undo
would then have deleted it. That is the second time this project has been caught by the same trap, and it is now
written in the shim next to the code that trips over it.

### What it does

```
$ proxtrace serve --workspace /tmp/ws5
journal: /tmp/pt5/journal
...
$ proxtrace undo --workspace /tmp/ws5
there is nothing left to take back
```

After a write, the same command puts the file back and says so. The agent has the same power through
`POST /px1/undo`, which is covered by five tests: restores a replaced file, removes a created one, walks back two
writes in order, refuses when there is nothing left with `px1.undo.nothing`, and writes `undo.intent` and
`undo.done` into the audit log.

### Counting

182 tests, no warnings, seven crates. Phase three is done in behaviour: writes are reversible, undo is auditable,
and the boundary between "cannot be undone" and "will not be written" is enforced rather than intended.

**Still missing, and it is a screen again.** Undo is a command and a route, not a button. Nothing shows you what is
in the journal, how much room it has left, or which writes have already fallen off the end.

---

## Part 22. Phase four: the edges

10 December 2026. The owner could not test, so the turn ran to a phase boundary. Phase 4 as it was written in D-43
is "the edges: narrow layouts, tunnel fetch and verify, updates, handoff". Three of those four are now built and
the fourth is moved with its reason written down, which is the point of a record like this: a missing item that is
named is a different thing from a missing item.

### The four items, and where each stands

| Item | Standing |
|---|---|
| Tunnel fetch and verify | Done. A helper is installed from a file or an http address, and only if its bytes match a pin signed by the key the build carries |
| Updates | Done. A signed manifest, a hash check on the payload, one question, a whole file replaced, the old one kept until the new one starts |
| Handoff | Done. The app writes the note for the agent, prints it when an address appears, and can print it again on demand |
| Narrow layouts | Moved to phase 6, see D-78 |

### D-73 The pin carries the claim, the app carries the key
A pin file says: this version is these bytes, and here is a signature over both. It does not say who signed it. The
key it is checked against is compiled into the app.

**Why:** a pin file that named its own key could bring its own signer, and then the check would be decoration. Any
file that can say "trust me because I say so" is not a trust decision, it is a greeting.

**Consequence, stated where it is paid:** rotating the key needs a new app version, and a person who cannot install
the new version is stuck on the old key. Accepted for now because there is no key and no rotation yet, and written
down here so it is not discovered later as a surprise.

### D-74 The app does not speak TLS, and says so instead of pretending
`https://` addresses are refused by the helper and update commands with an instruction: open the address in the
browser, save the file, give the app the path. `file://`, plain paths and `http://` are read by a small client in
`crates/app/src/source.rs`: one request, three redirects at most, a 256 MiB ceiling, chunked or sized bodies.

**Why:** certificate checking is the whole value of https, and an https client that skipped it would be a lie with a
padlock on it. Vendoring a TLS stack is possible and is not a v1 decision, because it adds a dependency that has to
be kept current forever in exchange for saving a person one download.

**The security claim is unaffected.** Verification happens after the bytes arrive, on the bytes themselves, against
the release key. Whether they came over the wire or out of a downloads folder changes nothing about that check.

**Rejected:** shelling out to `curl.exe`, which exists on Windows 10 and later. Rejected because it makes the
app's trust depend on a tool the user did not choose, and because the answer to a missing capability is to say what
is missing, not to borrow somebody else's.

### D-75 An update replaces the whole program, once, after one question
The order is fixed and each step can end it: verify the signature on the manifest, compare versions as numbers,
download the payload, hash it against the signed manifest, ask one question, then swap. The swap writes the new
file beside the old one, renames the running program to `proxtrace.old`, renames the new one into place, and puts
the old one back if that second rename fails. The old file is deleted the next time the new one starts, because
starting is the only proof that the update was worth keeping.

**Why:** "updates are never unrecognisable" cannot be delivered by a patcher, a delta format, or a renamed file. It
is delivered by the new program being a whole program from the same key, and by the old one still being on disk
when the new one does not start.

**Older or equal versions end the update.** A mistaken or malicious mirror cannot walk a person backwards.

### D-76 A helper named by hand is used, and the app says it was not checked
`serve --helper PATH` still takes a path and still runs it. It now prints one line saying that file was named by
hand and was not checked against a pin.

**Why:** the person naming a file on their own command line is making the decision themselves, the same reasoning
as a custom tool. What must not happen is the app implying a check it did not do. `proxtrace helper add` is the
checked road; `--helper` is the road a person takes when they already know what they are pointing at.

**Rejected:** making `--helper` verify too. It would lock a person out of their own test script, and a script that
is not a pinned release is exactly what somebody testing a tunnel has.

### D-77 The note for the agent is written by the app, and never carries the code
`handoff::text` produces the block a person pastes to the agent: the address, the protocol, the three pairing steps,
the endpoints, which tools exist and what they do, and what the folder does not allow. It is printed when an address
appears, printed again when a new address appears, and printed immediately with a local-only warning when there is
no tunnel.

**Why:** the alternative is a person describing the protocol from memory to an agent, which is how a code gets
forwarded and an endpoint gets invented. The note says nothing the app does not enforce.

**What it deliberately lacks:** the pairing code, because a note with a code in it can be forwarded, and any key,
because the app never has a private half. A test refuses any twelve character token drawn from the code alphabet,
so the rule is checked rather than remembered.

### D-78 Narrow layouts moves to phase 6, because there is no screen to lay them out on
The constraint stands and is unchanged: nothing ever wraps, four breakpoints, priority columns, cell-based width,
a minimum-size message, marquee only on the focused item. There is no TUI yet, so a layout with four breakpoints
would be four breakpoints nobody ever sees. Phase 6 is where the screen is built, and the constraint travels there
with it.

**What exists instead, and honestly:** the app prints one line per fact. Prose in a terminal wraps because the
terminal wraps it, and there is no cell-based layout to hold a rule about wrapping.

### D-79 A development build can sign its own pin, and is compiled out of release builds
`proxtrace helper pin --from PATH` prints a pin signed with the development key. The seed is in the source. A
release build does not contain the command, and `trust::release_key` returns `None` there until a release key
exists.

**Why:** without it, the install path cannot be walked by anybody until a release exists, and the person who has to
test this is the owner. With it, the whole road is walkable today: pin, install, serve, tunnel, note. The command's
own output says the check proves the machinery works and nothing about who made the file, and every command that
reaches a pin prints the development warning first.

**Risk accepted:** a development build cannot vouch for a download. It says so in `proxtrace helper`, in `helper
add`, and in `helper pin`, on three separate lines, because one line in one place is how that fact gets lost.

### The bug this found
`source::beside` resolves a name written inside a document. It joined the document's folder and the name, and the
test for a document at the root of an address failed: `http://host:port/update.json` gave `next.bin` rather than
`http://host:port/next.bin`. One character, `>` where `>=` was needed, because the slash that ends a machine's name
is also the first slash of its path.

**Why it matters:** with `>`, an update served from the root of a mirror silently resolved its payload to a
relative path on the local disk. The signed manifest was fine and the file it named was looked for in the wrong
place, which is the kind of failure that reads as "the mirror is broken" rather than "the resolver is wrong". The
unit test now covers the root case and the integration test reads a real update over a loopback socket.

### What was built, in file terms
- `crates/app/src/trust.rs`: the key a build carries, the development key, and one line of honesty for each.
- `crates/app/src/source.rs`: reading bytes from a path, a file address, or an http address, with a ceiling and a
  redirect budget; 8 unit tests including chunked bodies, short bodies, and a document at the root of a site.
- `crates/app/src/install.rs`: pin parsing, the install order, the record of what was installed; 7 unit tests.
- `crates/app/src/update.rs`: manifest parsing, version comparison as numbers, the swap, the cleanup; 9 unit tests.
- `crates/app/src/handoff.rs`: the note; 5 unit tests.
- `crates/tunnel/src/verify.rs`: `verify_claim`, split out of `verify` so a claim about a file that has not been
  downloaded can still be checked; 2 new tests, and `verify` now calls it.
- `crates/app/src/main.rs`: `helper`, `helper add`, `helper pin`, `update`, `handoff`; the installed helper used
  automatically; the note printed on each new address; the previous version cleaned up at start.
- `crates/app/tests/edge.rs`: 15 tests, every one starting the real binary.
- `README.md`: the status section said nothing was implemented, which was true a week ago and is not true now.

### Counting

230 tests, no warnings, seven crates, 11313 lines of Rust. Five consecutive green runs of the whole suite.

The release profile type checks, which matters because the release-only branches of `trust::release_key` and
`helper pin` are otherwise never compiled. That check is `cargo check --release -p proxtrace-app` and it is the
only thing that has ever compiled those branches.

### What the tests prove, and what they cannot
- They prove the install order: a wrong hash installs nothing, a pin signed by another key installs nothing, and
  the file is not written until both checks pass.
- They prove the update order and the swap on Linux, by hand as well as in a test: a copy of the binary was
  replaced, the old one kept, and the old one removed when the new one ran.
- They do not prove anything about Windows renaming a running executable. Windows permits renaming a running
  program and forbids writing to it, which is why the swap is a rename; that belief is untested here, and this
  machine has no Windows target to test it on.
- They prove nothing about cloudflared. Every helper in these tests is a shell script with a shebang.
- The tunnel tests remain advisory, as the owner set out: the real tester is the owner on Windows.

### Open

*All four of the items below are closed in Part 24. This list is left as it was written, because a record that edits
its own past is a record of the last edit rather than of the work.*

- **O-11.** `spec/PROXTRACE-SPEC.md` still describes screens, approvals and a PowerShell tool, none of which were
  built and two of which were rejected. The README now says what exists. The spec has not been brought into line,
  and until it is, the spec is a record of intent rather than a description of the product.
- **O-12.** There is no release key, so no release build can install a helper or an update. Everything on those
  paths is written and tested against a development key that proves nothing about who made a file.
- **O-13.** An update has no address to check against. The code takes `--from`; when there is a release there
  should be an address compiled in, and that is one line and a decision about hosting.
- **O-14.** Installing a helper and replacing the program write nothing to the audit chain. They act on the app's
  own folder, which the agent cannot reach, so the record there is the pin and the version beside the file. That is
  a reasoned choice and not a finished one.

### Where the phases stand
0 done, 1 done, 2 done, 3 done in behaviour with no screen for the journal, 4 done with narrow layouts moved to 6,
5 next, 6 last. Phase 5 is living with it: the reconnect window, settings against policy, privacy, first run.

---

## Part 23. Shipped: the repository, the workflows, and the first release

12 December 2026. The workspace became a public repository at `github.com/goldggs/Proxtrace`, with two workflows and
a first pre-release. Three things in this part are decisions rather than plumbing, and one of them is a bug that
nothing in this machine could have found.

### D-80 The raw conversation dumps stay out of the public repository
`notes/pasted-log.md` and `notes/raw-dump.md` are excluded by `.gitignore` and are not in the repository. Everything
else is: the decision record, the spec, the schemas, the red team programme, the mockup, the source, the tests.

**Why:** those two files are somebody's unedited messages, pasted in their own words, including the parts about
being overwhelmed. They are the right thing to keep in the working copy, because the record of how a thing was
decided is worth having, and they are the wrong thing to publish on somebody else's behalf without being asked.

**Reversible in one line.** Delete the two lines from `.gitignore`, commit, push. Nothing else has to change.

### D-81 A warning is a build failure in CI
`RUSTFLAGS=-D warnings` on every job. The project has been developed against a zero warning count, and a count that
is allowed to drift is a count nobody reads.

**Cost, accepted:** a new compiler release can fail the build on a lint nobody changed. The toolchain is pinned by
`rust-toolchain.toml` at 1.85.1, so that only happens when the pin moves, and when the pin moves the whole point is
to look at what changed.

### D-82 There is a Windows job that cannot run the tests
`ci.yml` has two jobs. Linux builds everything with warnings refused and runs all 230 tests. Windows builds
everything with warnings refused and runs nothing.

**Why:** until today the Windows half of the platform crate, the job object, the verbatim paths and the separator
translation had never been compiled for a Windows target by anything. The tests cannot run there because they drive
shell scripts, so a job that ran them and failed for that reason would be a job everybody learns to ignore. The job
that only builds is the job that stays green when it is right.

**What it does not do:** it does not run the binary. A successful Windows build means the code compiles for the
target. It does not mean the job object works, and the record has said so since phase 0.

### D-83 A version below 1.0 is published as a pre-release
The release workflow adds `--prerelease` when the declared version starts with `0.`. v0.0.1 is a pre-release.

**Why:** the README says which phases are built and which are not. A release page that did not say the same thing
would be the one place where this project overstated itself, and it would be the first place a stranger looked.

**The rule that ends it:** when the declared version reaches 1.0.0, the flag stops being added without anybody
having to remember to stop adding it.

### D-84 A release carries a hash, and says what a hash is not
Every release attaches the zip and a `.sha256` beside it, and the notes quote the hash and say plainly that it is
proof the file did not change in transit and not a signature, because there is no release key.

**Why:** the alternative was to publish nothing verifiable until the key exists, which teaches people to download
whatever the page hands them. A hash that is honestly labelled is worth more than a ceremony that is not there yet.

**What it prepares:** the pin format that `proxtrace helper add` already checks takes exactly a version, a hash and
a signature. When there is a key, the same workflow produces a pin instead of a hash line, and the install path
that is already built and tested starts working against real releases with nothing else changed.

### The bug the Windows job found on its first run
`crates/tunnel/src/spawn.rs` had two tests gated to Unix, because they start `/bin/sh`, and an import above them that
was not gated. The result: the tunnel crate did not compile for a Windows target at all, and nothing on this machine
could have said so, because this machine has one target.

**Fixed** by gating the import the same way the tests are gated. The Windows job then passed.

**Why it is worth writing down:** it is the first defect in this project that the machine could not have found and
the repository could, and it was found in the first four minutes of the first run. That is the argument for the job
existing, made better than the job's own comment made it.

### What else went in
- `LICENSE-MIT` and `LICENSE-APACHE`, because `Cargo.toml` has said `MIT OR Apache-2.0` since the first crate and a
  public repository claiming a licence it does not ship is a defect, not a detail.
- `rust-toolchain.toml`, pinning 1.85.1, so the runner and the machine build with the same compiler.
- `.gitignore` covering build output and every file the app writes at runtime, because none of them belong in a
  working copy and one of them turning up there would be a bug worth noticing.
- `README.md` gained a building section and lost the claim that nothing was implemented.

### Counting
230 tests, no warnings, seven crates. CI green on Linux and Windows. `v0.0.1` published as a pre-release with
`proxtrace.exe`, `px-find.exe`, both licences, the README, and a hash beside the zip.

### What this proves, and what it does not
- It proves the toolchain end to end: a tag becomes a release with a Windows binary in it, and the tag cannot
  disagree with the declared version without the workflow refusing.
- It does not prove the binary runs. Nothing on this machine can run a Windows executable, and the first execution
  of `proxtrace.exe` will be the owner's.

---

## Part 24. 1.0.0: the screen, the policy, and four open items closed

10 December 2026. The last two phases are built and the four things left open in Part 22 are closed — three of them by
building something and one by deciding not to. This part is the last one before the tag.

**O-11 is closed first.** `spec/PROXTRACE-SPEC.md` now opens with a table that says, section by section, what the
document designed and what the program does instead, and why each difference is a cut rather than an omission. The
sections themselves are unchanged: a specification edited to match the code after the fact is worth nothing, and the
interesting part is where the intention moved.

### D-85. The screen is a screen, not a dashboard
`crates/screen` is a pure renderer with no I/O that the tests can drive at any size, and `crates/app/src/live.rs` is the
thing it draws. Four tabs, eight keys, one accent. The rules from Part 18 held: every line is built from pieces whose
widths sum to the window, so nothing can overflow, and the sizes below `MIN_COLUMNS` are refused rather than drawn
badly.

Two things about it are decisions rather than layout:

- **The window is the session.** `q` stops the tunnel, ends the kernel and prints that it did. An agent alone with a
  machine nobody is watching is the failure this app exists to prevent, so there is no way to close the window and
  leave the session running. `proxtrace serve` is the way to run without a window, and it says so on its own first
  line.
- **Quitting cannot leave a broken terminal.** Alternate screen and raw mode are restored by a guard, Control-C
  arrives as a key rather than as a signal, and the input side is switched with `TCSANOW` rather than `TCSAFLUSH` so a
  key pressed during startup is not thrown away. The output side clears `OPOST`, because a terminal that translates
  the second byte of a line ending draws a stray return on every row — which is exactly what the first run looked like.

The screen is tested the only way a screen can be: under a pseudo terminal from `script`, pressing keys, and reading
the frames back (`crates/app/tests/living.rs`). Six tests, and they would be zero if the honest answer had been "it
compiles".

### D-86. Redaction happens before the hash, not after
The privacy setting was first written as a wrapper around the sink, which is the obvious place and the wrong one: the
chain's hash covers the detail, so redacting on the way out leaves every later link pointing at text that is not on
disk and the file fails its own check. The filter now sits inside `Chain` (`crates/core/src/audit.rs`), applied to the
detail before `rec` is computed, and a test proves a redacted two-record chain still verifies.

That is worth a line because it is the shape of a bugs class: a security feature applied one layer too late looks like
it works, and the test that would have caught it is the one that reads the file back and checks the chain.

### D-87. A tool exists only after a person approved that exact file
The install prompt was the last unbuilt security boundary: a tool runs with your rights, and naming a path on a
command line is not the same as approving a program. So the app now keeps a list of approved tools with the blake3 of
the bytes it saw (`crates/app/src/approval.rs`), and:

- A tool that is not on the list is not started. The agent is offered no tools at all, and the line says which file
  was left out and what to run to allow it.
- The approval is by **hash, not by path**, so a tool that was rebuilt, edited, or swapped for another program is a
  different program and has to be approved again. This is the whole difference between this and a PATH entry.
- Approving starts the program once, under the same limits, to ask what it is called. Approving a file under a name
  it does not answer to would make the list lie.
- The output ends with the sentence that matters: *this says which file it is, not what it does.*

### D-88. Installs and updates are on the record now (closes O-14)
`helper add` and `update` write to `audit/installs.jsonl`, in the same chain shape as a session, in two records:
`asked` before the file is put in place and `done` after. The chain resumes across runs by reading the last record
back (`Chain::resuming` and `resume_from`), so two installs a month apart still verify as one file. A refused install
leaves the `asked` line and no `done` line, which is the correct record of an attempt that did not happen.

It is a separate file rather than part of a session because it is about the machine, not about a folder: an install
happens before any folder is opened and an update happens after the one it was opened for is closed.

### D-89. There is no release key, and that is the decision (closes O-12, O-13)
A release build carries no key for downloads, so it refuses to install a helper or apply an update, and says why:

```
this build carries no key for downloads, so it cannot vouch for a helper. a release build carries one.
```

The three options were: generate a keypair on this machine and commit the private half (then the trust root is a file
in a public repository); generate one and throw the private half away (then every install is impossible forever, and
the binary pretends to have a trust root it cannot use); or carry none and refuse. The third is the only one that
tells the truth. A key is a person, and there is no person behind this build to be that key.

The consequence is stated rather than hidden: **v1.0.0 installs nothing and updates nothing by itself.** If you want a
newer version, replace the file. `helper add` and `update` work in development builds against a development key, which
proves the checking works and proves nothing about who made a file — and the app says so at the moment it does it.

O-13 is closed the same way: an update has no address to check against because a self-updater that phones home is a
decision about hosting, telemetry, and who can push a binary to your machine. `--from` is a path a person gave, and
that is the smallest honest version.

### D-90. What 1.0.0 means here
Eight crates, 304 tests, no warnings, `cargo check --release` clean so the release-only branches compile. Phases 0
through 6 built. The version number is not a claim about maturity; it is a claim that nothing in this repository is a
stub, and the open items are closed in this record rather than carried.

Three things are still absent and are meant to be:
- **No release key**, per D-89, so no installs or updates from a release build.
- **No Windows execution.** Nothing on this machine runs a Windows executable, so the `.exe` in the release is
  compiled and zipped and has never been started. That sentence was true at 0.0.1 and is still true.
- **A tool runs with your full rights.** The approval list says which file it is; the job object bounds its time and
  its memory; no sandbox was built and none was promised. `README.md` says so in one line, and so does the screen.

### Counting
304 tests across 8 crates, in this order: 61 in the app's unit tests, 5 that drive the program, 16 edge cases, 8 under
a pseudo terminal, 6 through a real tool; 43 in the core library with 9 foundation and 10 jail tests beside it; 45 in
the server; 29 in the screen; 29 in the tunnel; 20 in the platform; 14 in the tools crate including the two in
`px-find`. Every count in this record is from `cargo test --workspace` on this machine, not from memory.

---

## Part 25. 1.0.1: the binary could not say what it was

12 December 2026. `v1.0.0` was published, and the first thing done with it was the checking any release deserves: the
zip was downloaded, the hash compared, the members listed, and the bytes searched for what should be in them.
`proxtrace.exe` did not contain the string `1.0.0` anywhere.

### D-91. A release build answered every question except the one it could not ask
The cause is a good property of the compiler doing its job on a good property of the design. In a release build
`trust::release_key()` is a constant `None`, so `update` and `helper add` return at their first line, so everything
after that line is unreachable, so the optimiser deletes it — including the only two places `VERSION` was ever
printed. The debug binary has the string; the release one does not.

The consequence is specific and worth stating plainly: **1.0.0 ships a program that refuses to update itself and cannot
tell you which version it is.** Both halves of that are the same decision (D-89) meeting in the wrong place. The
refusal is right. The silence is not: if the file cannot replace itself, the version on the file is the only thing
that tells you what you have.

**Fixed** by `proxtrace --version`, printed from the one place `VERSION` now has a reachable use, with a test that
compares the output against `CARGO_PKG_VERSION` rather than against a literal, so the test does not have to be edited
every time the version moves.

### D-92. This is a patch release rather than a moved tag
The other option was to delete `v1.0.0`, its tag and its release, rebuild and republish the same number. That would
have been tidier to look at and worse in every other way: anyone who downloaded the first zip would hold a file whose
version number no longer identifies it, and this project's whole argument is that a record which can be quietly
rewritten is not a record.

So `v1.0.0` stands as published, with this part describing what is wrong with it. `v1.0.1` is the same program plus
`--version`, and it is the one to download.

### Counting
305 tests. One new line of behaviour, one new test, and one defect found by looking at the artefact instead of at the
source.

---

## Part 26. 1.0.2: the installer fetches, and the tunnel was tested for real

12 December 2026. The question that started this part was the owner's, and it was one sentence: "isn't it just a
simple auto fetch from the cloudflared repo and install it?" The honest answer was no, and the reason was not a good
one — the installer existed, the pin verification existed, and both were unreachable in a release build because there
was no key to check a pin with. So the tunnel was installed by hand or not at all, and the product's main road was a
side road.

### D-93. An install is a download unless you make it something else
`proxtrace helper add` with no arguments now fetches Cloudflare's own release for this platform, prints the hash of
what arrived, puts it in place and records it. The command that took four steps in a README is one command.

What it proves, exactly, and the app says it at the moment it happens:

> this proves where the file came from and not who built it.

That is not a weakness to be papered over, it is the truth about a download over https: GitHub, the certificate
authorities and Cloudflare's release process are all in the chain, and none of them are this app. So two stricter
roads are one flag away. `--expect HASH` turns the hash from a note into a condition, and `--pin FILE` turns it into a
signature, which still needs a build that carries a key — and a build without one says so rather than pretending.

The asymmetry with `update` is deliberate and worth stating: a helper is a file the app runs, but a bad update replaces
the program that does all the guarding. So `update` still requires a keyed manifest and refuses otherwise.

### D-94. https is handed to curl, and the app still opens no TLS connection of its own
The app had no https client and refused the scheme with an instruction to use a browser. That refusal was right about
the danger and wrong about the cost: this app's dependency budget exists so that every line in the tree can be
defended, and a TLS stack is a large number of lines nobody here wrote.

`curl` answered both halves. It is part of Windows 10 since 2018, it carries certificate checking, and it is invoked
with `--proto =https` so a redirect cannot walk the download down to plain http on the way. The app hands over a URL
and gets bytes, and the property it never had — a checked TLS connection — is now the property of a program that has
had one for fifteen years. Where curl is missing, the refusal says to save the file in a browser, which is the same
road with one more pair of hands on it.

The one thing worth adding by hand was the argument list, written as a function so a test can assert that
`--proto =https` is in it. That test is the difference between a property and a comment.

### D-95. The tunnel was tested through Cloudflare, for real, and the test stays
Every previous claim about the tunnel ended with a caveat: the helpers in the tests are shell scripts with a shebang,
so what was proven was the supervisor and the protocol, not the tunnel. `crates/app/tests/tunnel_live.rs` closes that.
It starts the app with a real `cloudflared`, waits for a `*.trycloudflare.com` address, pairs an agent by reading the
code off the app's output, reads a file inside the folder through the public address, and is refused a path outside
it — all of it over the public internet, with `curl` sending signed requests because https is the point.

It is `#[ignore]`d, and both reasons are honest: it needs the internet, and it needs a real helper. The command to run
it is in the file. It was run three times on this machine, against three different addresses, and passed all three
after one flake was fixed (a fresh app folder per run, because a remembered agent makes the pairing room refuse, and
the symptom had been a test that passes once and never again).

**What this closes:** "no real cloudflared was ever in the loop". **What it does not close:** the executable shipped
in the release is still a Windows binary nobody here has run, and the tunnel in this test was Linux.

### Counting
312 tests, 8 crates, no warnings: 311 that run everywhere and one that needs the internet and says so.

---

## Part 27. 1.0.3: it looks for one you already have, and asks before fetching one

12 December 2026. The owner's question was whether the executable carries `cloudflared` inside it, and how it behaves
when the machine has none. The first half was already true — the release zip is two executables, two licences and a
README, 2.3 MB in all — and the second half was where the gap was.

### D-96. Four places, in the order a person would look
The helper is now found in this order, and the line that names it says which of the four it was:

1. the path on the command line, unchecked, and the line says so
2. the path in `settings.json`, if one was ever saved
3. the file this app installed, under its own folder
4. **a `cloudflared` already on your `PATH`** — found on 1.0.3 for the first time

The fourth is the one the owner was asking about, and it is not a convenience. A person who already runs `cloudflared`
should not be made to keep a second copy of forty megabytes, and should not have to wonder which of the two is the one
the app is using. Now the app says: `helper: C:\tools\cloudflared.exe (found on your path, so this app did not install it)`.

A file with the right name in a folder is not a program: on unix the execute bit is checked, and a note called
`cloudflared` is skipped and the search carries on.

### D-97. When there is none at all, the app asks once
If all four come up empty and the app is in the printed mode with a terminal attached, it asks:

```
tunnel: no helper is installed and there is no cloudflared on your path. fetch Cloudflare's release for this
platform now? it is about 55 MB. y or n:
```

A yes fetches it, prints the hash, installs it, records it and starts the tunnel. A no says how to do it later.

Two refusals are built into that sentence. **Nothing is downloaded without a yes**, because a program that fetches
fifty megabytes when it is started has done something nobody agreed to. And **the question is only asked when there is
somebody to answer**: with no terminal, which is what a scheduler or a CI job looks like, the app prints the
instruction and fetches nothing. Both are tested.

The window never asks. A prompt that appears before the first frame, on a terminal the screen has not taken over yet,
is a program that looks hung, so the screen shows the fact on its hint line instead and leaves the decision to the
person who can type `helper add`.

### D-98. The prompt lives behind the same function as `helper add`
`download_and_install` is the one road both take: read the source, hash it, write the attempt to the record, refuse if
a hash was named and did not match, place the file, and hand back what was installed. The offered fetch and
`helper add` differ in who asked, not in what happens, which is the only way two entry points into an installer stay
honest as one.

### Counting
315 tests, one of them opt-in. No warnings. The three new tests are a search that finds a program on the path, a
search that refuses a file of the right name that cannot be executed, and a start with nobody to answer that downloads
nothing.

## Part 28. 1.1.0: it updates from its own release, reports nothing you did not write, and removes itself

12 December 2026. Three things the owner asked for before testing: an update that takes the new executable from the
new release, a way to report a problem that is anonymous, and an uninstall that cleans up after itself without
touching the folders that were opened to agents.

### D-99. The update reads a release, not a manifest, and the difference is said out loud
There was already an `update` command and it worked, and nobody could use it. It wanted a signed manifest and release
builds carry no key, so it refused every input on every machine that had been downloaded from the releases page. That
is an honest refusal pointing at a feature nobody has, which is worse than no feature: it looks like a broken update.

The new road, and now the default one:

1. ask `https://api.github.com/repos/goldggs/Proxtrace/releases/latest` what the newest release is
2. compare its tag against the version in the binary; newer, or nothing to do, and say which
3. download the `proxtrace.exe` attached to that release
4. download the `proxtrace.exe.sha256` beside it and compare, refusing on a mismatch before anything is replaced
5. one question, then `update::swap` — the same function the signed path uses, so the old program is renamed aside and
   removed by the new one on its next start
6. two records on the install chain: what was about to happen, and what happened

The workflow now publishes the bare executable and its hash as assets, so step 3 and step 4 have something to read.
Until 1.1.0 the release held only the zip, and the command says exactly that when it finds a release without them.

`--from` still exists and still refuses without a key. Two roads, two checks, and the output names which one it took:
`checked: the file hashes to what release v1.1.0 publishes beside it` for one, `matching the signed update` for the
other. A hash published in the same release as the file it describes proves the transfer and GitHub's record. It does
not prove who published the release, and the command prints that sentence when it replaces the program, not in a
footnote.

Every release this project makes is a Windows program, because that is the machine the owner uses and the only one
the workflow builds. A Linux or macOS build therefore refuses before it downloads anything: taking a windows
executable over a linux one would not be an update, it would be a replaced binary that cannot run. The sentence says
which platform it is and that the road here is a build from source or a signed manifest.

**Proved against the real release, twice.** On 12 December 2026, from a build deliberately made to look like 1.0.3:
`update --check` read the newest release as v1.1.0, downloaded 1,895,936 bytes, printed
`e455fcab723c9eafa92780c180ae456d750cf5db5fb708a83b8377689c67bdfa`, and said
`checked: the file hashes to what release v1.1.0 publishes beside it`. Then `update --yes` from a copy of the binary
replaced that copy with the release's program — the file on disk is 1,895,936 bytes and hashes to the same value, and
the version it was running is beside it as `proxtrace.old`. The comparison was made against GitHub's own
`proxtrace.exe.sha256` asset, which is the exact thing the command claims to check and nothing more.

### D-100. A report is a file the person sends, and the app has no channel
"Anonymous" cannot mean "the app quietly tells us a little" — a little is a user name and a folder name, given enough
of it. So the shape is: the app writes a file, shows it, and the person sends it or does not.

Kept: version, development-or-release, platform, whether a key is carried, the three settings, whether a helper path is
saved (not which), whether a helper is installed and its size, which tools are approved by name, how many records each
chain holds, and the *kinds* of the last few session records.

Left out, and enforced by tests rather than by intention: user name, machine name, folder name, file name, file
contents, keys, pairing codes, session ids, and command lines, because a command line carries a path more often than
not. The record's `detail` field is where the person's own text and paths live, so a report reads `fs.write` from it
and nothing else. One test writes a record containing `C:\Users\someone\private-taxes\amounts.csv` and a token, and
fails if any of it appears in the report. Another fails if any line of a report holds a path separator at all, apart
from the one constant address the report is sent to.

Where it goes: one URL, `https://github.com/goldggs/Proxtrace/issues/new`, chosen because it needs no server, no
account on our side, and no code that runs anywhere. `--open` hands it to the browser; by default the address is
printed and nothing else happens. The screen has the same thing behind `e` on the settings tab, writing into
`reports/` under the app folder, because a person looking at a broken window should not have to find a terminal first.
The `report` command also refuses to include the text of a failed settings read: that message contains the path.

### D-101. Uninstall deletes its own things and lists them first
`proxtrace uninstall` prints every item with its measured size, says which folders it will not touch, and asks once.
`--yes` skips the question, which is what the installed-apps button needs. It deletes the app folder — settings,
record, journal, helper, pins, approvals, per-folder policies — and then the program.

The workspace rule is structural, not a promise: the app stores a *path* to each opened folder in `workspaces/`, and a
test copies a workspace, uninstalls, and compares the file byte for byte afterwards. Deleting a policy is not deleting
the folder the policy was about.

Two details that only a real run finds. The program may live inside the folder it is deleting — that is what a zip
unpacked into one place looks like — and the first version failed with "could not be deleted" after the folder removal
had already taken the program with it; the test caught it, and it is now a success rather than an error. On Windows a
running program cannot delete its own file and a folder holding a locked file cannot be deleted either, so the
executable is moved out first — to the temp folder if it lives inside the app folder, beside itself if it does not —
and a detached `cmd /c timeout & del` finishes the job after the process exits. This has been read, not run: this
machine cannot run a Windows binary, and D-88 still stands.

`register` is separate and never automatic. It writes `HKCU\...\Uninstall\Proxtrace` through nine `reg.exe`
invocations, each an argument list rather than a shell string, including `UninstallString` and
`QuietUninstallString`. Nothing is written into the system until a person types the command, because a program that
adds itself to the installed-apps list on first run is exactly the behaviour this project exists to be the opposite
of.

### Counting
336 tests, one of them opt-in. No warnings. The new ones: six for reading a release document, a rate-limit answer, a
hash as `sha256sum` writes it, and two known sha256 values; four that serve a release from loopback and watch a file
arrive and match, arrive and not match, be named by a person and match or not, and be absent altogether; five for the
report (the promise, a record that must not leak, a report with no path in it, the person's own words surviving, and no
machine or account name); five run as the program, for writing a report, a flag it does not take, an uninstall answered
no, an uninstall answered yes with a workspace to compare, and `register` on a platform with no such list; two for the
installed-apps entry — every argument list complete, and what uninstall would delete measured rather than guessed.

## Part 29. 1.1.1: a double-click leaves a message instead of a flash

12 December 2026, and the report was one sentence long: "weird double clicking just flashes it."

### D-102. The program says what it is, and then waits for the person who is still reading
The behaviour was correct and useless. With no arguments the program printed the usage and exited with 0, which is
the right answer for a command and the wrong experience for somebody who just clicked an icon: a console program's
window closes the instant it exits, so 400 lines of usage flashed past in one frame.

Two changes, and the second is the one that matters:

1. With no arguments the first thing printed is now what the program is and what it needs — a folder, and the shortest
   command that names one — before the usage rather than instead of it.
2. If a terminal is attached, it prints `press enter to close this window.` and reads one line before exiting.

The condition is `stdin.is_terminal()`, which separates the two audiences exactly: a person clicking, typing, or
running it from a shell that has a keyboard has a terminal, and a script, a scheduled task or a pipe does not. Nothing
that has work to do is ever held open, and no other command changed: `--help`, `serve`, `update` and the rest exit when
they are done.

Two tests, and one of them had to borrow a terminal. The first runs the program with no arguments and its input
closed and asserts the usage arrives and `press enter` does not, which is the script case. The second makes a real
terminal with `script -qec`, sends one newline, and asserts the prompt appeared and the program then left by itself —
and if `script(1)` is not installed it says so and stops, rather than failing for a reason that is not about this
program.

### Counting
338 tests, one of them opt-in. No warnings.

## Part 30. 1.2.0: the way in is the window, not the command line

12 December 2026. The owner's objection was short and correct: this is a TUI program, users hate typing, so why is a
person who is not a developer being asked to type a path. Keeping the commands, but making the program something you
open.

### D-103. Double-clicking gives a list of folders, not a help screen
The first answer to the flash was to hold the usage on screen until the enter key. The owner asked for something
better and it is: the program now opens a window. `create a new folder` first, then every folder this machine has
opened, newest first, with the one that was open last already under the cursor. Enter opens it, `n` makes a new one
from a typed name, `x` takes a folder off the list, `q` quits.

Three things make that the main road rather than a nicety:

- **It comes back.** When a session ends the list is drawn again, so changing folder is a keypress and not a restart.
- **A folder on the command line joins the list**, so `proxtrace --workspace C:\x` typed once makes `C:\x` appear in
  the window next time. One file, one list, two roads that cannot disagree.
- **The window ends in the same call the command line makes** — `open_command(&["--workspace", folder])`. It is not a
  second way to open a session; it is the part that knows which folder you meant.

The screen crate grew a `Panel` trait for this: a trait that can draw a `Frame` and take a `Key`. The session loop is
now an adapter over `run_panel`, so the terminal guard, the raw mode, the alternate screen and the one-frame-per-tick
discipline exist once and are shared by both screens. No behaviour changed for a session; the refactor is 60 lines and
the existing screen tests passed without an edit.

### D-104. A name box may never write outside the folder it shows
`create a new folder` takes a name, and the folder is made inside `Documents/Proxtrace` — the destination is printed
above the box, so what is about to happen is on screen before it happens. A name containing `/`, `\\`, `.` or `..` is
refused with a sentence rather than sanitised, because a box labelled "name" that quietly turns `..\windows` into
somewhere else is a box that lies. A name that already exists asks instead of merging into it: enter then opens the
folder that is there, escape goes back.

A folder that is gone from the disk stays on the list, drawn in the warning colour, and pressing enter on it opens
nothing and says why. Deleting it from the list is a separate key. A folder on a drive that is not plugged in has not
been deleted, and a list nobody can trust is worse than a list with a stale entry in it.

`x` takes a folder off the list and touches nothing else — the folder itself is not deleted, moved or read. The test
asserts the directory still exists after the key.

### D-105. With no terminal there is no window, and no waiting
`stdin.is_terminal()` decides. A double-click, a shell and a terminal emulator have a terminal; a pipe, a scheduled
task and a CI job do not. The second kind gets the shortest command, the usage and an exit — the 1.1.1 "press enter"
wait is gone, because the window replaced it and there is nothing left for it to hold open.

`opened.json` is the app's own small file: a list of paths, how many times each was opened and when it was last
opened. It is read leniently — a hand-edited or truncated file starts an empty list rather than refusing to start, and
duplicate entries collapse to the newest. It holds no secrets, so it is also the safest possible place for the one
piece of state this screen needs.

### Counting
350 tests, one of them opt-in. No warnings. The new ones: twelve on the launcher (an empty list, the last folder
selected, a folder that is gone, a choice, making a folder from a name, a path in the name refused, a name that is
taken, escape and q, taking a folder off the list, a hand-edited list, opening a folder twice counting up rather than starting over, and every size from 64x14 to 200x60 drawn to
the exact width), plus the run-as-a-program test that gives the program a real terminal with `script(1)` and asserts
the list of folders appears.

## Part 31. 1.3.0: the program was not usable, and it said so in three ways

12 December 2026. The owner ran it and reported three things in one line: no way to install cloudflared, none of the
tools, and no hint that custom tools existed. All three were true, and each was a different kind of failure.

### D-106. The helper is fetched from the window, because without one there is no product
The tunnel helper was reachable two ways: `proxtrace helper add`, and a yes/no prompt in the printed mode. Both are
terminal roads, and 1.2.0 made the window the way in — so a person who double-clicked could pick a folder, open a
session, and only then discover there was no tunnel and no way to get one without going back to a console.

Now `h` fetches it: on the folder list, and on the settings tab during a session. The download runs on a thread and the
window polls a channel, so the screen keeps drawing instead of looking hung for a minute; the status line names the
source while it is reading and the size and hash when it lands, and the record gets the same `helper.install.asked`
entry the command writes. Nothing about the road changed: Cloudflare's own release, over https through `curl`, hashed,
placed where this app keeps its helper, and the hash recorded so it can be compared against anything Cloudflare
publishes.

Proved on this machine through a pseudo terminal: `h`, 40,420,102 bytes, blake3 `5edbb567248b…`, and a status line that
says the window can reach the outside now.

### D-107. Ten tools that exist, and the honest list of the ones that do not
The specification's §8.1 lists twenty-five endpoints. Seven existed. The gap was invisible from the outside until an
agent tried one, and it was invisible from the inside because nothing compared the table to the router.

Added: `fs.stat`, `fs.edit`, `fs.mkdir`, `fs.delete`, `sys.info`, and `GET /px1/self`. With what was already there
that is ten tools, and the window now draws them.

`fs.edit` is the one the brief asked for by name — a surgical edit that is not a shell. It takes the text to find, the
text to put there, and optionally how many places it expects. It refuses both ways: text that is not there changes
nothing, and text that appears twice when one was asked for changes nothing and says `appears 2 times`. The refusal is
a 409 with `px1.fs.no_single_match`, which is the difference between an agent that fixes itself and one that guesses.

`fs.delete` journals the bytes before removing the file, so `undo` puts it back, and the test walks exactly that: delete,
gone from the disk, undo, the bytes are the same again.

`GET /px1/self` answers "what can I do here" — session, state, budget left, every capability's decision, and the
catalogue — from `crates/core/src/caps.rs`, which is also what the Tools tab draws. One list, so the screen and the
wire cannot drift.

The spec's table is now the wire as it exists, with the unbuilt half named at the end of the section instead of
pretended. A catalogue that lists a thing the server 404s is worse than a short catalogue.

### D-108. Custom tools: a folder, a description and an approval
The brief wanted custom tools in any language, described by a manifest. The manifest exists and is what a running tool
says about itself; what was missing was anywhere to put one.

`%APPDATA%\Proxtrace\tools\` is that place. A program there is **found** — the window starts it once, briefly, reads
what it calls itself and what it does, and shows it. It is **not started for a session** until a person approves that
exact file by its hash: `a` on the Tools tab, `x` to take the approval away, `r` to read the folder again.

Three details are the whole safety story, and each has a test:

- **discovery is not permission.** A program in the folder that nobody approved does not run, and the test asserts the
  list of programs a session would start is empty.
- **a rebuilt tool is a different program.** The hash changes, the row says *changed since approval*, and the session
  starts nothing. An approval that survived an edit would be an approval of a name, not of a file.
- **approved programs start with every session, with no flags.** That is what makes a double-clicked program have
  tools: the folder is the list. `tool: … (from the tools folder)` is printed in the printed mode so it is never a
  surprise what a session brought up.

A file that will not describe itself is shown as **not a tool** rather than offered for approval, because an approval
button for something that cannot answer a call is a button that does nothing.

The YAML manifest the brief imagined is not built. A tool that describes itself over the existing protocol needs no
parser in this program, works in any language, and cannot drift from what the tool actually does.

### D-109. What the raw notes asked for that is still not here
The owner asked for the notes to be checked against the build, so:

- **`.harnessignore`** — deliberately not built, and R-14 says why: a guard the agent can edit is not a guard. The
  ignore list is policy, kept in the app's folder, and the window's Policy tab edits it.
- **`.harnessallow`** — same answer, same entry.
- **notifications and do-not-disturb** — not built. The pairing code is drawn in the window and the window is what a
  person is looking at, so the one event that has to reach them does. A notification tier system is still a design
  question, not an oversight, and D-52 is where it lives.
- **privacy mode censoring user names and paths** — built, as `privacy: redacted` on the settings tab: the record is
  written with paths and secrets replaced, and the chain still verifies.
- **a wider tool surface (process, clipboard, registry, network, screen, shell)** — not built. Named in §8.1 so nobody
  has to guess.

### Counting
373 tests, one of them opt-in. No warnings. New this release: six on the wire for `stat`, `mkdir`, `edit` (both
refusals), `delete` with a real journal and an undo, `delete` needing the delete capability, `self` and `sys.info`; six
on the tools folder (found but not started, rebuilt, gone, approval removed, notes ignored, and three catalogue
invariants that fail if the list names something the server does not answer); two on the window's helper line; two run
as the program for the `tools` command; and the living test now presses `4` and checks the built-in tools are on
screen.

---

# Part 32 — the rest of the raw notes (1.4.0)

The owner's ask was one line: *build the rest of the raw notes now.* Part 31 ended with a list of what the notes asked
for and the build did not do, and three of those items were marked "deliberately not built". This part is what happened
when each of them was revisited, plus the two the notes asked for by name and one more tool.

### D-110. Censoring the person out of the record (closes D-109, first bullet)

The note was `C:/Users/user123` → `C:/Users/<censored>`, with "it covers more than that" after it. It is now a second
pass in `sink::redact`, ahead of the credential pass, and it does three things rather than one:

- path segments after `\Users\`, `/Users/` and `/home/` become `<user>`, so the path keeps its shape;
- the account name and the machine name (`USERNAME`/`USER`, `COMPUTERNAME`/`HOSTNAME`) become `<user>` **as whole
  words only**, so a machine called `toolbox` does not turn `box` into `<user>`;
- nothing else changes: a value that looked like a secret was already replaced, and no key was ever written down.

Two things this cost, written down because both were found by tests rather than by thinking. The order matters — names
before places — because replacing the place first swallows the rest of the path into `<user>`. And the pass must run
**once**: an earlier version had it called twice and the second pass rewrote `<user>` into `<<user>>`. Both have tests
with exact-equality assertions rather than `contains`, for the same reason: `contains` cannot tell a redaction from a
redaction of a redaction.

### D-111. `.harnessignore` is built, and it can only subtract (reverses D-109, second bullet)

R-14 said a guard the agent can edit is not a guard, and that is still true. It was read as an argument against the
file; it is really an argument about what the file is allowed to mean.

So `.harnessignore` exists, beside the folder's policy, and its only power is to hide more:

- a pattern hides exactly what a pattern in the policy hides, and the two lists are merged, never substituted — the file
  cannot un-hide what a person kept out;
- a negation (`!pattern`) is refused and reported, because re-including is the escalation;
- unreadable lines are reported rather than silently dropped, and a file that is a folder or cannot be read lends
  nothing and says so;
- it is applied in the jail, so it holds for reads, lists, search and tool path arguments at once, rather than only for
  the search tool;
- the Policy tab shows how many patterns came from the file.

There is still no `.harnessallow`, and now for a smaller reason: a file that can only take things away is safe to read
from the workspace, and a file that can grant things is not. Granting is D-112.

### D-112. Lending a folder is a person's act, not a file's (closes D-109, third bullet)

The notes wanted an allow-list. It is built, and the design is where the whole question is:

- **the list is in the app's folder**, in the folder's own `policy.json`, and is edited by `proxtrace lend`/`unlend` and
  shown on the Policy tab. Nothing in the workspace can add an entry, ever.
- **a lent folder has a name**, `@paperwork`, with the rest of the path after it. A leading `@` names a lent folder and
  nothing else; an `@` anywhere else is an ordinary character in an ordinary name. The alternative — absolute paths in
  the paths an agent types — would have made every existing lexical check do double duty.
- **it is read only, structurally.** The kernel refuses a write, edit, mkdir, delete or undo into a lent path with
  `px1.jail.lent_read_only` before the policy is even consulted. A tool's path arguments are refused the same way,
  because a tool is a program this app did not write.
- **using one is a capability of its own.** `lend` is a row on the Policy tab and is off by default, so lending a folder
  and letting an agent look in it are two decisions.
- **the folder line still applies.** `..` climbs nowhere, a drive letter is refused, two separators after the name are a
  rooted path in disguise, and the real-path check accepts a resolved path only inside the workspace or a lent folder.
- **a folder inside the workspace cannot be lent.** It is already open, with the person's ignore list on it; a second
  way in that is read-only but *not* ignored is one way in too many.

Every one of those has a test — nine in the jail, four in the kernel, one through the command line — and the kernel ones
assert that a write into the workspace in the same session still succeeds, so a refusal can never be a policy failure in
disguise.

### D-113. Two keys, and a change of key is a person's decision (supersedes D-89's last line)

D-89 said there is no release key and that was the decision. It is still true of the shipped binary — `RELEASE_KEY` is
`None` outside a debug build — but the machinery that makes a key *worth* having is now here, and it is two keys:

- the **release key** signs a manifest;
- the **root key** would sign a new release key.

They are separate because one key that can both sign releases and bless its successor is one key: a stolen build machine
could mint its own replacement and then sign anything. `root_key()` is `None` in both builds today; the type exists so
the split cannot be quietly undone.

Key continuity, which the notes called the highest value forty lines in the updater, is in `crates/app/src/keys.rs`:

- the fingerprint of the key that signed the last accepted update is pinned in the app's folder, not the workspace;
- a manifest signed by any other key is refused **before the version is compared**, with both fingerprints in one
  sentence and one command to go on;
- `proxtrace key` prints the release key, the root key, the pin, and every fingerprint this machine has ever accepted;
- `proxtrace key trust FINGERPRINT --yes` is the only way through, it needs the fingerprint typed, and it writes a
  `update.key.trusted` line to the record;
- a pin file that was edited by hand reads as nothing rather than as a crash, because forgetting is a state the app can
  say out loud and a panic is not.

The honest gap: with no root key there is no signed rotation, so the person typing the fingerprint is the only check.
When a root key exists, the same file grows one field and the person's confirmation becomes the second of two required
signatures rather than the only one. That is written in the module, in the spec (§8.2c) and here, because a gap that is
only in the code is a gap that becomes a surprise.

### D-114. One sound, for the one event that deserves it

An agent asking to pair is the only moment where nothing else can happen until a human answers, so it is the only moment
that makes a sound. `MessageBeep(MB_ICONWARNING)` — not the default bell, which is the same sound as an error dialog and
therefore a sound people learn to ignore.

Whether to make it is `GetLastInputInfo`, which says how long since the last keyboard or mouse input **anywhere on the
machine**. A person reading in another window gets told; a person typing into this one does not get beeped at. On a
system that will not answer (a service, a headless session) nothing is played: an unknown has never been a reason to
make a noise. The window also writes down what happened, so somebody who cannot hear it can still see it.

`LASTINPUTINFO.cbSize` has to be set before the call or the answer is the tick of the boot, which would read as "nobody
has touched this machine in three days" and beep at somebody sitting right there. That is the kind of detail that is
obvious in hindsight and invisible in a diff, so it is a comment in the code and a line here.

D-52's tiers — which events, per-event choice, do-not-disturb — remain unbuilt. This is one sound, and the shortest
version of the thing the notes asked for that is not a notification centre.

### D-115. `fs.search`, because every agent greps

The notes said agents should not reach for PowerShell for simple things and listed what to ship instead: search the
workspace, search a file, search a directory, surgical edit. `fs.edit` was the last one; this release adds `fs.search`,
which covers the first three.

It is a tool rather than a helper because that is what keeps it honest: it walks the folder through the same folder line
as every read, so the ignore list and the lent folders apply with no second implementation of either, and it reads each
file through the guarded handle rather than by path. Binary files (a zero byte) and files over 1 MiB are skipped. A
needle of nothing but spaces is refused with `px1.search.empty`, because matching the empty string returns the folder.

Its limits are in the answer rather than hidden: 400 files, 100 hits, 24 folders deep, and `stopped_early` says whether
the search ran out of room or out of matches. An agent that needs the rest asks a narrower question.

### Counting

414 tests, one of them opt-in. No warnings, `-D warnings` on every build. New this release: seven on redaction (two of
them the order and the double-pass traps), six on the folder's ignore file (one of which deletes the file and watches the
path come back), nine on lending in the jail, four in the kernel, two flags of `lend`/`unlend` and a policy round trip
through the program, five on the key pin, four on the sound, and six on search — three in the kernel's shape, three over
the wire, one of which puts the same words in a kept-out file and asserts only one comes back.

---

# Part 33 — the tool surface, and the rows that were not reaching the kernel (1.5.0)

The owner asked for the rest of the unbuilt list while they tested 1.4.0. What follows is what was built, one bug that
was found on the way, and — this is the part that is a decision rather than a schedule — what was left out on purpose.

### D-116. The `lend` row was saved and then dropped, and every enforced row now has a test

Found while adding the next policy row, and it was a real hole: `WorkspacePolicy::to_kernel` maps only the capabilities
in `settings::ENFORCED`, and that list carried read, write and delete. So `lend` was a row on the Policy tab from the
day lending shipped, it was written to `policy.json` when a person turned it on, and it was dropped on the way to the
kernel: a lent folder stayed unreadable no matter how many times the row was switched on. The kernel tests set the
policy directly, so they were green throughout.

Two things came out of it. `lend` is in the list, so the tab shows it at all (it was not even drawn before — the tab
iterates `ENFORCED`). And there is now a test that walks `ENFORCED` and asserts each row reaches the kernel and can be
turned off again, because the failure mode here is silence: a policy row that does nothing looks exactly like a policy
row that works.

The lesson worth keeping: a capability that is only tested at the layer that *enforces* it is not tested. The wiring
between the file, the screen and the kernel needs its own test, and this is where it lives.

### D-117. `fs.move`, and a journal entry that is a move rather than a copy

Renaming is one of the three things an agent does constantly, and doing it through `fs.read` + `fs.write` + `fs.delete`
is three acts, three journal entries, and a window in which the file exists twice or not at all.

`fs.move` refuses a destination that exists (`px1.fs.exists`), writes the new name first and removes the old one second,
so a crash in between leaves two copies — which a person can see and sort out — rather than none.

The journal grew `Previous::Moved { from, size, hash }` and `Restore::Move`. The alternative considered and rejected was
two ordinary captures, one for each name: it needs no schema change, and it means undoing a rename is two presses and,
if a person stops after the first, a file that is in neither place. One move has to be one undo.

The bytes are not copied into the journal. They are one name away, and a rename that costs as much disk as a copy is a
rename nobody keeps. Undo therefore reads the file where the move left it and checks it against the recorded hash before
putting it back: a file somebody edited in between is refused (`px1.journal.*`) rather than moved back as if unchanged.
A person pressing undo wants the truth, not the old name at any price.

Both lending rules apply twice here, because a move is two paths: `@paperwork/x` can be read and can never be the source
or destination of a rename, and there is a test for each direction.

### D-118. `env.get`: a list of twelve, three refusals, and no value in the record

The honest problem: an agent that cannot see where the temporary folder is writes to `C:\Windows\Temp`, and an agent
that can read every variable can read somebody's `GITHUB_TOKEN` and put it in a commit. Both true at once, so this is an
allow list and not a filter.

The refusals happen in a fixed order and each has its own code:

1. the name says it is a secret (`token`, `password`, `auth`, `key`, …) → `px1.env.secret_name`, *before* the list is
   consulted, so a name that crept onto the list is still refused;
2. the name is not on the list → `px1.env.not_allowed`, and the refusal names the twelve;
3. the name is allowed and this machine does not have it → `px1.env.not_set`, because empty and absent are different
   answers and an agent writing into an empty path is a bug that reports itself as a typo.

`env` is its own policy row, off by default. Opening a folder says nothing about the machine, and the two decisions are
not the same decision.

The value never reaches the record: the audit line carries the name, the outcome and the number of bytes. A log that
says `PATH` is a log nobody has a reason to fear.

Deliberately not on the list: `USERPROFILE`, `APPDATA`, `LOCALAPPDATA` (every value carries a person's name) and
anything about proxies (one way to learn where an organisation's network goes).

### D-119. What is still not built, and why it is a decision

Five capabilities in the policy have no tool behind them, and this release does not add one. That is a judgement about
the product rather than a shortage of time, so it is written down here instead of being left as a to-do:

- **`exec.pwsh` / `exec.cmd` and any way to start a program.** A shell is the thing this program exists to make
  unnecessary, and shipping one — even under a capability — would make every other guard optional. The way a program
  runs here is the tools folder: a program a person approved by hash, speaking one small protocol, under a deadline and
  a job object. If running arbitrary commands is wanted later, the shape to build is a spawn that takes *an approved
  program and an argv array*, never a string.
- **`proc.list` / `proc.kill`.** Without a spawn there are no children to list or kill, so the tools would either be
  empty (the app's own helper) or would show a person's other programs to an agent, which is the person's business and
  not the agent's. They come with the spawn above, or not at all.
- **`clip.read` / `clip.write`.** The clipboard is where a password goes for thirty seconds while somebody pastes it.
  An agent that can read it can read that; an agent that can write it can replace what a person is about to paste. The
  cost of not having it is an agent that cannot move text, which is a smaller cost.
- **`net.dial`.** The tunnel already carries the agent's own traffic, and a second way out of the machine is the classic
  exfiltration path: read a file, post it somewhere. Denying it by default is not enough when a person can be talked
  into turning it on; not having it is.
- **`screen.capture` and `reg.read` / `reg.write`.** A screenshot is whatever else is on the screen, which is never only
  the window somebody meant. The registry is where Windows keeps settings that break a machine and where a program can
  re-arm itself after being removed. Neither has a use that is worth what it costs.
- **`fs.watch`, the real one.** `ReadDirectoryChangesW`, live events, a thread and a queue: the honest version is a
  different shape of program (a stream, not a request), and the dishonest version — polling on every call and calling
  it a watcher — would be a tool that silently misses changes. Named in §8.1 so nobody assumes it exists.
- **D-52's notification tiers** are still one sound for one event, and that remains deliberate.

If any of these is wanted anyway, the answer is a decision in this file first and then the code, in that order — because
the reason each one is out is a reason that would have to be answered, not a switch that was left off.

### Counting

429 tests, one of them opt-in. No warnings, `-D warnings` on every build. New this release: the enforced-row test in
`settings`, four in `env` (the list, the list's refusal, the secret name, and one that fails if a name on the list could
ever be a secret), five on the kernel side (env allowed, env denied, the three refusals, and a move into and out of a
lent folder in both directions), one on the journal's move entry read back by a fresh journal, four on the real
filesystem (rename, refusal on an existing destination, one undo, and an undo refused after the file changed), and five
over the wire (`env.get`, the two env refusals, the env row being off by default, and a move plus a second move onto the
same name).

# Part 34 — the ceiling that was only a default, and three things a person could see (1.6.0)

Work started on 1.5.0's own CI log rather than on a feature: the build was red, and the failure was not the docs change
that had just been pushed.

### D-120. A helper that printed its address and died had its address thrown away

`spawn::tests::a_real_child_is_read_and_then_reported_dead` failed on the Linux runner with *the address never arrived
over the pipe*, having passed locally ten times. It was not flaky in the sense of being wrong about the code; it was
the code being wrong about the order of two events.

`Supervisor::poll` drained every line it could see, then asked whether the child had exited, and on yes set
`handle = None`. The child in the test was `/bin/sh -c "echo … >&2; exit 3"`: it writes and exits in the same breath.
The reader thread pushes the line into a channel; the parent's `try_wait` can see the exit a microsecond before that
push lands. When it does, the handle is dropped and the line goes with it. On an idle machine the push always wins; on
a runner that is compiling something else, sometimes not.

The fix is in `ProcessChild`, not in the supervisor: `exited()` now holds what `try_wait` said and only reports the exit
once the line channel says `Disconnected`, which is the reader threads being gone and therefore every line having been
handed over. A child that prints nothing but exits still reports at once, because the channel is disconnected from the
start. `an_address_printed_by_a_child_that_dies_at_once_is_still_read` runs the whole thing twenty five times and would
have caught the old version, which is the point of writing it down: the test that failed was the only one watching, and
it was watching for the wrong reason at the wrong moment.

This also fixes a real session, not just a test. A helper that answers with a URL and exits is exactly what a
mis-configured tunnel does, and the window used to show nothing and say the tunnel had died — true, and useless.

### D-121. Limits were a type with no ceiling

Every spawn site in the program passed `JobLimits::default()`. The type validates, plans, and produces the
`JOBOBJECT_EXTENDED_LIMIT_INFORMATION` that Windows is told about — and nothing anywhere set a number other than `None`
into it, so the only limits in force were the ten second app-side timer and kill-on-close. The numbers existed on paper
and the doc-comments described a program this was not.

The decision, taken with the owner: **the limits belong to the machine**, one set, in `settings.json` — 1024 MiB a
process, 2048 MiB for the job, 50% of the processor, 32 processes, 30 seconds a call. This is the number the owner
picked for the ceiling and the reasoning stands on its own: a gibibyte is more than any tool here has needed and less
than a browser tab; two for the job because a session is a tool, its workers and a helper; half the processor so the
window still answers; thirty two processes for the same reason; thirty seconds because it is three times the longest
call any built-in tool makes. The last one is the app's rather than the system's, because a job object has no wall
clock limit — there is no field for it, and pretending otherwise would be a limit that does not exist.

Applied at all five spawn sites (describe, approve, session tools, `proxtrace tool`, the tunnel helper) and shown in
one line on the Tools tab. `Limits` lives in `settings`, converts in one function, and refuses a total below the per
process ceiling at the moment the file is read rather than at the moment it matters. An import that would widen a
limit is reported as less safe; a tightening is applied silently, because a tightening is never the surprising
direction.

`a_child_that_allocates_without_end_is_stopped_by_the_ceiling` runs on the Windows builder only, because that is the
only place a job object exists: it starts PowerShell allocating eight megabytes at a time under a sixty four megabyte
ceiling and fails if the child is still alive after twenty seconds. That test is the difference between a limit and a
number in a file.

### D-122. The bottom line was a hint that never went away

The line under the rule holds the keys: `1-5 Tabs   Up Down move   U take back the last write   Q quit`. When
something happened it was replaced by a sentence about what happened, and the replacement was forever. A person who
read one hint had to remember the keys.

A hint is a moment, not a mode. It now ages out over sixty ticks — six seconds at the driver's hundred milliseconds —
and the keys return. Both screens use one `HintBox` in the screen crate, so the folder list and the session behave the
same way, and `the_same_sentence_twice_is_one_event` covers the obvious trap: a screen that repaints every tick must
not keep a hint alive by saying it again.

### D-123. Capitalised labels, unchanged names

Labels are read by people; identifiers are read by the wire, the audit record and the script somebody wrote. So
capitalisation happens at the display boundary, in the screen crate's `capitalised()`, over policy row names and
decisions, tool states, capability columns and the state chip. `Read`, `Allowed`, `Ready`, `Built in`, `Admitted`.
What did not change: the strings the command line prints (`proxtrace tools` still says `built in`, because it is output
for a script as much as for a person), the capability names in the policy file, the state names on the wire, and the
error codes. The folder list and its prompts are capitalised at the source, because that screen has no other consumer:
`Create a new folder`, `Which folder should the agent work in?`, `Up Down choose   Enter open …`.

### D-124. `\\?\` off the screen, and nowhere else

`canonicalize` on Windows answers with the verbatim form, so every path the window showed began `\\?\C:\`. The owner
asked whether `C:\` would be cleaner, and it is: the prefix is four characters of punctuation that mean "do not
interpret this", which is a fact about the syscall rather than about the folder.

Taken off at the display boundary only — header, settings row, folder list, first-run line — through `paths::shown`,
which is the platform crate's `strip_verbatim`, the same function already used for comparisons. It is deliberately
*not* taken off the string the policy is keyed by or the jail is built from. Those are `canonicalize`'s answer, and an
earlier version's policy files are keyed the same way: changing the key would orphan every saved policy and quietly
re-create a default one, which for a tightened policy is a loosening. The rule, written down so the next person does
not have to rediscover it: **keys are exact, screens are readable.**

### D-125. A call's deadline comes from the tool, up to a ceiling

Decision 10 of the twelve was "make it realistic", which was read as: `timeout_ms` in the manifest, ten seconds by
default, sixty at most. Above sixty it is brought down rather than refused — a manifest asking for an hour is usually a
guess about a slow machine, and a tool that would otherwise work should not be taken off the list — and zero is refused,
because a call with no time at all is not a call. `proxtrace tool --call` takes the manifest's deadline and clamps
`--timeout` to the same sixty.

### D-126. One switch for the sound

Decision 9 was one `sound on|off`, with the D-52 tiers deferred. That is what it is: `sound` on the machine, on by
default, `s` on the settings tab, `--sound on|off` on the command line, and when it is off the pairing line says the
sound is off rather than claiming one was made. Turning it *on* during an import is listed as less safe, because a
sound is an interruption and an interruption is something a person opted out of.

### Counting

446 tests, one of them opt-in. No warnings, `-D warnings` on every build. New this release: one on the tunnel race
(twenty five rounds of print-and-die), four on hints (`HintBox`), six on limits in `settings` (the defaults, the
sentence, a narrowing file, three refusals, a widening import, an export round trip), one on the sound switch, one on
the Tools tab line, three on `timeout_ms` (default, asked-for, ceiling and zero), one on `shown`, and one Windows-only
test that a child allocating past the ceiling is ended by the job. The three tests whose text asserted a lowercase
label — `create a new folder`, `privacy`, `q quit`, `built in`, `admitted` — were updated rather than the labels, which
is the right direction for a change a person asked for.

## Part 35 — being the agent, and finding the field that was missing (after 1.6.0)

The owner asked whether an agent outside this project could be let into a session. The only honest way to answer was to
write one and try: `agent/px_agent.py` holds an Ed25519 key, signs `px1sig-v1` requests, and speaks nothing but the
endpoints in the spec. Against a session started with `proxtrace serve`, it paired, was admitted, read, listed, wrote,
took its own write back, and was refused `px1.jail.parent_escape` when it tried `../../etc/passwd`. The wire is the
wire, which is what the test suite has been saying all along — from the inside.

### D-127. The admission never told the agent the session id it has to sign with

Found in the first minute of being an agent, and it is a hole rather than a nicety. Every request after pairing is
signed over `…\nSESSION`, and `authenticate` compares that against the session's own id — but the id was only ever
printed to a terminal (`session: ses_…` in `serve`), never shown in the window, and never returned to the agent. So an
agent could complete the handshake and then have no string to sign with: a real agent could pair against a window and
be stuck, and nobody would see why.

It broke the spec as written, too: §5.4's pair status response has carried `session_id` since the first draft. The
build stopped one field short.

`POST /px1/pair/prove` now answers `{"state":"admitted","name":…,"session":…}`. It is safe because the code is
redeemed against the candidate key (`candidate_public`), so the answer only ever reaches the key that asked; and the
session id is not a secret — §6.5 binds it to the tunnel address as a staleness control, not as a password. The test in
`app.rs` asserts the admission carries the id *and* that it is the same one the session is using, because a field that
is present but wrong would be worse than one that is absent.

### Counting, so far

446 tests still, plus the assertion above rather than a new test. The client is not part of the build: it lives in
`agent/` as a tool for testing the wire from the outside, and it is the only thing in this repository that is not
Rust.

# Part 36 — the window catches up with the command line (1.7.0)

The owner's list, in their words: port everything that is missing in the TUI from the commands; make the ignored and
allowed lists editable in the workspace policy, with read and write per path and a folder covering everything inside
it; and copy the hand-over prompt automatically when a session starts, using the reconnect wording where that is what
it is. Then: "anything we haven't discussed, import it in the main tui."

### D-128. The session id was a fact only a terminal could tell you

Found by being an agent rather than by reading the code (Part 35). The admission now returns the session id, and the
window shows it: `Session ses_…` on the Session tab, and while somebody is asking, one block with the address, the code
and the session id together, because those three are what a person hands over. It is the one fact an agent cannot
derive — `boot_nonce` is secret by design (§6.5) — so a window that did not show it could only be used by an agent that
had also been given a terminal.

### D-129. The note is copied; the code is not

The owner asked for the prompt to be copied automatically so they only paste. It is, and the note comes in two
varieties: a new session, and a reconnect for a folder that has admitted an agent before, where the sentence that
matters is that the address and the session id are new and the old signature is refused.

The pairing code stays out of it, and this is the one place I did not simply do what was asked, so the reasoning is
written down. A note carrying the code can be forwarded whole without anybody reading anything, which turns the human
act of admission into a clipboard. The code is twelve characters and single use; it is on the screen next to the
address in the same block. If the owner would rather have it in the note, it is one line in `handoff.rs` — but the
admission gesture should be a person's, and this is what keeps it one.

`proxtrace_platform::clipboard::set_text` is Windows only and reports `false` elsewhere. The window says which happened
rather than assuming. Writing the clipboard from the app is not the same thing as `clip.write` for an agent: the
caller here is the person's own window, on one event, with one fixed string that is on the screen to be read first.

### D-130. A grant is a path, and the most specific one wins

`allow` is the folder-wide switch and stays that. `grants` is new: a path and a read flag and a write flag, covering
everything under it. **The most specific grant wins, and where none covers a path the folder-wide rows decide.** That
one rule is what makes both directions work — a folder with writing off can have one folder opened, and a folder with
writing on can have one folder made read-only — and it was chosen over the two alternatives deliberately:

- *Grants only ever add.* Simpler, and then "make this folder read-only" cannot be expressed at all, which is half of
  what the owner asked for.
- *Deny wins per path.* Then every grant needs a matching deny to be useful, and a policy becomes two lists that have
  to agree.

Deleting follows writing, because a file somebody may not write is not one they may erase and a second flag would be a
second way to say the same thing and get it wrong. Paths are normalised before they are compared, and a path that
climbs out with `..` matches no grant at all — the jail refuses it a moment later, and both answers are taken after the
jail has said what the path is, so they cannot disagree about the same spelling.

### D-131. The Policy tab is one list under one cursor

The rows, the paths and the kept-out patterns are edited by the same keys in the same place: `R`/`W` on a path, `G` to
add one, `I` to keep a pattern out, `X` to take the row away, `r`/`w` for the folder-wide rows, and a line being typed
owns every key until it is committed or abandoned. Each change is saved *and* applied in one place, because the bug this
release is a sequel to (D-116) was a row that was saved and then dropped on the way to the kernel.

A grant on a path that does not exist is refused rather than stored: it would read as protection that is protecting
nothing. The command line has the same rule.

### D-132. The rest of the command line, in the window

`K` accepts a release key by fingerprint (the typing is the confirmation, and it is the only act in the program that can
turn a newer version into somebody else's program), `X` exports settings and this folder's policy to the app's own
folder, `I` imports through the same rules — unknown key refuses the whole file, and an import that would widen anything
is reported as less safe — `R` registers the program, `U` uninstalls after the word has been typed. `F` forgets the
agent, which existed already.

The footer now lists the keys that do something on the tab in front of you, because the previous guide listed the same
four keys on all five tabs and was therefore read on none of them.

What is deliberately *not* ported: `proxtrace serve` (it is the window, printed), `--call` for running a tool by hand
(the Tools tab already starts one to describe it, and a by-hand call is a developer's tool rather than a person's), and
the helper pin check, which still speaks only on the command line. Each of those is named here so nobody assumes the
port is complete in the sense of exhaustive.

### Counting

463 tests, one of them opt-in. No warnings, `-D warnings` on every build. New this release: eight on path grants (five
on the pure decision, three at the kernel through a real jail and a fake machine), four on grants in the policy file
(a trip through the file and into the kernel, a grant with no path refused, an import that widens reported, a
tightening kept quiet), one on the policy tab's rows and cursor, one on the reconnect note, one on the session id being
on the screen at all, and one on the clipboard answering without panicking on a machine that has none.

### D-133. The note arrives before the tunnel, or not at all (correction, 1.7.1)

Found the same day as the release, by watching `serve --helper none` rather than by reading the diff. The note was
made on exactly one event — a tunnel announcing an address — so a machine where the helper is missing or failed had an
address in the header and no note to paste, which is most machines the first time somebody tries this out.

The note is now made the moment an address exists, and the local address exists as soon as the port is bound. The
tunnel's address replaces it and the note is remade, which was already the behaviour for a second address.

The same mistake had a second half. *Whether this address is reachable from elsewhere* was decided by asking whether a
helper had been configured, which is a question about intent being used as an answer about fact. It is now decided by
looking at the address: if what the note names is the loopback one, the note says so. That sentence is the difference
between an agent that connects and one that waits forever, so it is taken from the address rather than from the
configuration that was supposed to have produced it.

# Part 37 — a question, three answers, and a sentence (1.8.0)

The owner asked for a permission system: "accept. deny. deny with note. you can either make a tool ask or run auto so
no ask", and left the rules to me: "you make the rules on the tool perms."

### D-134. Three modes, and the defaults are the opinion

A tool is `auto`, `ask` or `deny`. The mode belongs to the tool and the answer belongs to the request: `ask` is not a
fourth mode in hiding, it is a tool whose mode is "a person decides this time".

The defaults are mine, so they are written down where they can be argued with. **A tool that only reads runs; a tool
that changes anything asks.** Reading is what an agent is for, and a prompt before every read is a prompt somebody
learns to dismiss without reading, which quietly gives away the writes as well. Writing, deleting, moving, making
folders, undoing and running a program all wait, because each of them is a moment where a person's attention is worth
something.

A tool that is not on the built-in list waits too. A program can appear at runtime because somebody approved it, and
approving a program for one purpose is not the same as letting it act unasked.

### D-135. Deny with a note is the whole feature

The three answers are not three quarters of the same thing. Accept and deny are the same conversation the policy could
already have had. **A denial with a note is the one thing a policy file cannot do**, because it is the only refusal
that tells the agent what to do next. "No" makes an agent try again with a different spelling; "no, that file is
generated, change the source" ends it. So the note is typed, not chosen from a list of reasons — a fixed list would be
a menu of my guesses about somebody else's folder — and it is carried in the `detail` of `px1.policy.denied` so an
agent that logs one line per refusal already has it.

An empty note at the note prompt is not a note: it becomes a plain refusal and the window says so. Two ways to say no
should not both store a sentence, one of which is blank.

### D-136. Nobody answering is never a yes

An ask is held for 120 seconds and then refused with words that say it timed out. A server with no window behind it
(`AskDesk::nobody`) refuses immediately, with the reason in the detail.

This is the one place where a nicer default was available and refused: the server could have treated "ask" as "auto"
when nothing was attending, and every test written before this release would have kept passing unchanged. That would
have meant a journal where a person's agreement and nobody's absence look identical, which is the single most
expensive lie this program could tell. Instead the server defaults to refusing, the six test constructors say who is
answering (`AskDesk::always(Answer::Accept)`), and the printed mode reads a line from the terminal.

### D-137. The wait is on the wire thread, and the lock is not held across it

The held request blocks the thread that is holding it, which is the thread `serve_shared` uses for the connection. The
lock that must *not* be held is the desk's own; the window answers through it while the wire thread is waiting on it,
so holding it across the sleep would deadlock against the only thing that can end the wait. It is taken, checked, and
released, once every twenty milliseconds.

The consequence that was accepted: while a question is up, the window's keys that go through the server (undo, forget)
wait for the answer. The keys that answer the question do not, because the desk is a separate mutex, so the person can
always end the wait they are being asked about.

### D-138. What is not here

No per-command permissions inside a program: a call is `tools.call`, one row. Splitting it per command would be a
list that grows every time somebody approves a program, and the manifest is a better place for that argument when it
is made. No "ask once, remember for this session": an answer is about one request, and a remembered yes is a mode the
person did not set. No automatic approval by heuristic — a rule engine that guesses is a rule engine whose mistakes
are silent.

### Counting

493 tests, one of them opt-in. New this release: six on the rule set (defaults, one row per change, a name nobody
ships, the row list, the words, a map that round-trips), five on the desk (an attended ask waits and returns its
answer, an answer to nothing is refused, nobody attending refuses, always-answer never waits, closing refuses what is
held, and the wording of a note), eight on the gate through the wire (yes lands, no does not, the note reaches the
agent, auto runs unasked, deny is not a question, reading is never a question, nobody attending refuses, and the
question names the file), four on the window (y/n/t answer the question, t types a sentence, the letters mean answers
while a question is up, a mode set on the Policy tab is saved and forgotten when it goes back), three on the screen
(the mode list, the ask line on all five tabs, the footer), one on the command line, and one on the policy tab
drawing the whole list.

# Part 38 — two things the owner found by using it (noted 1.8.0, to fix in 1.8.1)

Both of these were found from the other side of the tunnel: the owner double-clicked the released zip, and I was the
agent on the far end. Neither was reachable by reading the code, which is the point of writing them down here.

### D-139. The program is not in Windows' installed apps unless somebody asks it to be (owner, 1.8.0)

Released as a portable zip, so nothing registers at all: Windows Settings → Apps shows no Proxtrace, and there is no
uninstall button. `proxtrace register` and `r` on the Settings tab do it, which means the only people who can uninstall
the way Windows users uninstall things are the people who already read the README.

The fix for 1.8.1: register on first run, before the first frame is drawn, with no question. It is a per-user key
(`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Proxtrace`), so it needs no elevation, and it is the entry
that makes the program removable — writing a key whose only purpose is to delete the program is not the kind of
change to a machine that needs consent first. It must also be *kept honest*: the DisplayVersion and the UninstallString
are written with the path the program is running from, so a program that has been moved or upgraded should rewrite them
rather than leave a stale entry pointing at a file that is gone. And uninstalling must remove the entry, which it
already does.

Two smaller things in the same area: `DisplayIcon` should survive the exe being moved, and the entry should say what the
program is in one line (`DisplayName` alone is thin for somebody deciding what to delete).

### D-140. A held request blocks every other request behind it (found while being the agent, 1.8.0)

With a question on the screen and nobody answering it, the tunnel started returning 502 for everything else: the
server accepts one connection at a time and holds the thread that is waiting for the person, so a read that would have
been answered in a millisecond waits for somebody to press a key. My client gave up at thirty seconds and the app was
unreachable until its own 120-second timeout ran out.

The accepted cost in D-137 was "the window's keys that go through the server wait for the answer". This is worse than
that and was not what I meant: it is *the agent's other requests* that wait, and a tunnel that starts answering 502
looks like the app has crashed.

The fix for 1.8.1, and it is the right shape rather than a patch: take the question **outside** the server lock and off
the accept thread. A connection thread of its own asks the permission list (which is an `Arc`, no server lock needed),
raises the ask, waits, and only then takes the server lock to do the thing. Then a question costs one thread and one
connection, which is exactly what it is, and everything else carries on being answered.

### Not fixed, deliberately

No queue of questions: one at a time, oldest first, because two questions on one screen is a person answering the
second one blind. No "always ask for this folder" shortcut while answering, because that is a mode change disguised as
a keypress, and there is already a place for modes.

# Part 39 — the freeze, and two notes that became fixes (1.8.1)

### D-141. Drawing must never wait for the wire (the freeze, found by the owner using it)

The owner's words: "weird it freezes the terminal and i cant do anything." With a write held waiting for them, the
window stopped drawing and stopped reading keys, and the only way out was to wait out the two-minute timeout.

The cause was mine and it was one line of architecture: `Live::view()` read the journal through the server's lock, so
every frame depended on the same mutex a held request was holding. The person was locked out of the window by the very
question the window was showing them.

The fix is not a shorter wait. The window now holds the kernel itself — the same `Arc<Mutex<Kernel>>` the server
uses — and draws from that, keeping the agent's name from the notice that announced it. The wire is not in the drawing
path at all any more, which is how it should always have been: one of them can be busy, and it should never be the one
in front of the person.

### D-142. A request is three steps, and the question is in the middle one (D-140, fixed)

`precheck` (parse, version, signature) — then the gate, **with no lock held** — then `answer`. One connection is one
thread. A question therefore costs a thread and a connection instead of the whole program, and the 502s the tunnel was
returning while a question was up no longer happen.

The measurement, and it is the one that matters: with a write held and unanswered, `fs.list` came back in 120 ms and
`hello` in 124 ms. Before, both waited for the person, or for the tunnel to give up.

Two regression tests pin it, because this is the kind of bug that comes back quietly: one holds the server's lock in a
thread and asserts that drawing finishes in under 200 ms, the other answers a question from a second thread while a
write is still held.

### D-143. Windows gets an uninstall entry without being asked (D-139, fixed)

`ensure_registered` runs before the first frame: if there is no `HKCU` uninstall entry, or the one there names a
different version, it writes it. Per-user, no elevation, and its only purpose is the uninstall that removes the
program and this key with it. A stale entry is worse than none — the list offers to uninstall and nothing happens —
so the version is checked rather than assumed, and the uninstall string is the program that is running now.

On a platform without such a list nothing is said: a program that complains about a missing Windows feature on Linux
is a program people stop reading.

### Counting

497 tests, one of them opt-in. New this release: the freeze test (drawing under a held lock), the three-step loop
(a question does not block another request), one question at a time (oldest first), and one on the app not claiming an
installer it cannot write.

# Part 40 — seven things the owner could not do (1.8.2)

The list came from use, in the owner's words: inconsistent capitalisation, no way to delete a workspace, no settings
before a workspace is open, tool rows that cannot be opened, agents joining without being let in, ignore files inside
the folder, and two tabs ("policy and settings") that were "very confusing to customise".

### D-144. A correct code is not an admission (spec 8.2l)

The pairing code was doing two jobs and only one of them was its own. It proves an agent holds the key it named. It
does not say that somebody at the machine wants *this* agent in *this* folder now, and treating the first as the
second meant an agent with the right code was in before a person had looked.

`Admission` is a machine setting, `manual` by default: a proved code raises a desk question — `let <name> in`, tool id
`pair`, the same desk every other question uses — and a refusal forgets the pairing, so the next attempt starts over.
`auto` is one keypress away and keeps the old behaviour for someone who wants a machine that admits on the code.

The alternative was a per-workspace setting. It was rejected because the reason to want manual admission is about the
person, not the folder: somebody who wants to be asked wants to be asked everywhere, and somebody running an
unattended box wants the opposite everywhere.

### D-145. The folder owns no policy files

`.harnessignore` and `.harnessallow` are deleted, with the module that merged them, the field that carried their note
and the paragraph that explained it. Two reasons, and the second is the one that decided it:

- Two places to edit one list is one place too many, and the file inside the folder was the one with no undo.
- An agent with write access could edit the list that was supposed to constrain it. Nothing prevented that, and it was
  never mentioned anywhere on the screen.

The list lives in workspace settings and is edited from the Policy tab, where every other constraint is.

### D-146. A path arrives from a dialog, or it does not arrive

`proxtrace_platform::picker` runs PowerShell's `FolderBrowserDialog` and `OpenFileDialog` in single-threaded apartment
mode and takes the answer relative to the folder; `relative_to` refuses an answer outside the folder, and the dialog's
own cancel is told apart from "there is no dialog on this machine". Typing remains for platforms without a dialog and
for machines where it will not open, because a feature that only works on Windows is not a fallback, it is a hole.

The dialog blocks the window while it is up. That is what a modal dialog is, and the alternative — a background thread
and an event the drawing loop polls — buys nothing: the person is answering a dialog, not reading the frame behind it.

### D-147. Deleting a folder is a different act from forgetting it

`x` forgets that this machine has opened a folder and leaves the folder alone. `D` deletes the folder, everything in
it, this machine's rules for it and its place on the list. They are two keys because they are two acts, and the second
one requires the word `delete` typed into the screen before anything is removed — not a `y`, which is reflexive.

`proxtrace delete DIR` is the same act without a window: it says what it would do and stops unless `--yes` is given,
and it refuses a folder within two components of the root even then. A guard that can be typed through by somebody who
has learned to type it is not a guard, so the wire-level check is geometry rather than a word.

### D-148. Sections are a rail, and the arrows are still one list

Policy and Settings are each four sections drawn down the left, with one section in the body. `[` and `]` step between
sections; the arrows still move through every row as one list and cross the boundaries on their own. Both were on the
table and both are here because they answer different questions: `[` is "get me to the paths", the arrows are "let me
read the next row".

An empty section is stepped over by `[` and `]` — landing on it would move the cursor and show nothing new — and it
says `(empty)` on the rail so that the fact is not hidden, only not walked to. Below 88 columns the rail becomes a
heading line over the body.

### D-149. A tool row opens to its hashes

The Tools tab had one line per tool, and the line could not hold the thing the tab is for: a person approving a
program is approving exact bytes, and twelve characters of a hash are a comparison between rows, not a comparison
against a file somebody published. Enter opens the row: the path, the hash now, the hash that was approved and when,
what a difference means, and what the program says it is. The expansion is keyed by name rather than by position,
because a rescan reorders the list and an open row that jumps to another tool is worse than one that closes.

### D-150. One capitalisation rule, written down

Labels are capitalised; values are not. Tabs, section names, capability columns, states and the first word of a
sentence are labels. `on`, `off`, `redacted`, `auto`, tool names, paths and hashes are values. The Settings tab had
`Sound  On` beside `Motion  on`, which is what happens when there is no rule; there is now one, in the spec, and a
test that holds it on two tabs at once.

### Counting

501 tests, one of them opt-in. New this release: three on manual admission (a proved code held, a person saying yes,
a folder that said auto asking nobody), four on the picker's `relative_to`, one on opening and closing a tool row, one
on stepping between sections and crossing them with the arrows, one on the capitalisation rule, and the two launcher
tests updated for the row that is always there.

# Part 41 — the answer an agent needed, and got as a system error number (1.8.3)

### D-151. Missing is a fact about the folder, not a failure of the machine

The session that found this was the first real one: an agent paired over the tunnel, was let in by a person, listed an
empty folder, was refused a write (on purpose, to see the refusal), then was allowed one, read it back, undid it, and
read the file again to confirm it was gone. The last call answered

```
500   {"code": "px1.kernel.platform", "detail": "system error 2"}
```

Three things were wrong with that and only one of them was cosmetic. The status said the machine had failed, which
invites a retry in exactly the case where a retry cannot help. The detail was a Win32 error number, which is the kind of
thing the platform boundary exists to keep inside the platform. And the code was the catch-all, so an agent could not
tell "there is nothing there" from "the disk is full" without parsing English.

Missing is now `KernelError::Missing` → `404 px1.fs.not_found`, with no detail. The guard rails:

- `GuardedError::Missing` on the platform boundary, produced where Windows produces the numbers (`ERROR_FILE_NOT_FOUND`,
  `ERROR_PATH_NOT_FOUND`) rather than by pattern-matching a string somewhere else.
- One door for platform failures in the kernel, `platform_or_missing`, which compares against
  `std::io::ErrorKind::NotFound.to_string()`. That string is `entity not found`, and one test exists only to pin it,
  because the honest alternative — matching on `ErrorKind` — is not available across a `String` boundary that the
  platform trait was built with, and a comment is not a guard.
- `404` already meant "unknown route"; it now answers `Not Found` instead of `Internal Server Error`, which was a
  small wrong sitting under a big one.

The write path got the same treatment: a `write_guarded` that cannot open the file is a 404 now, not a 500, and the
journal records "there is nothing at that path" rather than a number.

### Counting

504 tests, one of them opt-in. New this release: the missing-file answer at both ends (kernel and server), the pinned
`ErrorKind` string, and the door that keeps real failures real failures.

**How it was found.** Not by a test. By being the agent: pairing over a Cloudflare tunnel, reading a code out of a
person's window, being asked "let arena-agent in", being told no with a note, and then reading back a file it had just
undone. That is the second release in a row whose most useful fix came from the far side of the wire.

# Part 42 — the journal, and the three things that were not keyed by anything (1.8.4)

The owner, after 1.8.3 was published and while the next session was still writing down what it had found:

> fix the bleed issue and do everything we talked about

and, on being offered three ways to deal with the journal:

> i want C

Option C was: **remove it**. Not "off by default" (B), not "in memory for the session" (A).

### D-152. One folder cannot inherit another folder's agent

`paired.json` was one file for the machine, and `main.rs` handed it to the pairing room at startup. So the second
folder the app ever opened started **already paired with the agent the first folder admitted** — its name in the
header, the "welcome back" note addressed to it, its key accepted without a code and without a person letting it in.
That is 1.8.2's admission default disabled for every folder after the first, by a file name.

It is now `workspaces/<hash16>/paired.json`, the same folder the policy already lived in, named by the same hash of the
same path. `proxtrace forget` grew `--workspace DIR`; with no folder it drops every folder's remembered agent, which is
what the old flag-less command meant and no longer describes.

**Why this shape and not a key inside one file.** A map in one `paired.json` would have been a smaller diff, and it
would have kept the failure mode: one file that every session rewrites whole, so a badly timed write from folder A can
lose the record for folder B. Two folders that never share a file cannot corrupt each other's.

**The test is the promise, not the file name.** `one_folders_admission_is_not_anothers` runs the real binary twice
against two real folders: pair in the first, then open the second and check that it says "waiting for an agent" and that
the same key is refused with 401. It fails on 1.8.3.

### D-153. One chain per folder

`audit/session.jsonl` was one file the whole machine appended to. Two folders therefore interleaved two hash chains,
and verifying that file reports a break — which is worse than having no record, because it teaches the person that the
check is noise. It is now `audit/<hash16>/session.jsonl`, keyed the same way.

`audit/installs.jsonl` stays machine-wide, on purpose: an install happens before any folder is opened and an update
after the folder is closed, so it is about the machine and always was.

`proxtrace report` sums every folder's record and names none of them. A report is a thing people paste.

### D-154. The journal is removed, not disabled

Three findings, in the order they arrived:

1. **It crossed the folder line.** Entries held the path *as it was asked for* — relative to the asking session's
   folder — and `undo_last` re-admitted that path through the *current* folder's jail, which allowed it. Folder B could
   undo folder A's write onto whatever B had at that name. It also always took the newest entry, so while A was busy, B
   could not undo its own writes at all.
2. **It was a second copy of the person's files, kept for nobody.** The copies outlived the session, in a folder the
   person had to remember to look at.
3. **Nothing depended on it that a permission cannot do earlier.** `delete` has been its own capability, `deny` by
   default, since 1.5.0. The undo was never the protection; it was a way to make an allowed act reversible after the
   fact, which is the wrong end of the decision.

Removed: the crate (465 lines), `POST /px1/undo`, the `undo` builtin (twelve tools now, not thirteen),
`KernelError::Journal`, `KernelError::NothingToUndo`, `px1.journal.unavailable`, `px1.undo.nothing`, the `u` key, the
Journal tab (four tabs now, `1`–`4`), `proxtrace undo`, the journal line in `serve`'s output and in `uninstall`'s list,
and the README sentence "every write can be taken back".

**Why not B.** A feature that exists and is off is still audited, still documented, still one setting away from the
bug — and the bug is the one where a folder reaches into another. A switch does not fix a boundary; it schedules the
next report of it.

**Why not A.** An in-memory journal lives exactly as long as the session, which is not long enough for the thing people
would reach for it for, and long enough to keep the crossing bug: two sessions in one process still share it.

What is left is what the product claimed first: **the record is written before the act, and the record is the whole of
it.** `fs.delete` still reads the bytes first — only so its answer can say how many were lost.

There is one cost and it is paid openly: a mistaken delete is now a lost file. That is why `delete` is `deny` by default,
why it is a capability of its own rather than a corner of `write`, and why the handoff note now says, in the agent's own
words, "nothing you do is taken back afterwards: a delete is a delete, so ask if you are unsure."

### D-155. `sys.info` no longer sends the account name

The catalogue called it "the operating system, the architecture and how many cores, and nothing about you", and it
sent `USERNAME`. `env.get USERNAME` was refused under the `env` row while this endpoint handed the same fact over. The
field is gone rather than declared: `os`, `arch`, `cpus`, `host`. The hostname keeps its defence — it is in the tunnel
address the agent already read — and the test now asserts the exact field set, so a field added later has to be argued
for in the test instead of arriving quietly.

### D-156. The note names the whole surface

The handoff note listed five endpoints of fifteen and said "every write can be taken back, including yours". It now
names all of them, including `/px1/self` (the only way to learn what a session allows), and says the two things an
agent most needs and least likes: `fs.search` takes `needle`, not `query`, and a refusal code is the whole answer.

### Counting

487 tests, one of them opt-in — eighteen fewer than 1.8.3 because the journal's tests went with the journal, and one
more because the boundary now has a test that runs two folders through the real program. New: two folders keep two
pairings, two records and two policies; a refused undo route answers 404; `sys.info`'s field set is pinned; the note
names every endpoint.

**How it was found.** The owner, from use, in one sentence: "when i have one workspace on and i open another workspace
the first workspace bleeds into the other one." Nothing in the test suite could have found it, because every test
opened one folder.

# Part 43 — four things the window could not do, and an app that knows about its own releases (1.8.5)

Ten minutes of the owner using 1.8.4, with a screenshot and four sentences: the rail's `│` was in the wrong place,
`delete` could not be turned on from the window, `env.get` was missing from a list without explanation, and "currently
you can only update through commands".

### D-157. The rail is a column, not a mark after each name

`rail_column` drew a `│` after each section name using `cells::fit`, which truncates and does not pad — so the rule
landed at a different column for each name, and the rows below the last name had no rule at all. It is `cells::pad`
now, and every body row is drawn rather than only the ones with a name on them.

The test is the interesting part: it walks every body row and compares the position of the rule, and the position has
to be counted in **cells**, not bytes. The first version used `char_indices` and failed on exactly one row — the active
one — because `▸` is three bytes and one cell. A rendering bug that only appears on the row a person is looking at is
the kind that survives a release.

### D-158. Enter flips the row under the cursor

`read` and `write` had `r` and `w`; `delete`, `lend` and `env` had nothing, so the three most consequential rows on that
tab were read-only decoration. Options were three more letters, or one key for the cursor the tab already has. Enter
wins: five rows, one key, and no new thing to memorise — and on a row that is not a capability it says which key does
apply instead of doing nothing.

`read` and `write` keep `r` and `w` as shortcuts. That is a small inconsistency, kept because those two are flipped
often enough to be worth a letter and removing a working key to be tidy is a worse trade for the person using it.

### D-159. The absence of `env.get` from *Unasked* is stated, not implied

The catalogue has twelve tools; the mode list has ten. The two missing ones are each missing for a different reason —
`env.get` is decided by the `env` capability, `sys.info`/`self` change nothing and never ask — and neither reason was
written anywhere a person would look. The list now ends with a line that names them.

Considered and rejected: giving `env.get` a mode as well as a capability. Two gates for one tool is how a person ends up
with `env: allow` and `env.get: deny` and no way to tell which one won. One gate, said out loud, is the smaller thing
to reason about.

### D-160. `--ignore` adds, `--no-ignore` removes

`--ignore` set the whole list while `--grant` added one. Both were defensible alone; together they were a trap, and the
trap is silent — you name a second pattern and the first one stops being kept out. `--ignore` adds now (replacing only
an identical pattern), and `--no-ignore` removes one without reciting the others.

### D-161. The app knows what the newest release is

`proxtrace update` has existed since 1.3.0 and nothing in the window mentioned it, so in practice nobody updated. The
check now runs once at startup in a background thread and has three outcomes: newer (one hint line, one record line, an
`Update` row on Settings, and `u` to install after a `y`), the same or older (a line on Settings and nothing else), and
a failure (a line on Settings). Nothing is downloaded until the person presses the key, and the download and swap run on
the window's own thread — a few seconds of a stopped screen, which is what the helper fetch already does and is cheaper
than a thread that could replace the program out from under a frame being drawn.

The check does not run when `debug_assertions` is on. A test suite starts this program dozens of times; GitHub allows a
limited number of those questions an hour from one address. The decision logic is `Live::took_news`, which takes the
answer as an argument, so the three outcomes are tested without a network and without a release to find.

### D-162. Allowing paths outside the workspace: designed, not built

The owner asked for something larger in the same message: that the *allow* side work for a folder or file **outside**
the workspace — "allowing it is like its part of the workspace" — with *kept out* being, as it is now, things inside
the workspace the agent cannot see.

That decision is not in this release, and the reason is not time. It changes the second boundary: the check that takes a
real, resolved path and asks whether it is still inside something the person opened. Today a path outside the root is
reachable in exactly one way — `lend`, which is read-only by construction and named `@something` — and that read-only
guarantee is load-bearing in the jail, in tool argument checking, and in the sentence on the Policy tab. Giving an
outside path write means the jail needs per-root rights rather than a list of roots, and everything that currently says
"lent folders are read only" has to say something narrower and still true.

It is also two questions that have to be answered before a line of it is written:

1. **How is it addressed?** An absolute path the agent types (`C:\Users\me\Pictures\cat.png`) or a name it is given
   (`@pictures/cat.png`, which is what `lend` already does)? Absolute paths would make the agent's call sites carry the
   person's directory layout, and would be the first place in the protocol where a path is not relative to the root.
2. **What are the default rights,** and does a write-capable outside grant need its own policy row rather than riding
   on `write`?

Shipping that in the same release as an updater and a rail fix would give the boundary change the least attention in the
release that needs it most. It is 1.8.6, with those two answers first.

### Counting

492 tests, one opt-in. New this release: the rail's rule at one column on every row, the `Enter` flip (and what it says
on the rows it does not flip), the `env.get` line and its disappearance, `--ignore` adding and `--no-ignore` removing,
and three outcomes of the update check plus the key that installs and the key that does not.

# Part 44 — a line you can open, a policy you can see, and a door you can paste (1.8.6)

Five things, all of them found by the owner using 1.8.5 for an afternoon, four of them built. The fifth was asked for
and then withdrawn, which is recorded here so it is not built by accident later.

### D-163. The record stays a summary; the window keeps the parameters

The Session tab was one line per act, and pressing `Enter` on it did nothing. The obvious fix — widen the record's
`detail` so a pane can show it — was rejected for the reason the record is a summary in the first place: a `write` body
is the folder, so a record that kept it would be a second copy of the folder, and a secret pasted into a file would
exist twice. `proxtrace report` hands the record to somebody; it must not hand them a folder.

So the parameters travel a different road: `Notice::Act { kind, facts }`, sent by the server the moment an act happens,
held in the window's memory, and matched to the record's line by kind. Three properties fall out and all three are said
on screen: it does not survive the window closing; it describes the answer rather than the request (taken from the
response the agent was given, so the window cannot disagree with the wire); and a refused act has no facts, because
nothing happened.

The pane's heading reads *"as the window remembers it, not the record."* That sentence is the feature. Without it the
pane would look like evidence, and a remembered argument is not evidence — it is a thing the app happens to still know.

### D-164. File text is counted, never kept

`write.done` says *"17 characters, not kept here"*. `edit.done` says how long the text found and the text put there
were, in characters, and never what they were. The temptation to "just show it, it is only one file" is how a pane
becomes the copy of the folder that the record refuses to be — and it is worse in a pane, because a pane is casual and
the record is deliberate.

### D-165. The policy tab is a page

One section at a time was the wrong shape for the question the tab exists to answer. The fix has four parts — all four
groups drawn, a verdict sentence first, a clause beside every capability, and the decision drawn as two bracketed
positions — and the verdict is the one that matters most, because it is the only place the window answers *"what can
this agent do"* in English instead of in five coloured words.

Two positions, not three: a capability row is allow or deny and nothing between. The three-position control the tool
modes use would have been a lie for `read`, and a lie in the one place a person checks their own understanding.

The clause table (`CAP_MEANS`) lives in the screen crate, not the kernel, because it is prose: *"reads one folder you
lent it, and never writes"* is a description of what the kernel already does, and if it ever stops matching, the tests
that check the kernel are the ones that will fail first.

### D-166. The door's three lines are copied — a decided departure

`handoff.rs` says, in its own words, that the note carries no pairing code because *"a note with a code in it can be
forwarded."* 1.8.6 copies the address, the code and the session id to the clipboard when an agent starts asking — the
exact thing that rule forbids — and it is right to, because the person at the machine has already decided which agent
they are letting in, and the alternative is retyping a tunnel address and reading twelve characters aloud.

The rule was not wrong; it was answering a different question. The long note is pasted into conversations that may be
logged. The door block is pasted into the one conversation the person is having. Both rules are now written down, each
with the reason it is the way it is, so that neither gets "fixed" by somebody reading the other.

Copied again when the tunnel address arrives while a code is pending: a clipboard holding `127.0.0.1` is worse than an
empty one, because it looks correct on screen and the agent it was meant for can never reach it.

### D-167. The folder list says what it is a list of

Two folders in `Documents\Proxtrace`, one on the list, and a report that the app could not see them. `opened.json` had
one entry with `times: 1` — the list is the folders this machine has *opened*, and the other two had never been opened
through the window. Nothing was broken; `o` had opened any folder by picking since 1.6.0. The bug was that nothing on
that screen said so, and a person who has made two folders and sees one does not conclude "I have not opened this one".

Considered and not built: listing the neighbouring folders under a greyed heading. It would work, and it would also mean
a list of everything next to the folder open last — there is no marker file that says what a workspace is, so any folder
qualifies. The sentence is the smaller and more honest fix.

### D-168. Allowing paths outside the workspace: withdrawn

Asked for on 2026-12-13 (*"allowed … should reach outside the workspace … allowing it is like its part of the
workspace"*), designed as far as two open questions, and withdrawn the same day: *"forget about this agent allowed and
lending idea lets just keep the ignore one."*

Recorded because D-162 in Part 43 stands as the reason it was not in 1.8.5, and a later reader should find that it was
also not wanted in 1.8.6 — `lend` stays read-only, no grant reaches outside the workspace, and *kept out* stays what it
is: things inside the workspace the agent cannot see.

### Counting

499 tests, one opt-in. New this release: the policy page's headings and verdict, the facts of a write and a delete and
the silence of a refusal, the door's three lines, a session line opening and closing on the same key, the facts finding
their own line and no other, the launcher's sentence, and the pane saying *"as the window remembers it, not the record"*.

# Part 45 — the version of the program is not a fact about a folder (1.8.7)

### D-169. The update check moved out of the session and onto the list of folders

1.8.6 put it inside a session, which was the wrong place for a reason that only became obvious the first time it was
used: **to be told there was a newer release, a person had to open a workspace first.** The notice lived on that
folder's Settings tab, so the sequence was "open something you did not want to open, read the notice, close it, update,
open it again". A version number belongs to this machine, not to a folder, and there is exactly one screen that exists
before any folder is chosen.

So the machinery moved whole — the background check, the three outcomes, the ask-before-installing, the fetch and swap —
into `upkeep.rs`, which the launcher owns. Nothing about the behaviour changed; the panel draws one line, above the
rule, only when there is something to do:

```
1.8.7 is out. u installs it, and nothing is downloaded until you do.
Up Down choose   Enter open   O pick a folder   N new folder   S settings   U update   Q quit
```

Three details that are decisions and not accidents:

- **`u` asks and does not act**, and any key that is not `y` drops the question while leaving the offer standing. A
  feature whose whole job is replacing the program gets one confirmation between the person and the swap.
- **Being up to date and being offline draw nothing.** The note keeps the reason for a person who wants it; the panel
  does not, because an offline machine is not an event and a prompt that appears when the network is down is a prompt
  that teaches people to press the key that makes it go away.
- **The offer survives the question.** Saying no is not saying never, and a person who pressed `n` by accident should
  not have to restart the app to get the offer back.

The session lost the Settings row, the `u` and `y` keys, and five fields. Two of the three tests that covered it moved
to `upkeep.rs` as unit tests of the answers, and the third became a launcher test that presses the keys and reads the
frame — which is also the test that would have caught the original mistake, because it starts from the panel and never
opens a folder.

### Counting

500 tests, one opt-in. The suite went from 499 to 500: three session tests removed, three `Upkeep` tests and one
launcher test added.

# Part 46 — three promises the window did not keep (1.8.8)

Found by using 1.8.7, not by reading it. All three are the same failure: the screen said a thing and the program did not
do it.

### D-170. `Escape` was named by six prompts and handled by none

Every typing prompt on the Policy tab ends with *"escape to cancel"*. `Live::type_key` matched `Interrupt`, `Enter`,
`Backspace` and characters. There was no `Escape` arm. So the one key the screen named did nothing, and the only way out
was Control-C — a key the screen never mentioned, and one that people who have not lived in a terminal do not reach for.

This is the second time this class of bug has shipped (the *"press u in Settings"* hint of 1.8.5 pointed at a key that
did not exist there either, D-... in Part 43). The lesson is not "be careful"; it is that **a prompt which names a key is
a promise, and the promise needs a test.** The fix is one arm, and the test sets `typing` directly and presses Escape,
because which keys *open* which prompt depends on whether the platform has a file picker and this test is about the way
out.

### D-171. A dash is not the same claim as `0:00`

The record is per folder and keeps every session that ever ran in it. A window opened this morning therefore reads last
night's acts — which is useful — but `Tail::elapsed` subtracted *this window's* start, and `saturating_sub` turned every
older act into `0:00`. Two dozen lines, all reading `0:00`, on a session that had done nothing yet.

`0:00` is a measurement: it says "this happened at the moment the window opened". A dash says "this did not happen while
you were watching", which is true. The header now also carries the count — *"18 lines from before this window"* — so the
dashes are explained rather than being a second kind of unexplained mark.

Considered and not done: hiding the older lines. They are the folder's history, they are what the tab is for, and a
record that is only shown while somebody happens to be looking is a record nobody scrolls back through.

### D-172. The sound is a decision, and the decision was invisible

The complaint was *"I do not think sound or notifying works"*, and it could not be answered from inside the window. A
beep is made only when the machine has been quiet for ninety seconds (`notice::QUIET_MS`), and when it is not made the
reason is returned as a sentence that went into the **printed record** and nowhere on the screen. So the app decided to
be silent, and the person was left with a switch that says `on` and nothing that happens.

Two changes, and the second one is the one that answers the question:

- When an agent asks, the hint now carries that sentence: *"arena-agent is asking. nobody is away, so nothing was said
  out loud."* The decision is visible whether or not it made a noise.
- Turning the sound **on** makes it once, immediately, and says whether it happened: *"the sound is on, and it just made
  one"* or *"the sound is on, but this machine would not make it: nothing was heard just now, and nothing will be
  later."* A person can now test the machine's own speaker from the key that switches the feature, rather than waiting
  for a state they cannot arrange.

The threshold stays at ninety seconds. A beep while somebody is reading the window is a beep they learn to resent, and
"the person is at the keyboard" is not a state this app can refuse to notice.

### D-173. YAML for configuration: decided, not done

The owner asked for it (O-12), and the rawnotes have said *"always use yaml, unless json is required"* since the first
week. It is not in 1.8.8 and the reason is in the note, not in a shortage of time: it touches six file kinds, needs a
YAML crate chosen for supply-chain reasons (`serde_yaml` is archived, `serde_yml`'s provenance is questioned,
`serde_norway` is the recommendation), and has to convert existing files without losing anybody's settings. The record
itself stays JSON lines and is the exception the rawnotes allow: it is a hash chain flushed before each act, and YAML has
no such thing as a line to chain.

### Counting

503 tests, one opt-in. New: escape cancels a prompt, a line from before this window gets a dash, and the header counts
them. 500 → 503.

# Part 47 — a folder can be deleted, and the window stops narrating itself (1.8.9)

O-5, O-8, O-9 and O-10, which were four separate notes and turn out to be one release: two of them are the same complaint
about the hint line, one is where the hint's absence left a hole, and the last is the largest irreversible act in the
program.

### D-174. `delete_tree` counts first, and the count is the caller's to state

The owner asked for a delete directory while running 1.8.7 (*"add a delete directory"*). It is not one function, because
three promises already made collide at it: every change is recorded before it happens, nothing is taken back afterwards,
and a path that leaves the folder is refused.

The design that falls out: **`{"path": "demo", "expect": 7}`.** The caller says how many entries it believes are below
the folder, the walk counts them, and a mismatch is a refusal that gives both numbers and the file/folder split. This is
the substitute for an undo — the program deliberately has none — and it is a better one, because it catches the mistake
at the moment it is made rather than after it.

Four questions the note left open, answered:

- `expect` counts files **and** folders, and never the folder itself. A caller that listed the tree has both numbers, and
  a rule that needs a second count is a rule that gets half followed.
- The mode of `fs.delete_tree` is `ask` and **cannot be set to `auto`**. `A` on that row refuses and says why. This is a
  new idea — one tool whose mode the keys will not loosen in that direction — and it is the honest version of "the
  capability can be allowed without the act becoming silent". Denying it is still allowed; a switch that cannot be
  tightened would be worse than one that cannot be loosened.
- A folder that goes mid-walk stops the act: `px1.fs.tree_partial`, with the number that went, and its own record lines.
  The walk is not atomic and does not claim to be.
- A symlink or junction stops the whole act (`px1.fs.link_refused`) rather than being skipped, because a skipped entry is
  a folder that is still there after "delete the folder" answered that it succeeded.

Two more decisions inside the same act, both from existing promises rather than new ones: **one `delete.intent` line per
file** before that file goes, because a record that says "a folder went" and cannot say what was in it answers nothing;
and **every entry admitted through the jail individually**, so a `grant` that makes `docs` read-only stops a tree delete
of its parent with the path named. A tree delete does not get to go around a rule that a single delete obeys.

`fs.rmdir` is the third act and the smallest: one empty folder, one line, nothing it can take with it. It rides on
`delete`, because an empty folder cannot lose anything; `delete_tree` does not, because a person who allowed deleting one
file has not thereby agreed to lose a folder.

### D-175. The hint line is for things the frame cannot show

O-9 and O-10 are eleven items and one sentence: *the hint box is the line the next keystroke happens on, and it is for
what would not otherwise be visible.* A save that failed, a path that was refused, an agent asking something — those
belong there. A switch that visibly flipped, a pane that visibly opened, a list that visibly moved do not, and putting
them there costs the person the place where the next key is described.

What follows from taking that seriously:

- `Enter` on a Session line says nothing, in either direction. That leaves Session with **no hint for Enter at all**,
  which is the deliberate consequence: a key whose whole effect is visible in the frame does not need to announce itself.
- The Settings switches stop narrating, and the row's own note carries the meaning of the value instead. The sound keeps
  its one sentence, because it is the only switch whose effect happens somewhere other than the screen — that is 1.8.8's
  fix and it would be undone by applying the rule without thinking about why it exists.
- On the Tools tab the cursor had to become visible before `Enter` could stop opening rows: `a` and `x` act on a row, and
  two keys cannot name a row on a list where every row is the same colour. So the row under the cursor is lit and the
  rest are `DIM`, and the hash — which the open row was the only place for — moved to `proxtrace tools`, where it is
  printed in full with the approved hash beside it. A hash is compared against a downloads page, not read in a window.

### D-176. Two panes become one list, and an empty section becomes a place

The Session detail moved from the bottom of the tab to **under the line it describes**, with the rest of the list carrying
on below and the window scrolling up to make room. The heading lost its copy of the line's kind and detail, because
those existed only to bridge the distance the pane used to travel.

The Policy tab's `[` and `]` used to step over a section with no rows, so on a new policy the two keys could not reach
`Paths` or `Kept out` at all — the tab said they were empty without letting anybody go and look. The cursor now parks on
the section's own empty line, and `policy_row()` answers `None` there, so a key that acts on "the row" cannot act on the
row that happened to be selected before. The step is by section index rather than by where sections start, which is also
why the old rule could not have been fixed in place: two empty sections start in the same place.

### D-177. The verdict, the sentence and the explanation

Deleted outright, not moved: the two-line verdict above the policy headings (added in 1.8.6 as the answer in English,
removed because the rows under it are the same answer five at a time), the sentence under the launcher's folder list
(added in 1.8.6 for O-4, removed because the key guide already names `o`), and the launcher settings screen's note that
its switches belong to the machine. What stayed, and had to: an empty folder list still says it is empty, because a blank
body cannot be told from a screen that failed to draw.

### Counting

517 tests, 0 failed. This release adds: the handoff's two-minute sentence, eight tests for the folder deletes against a
real disk, three more over the wire, one for a mode that cannot be loosened, one for a target under a protected grant,
and one for a link that is not followed. 506 → 517.

# Part 48 — the folder and nowhere else

Lending is gone in 1.9.0. It existed from 1.4.0: a folder outside the workspace could be handed to a session, read only,
under a name the agent could type (`@paperwork`). It was written carefully — its own policy row, its own refusal, its own
tab line — and it was still the wrong shape for this program, because it was the single place where *"one folder, and
nowhere else"* was not literally true. Every other guarantee is built for one root: the jail's real-path check, the
ignore list, the record. Lending meant each of those had a second case, and a second case in a guard is a second thing
to be wrong about.

### D-178. Removing a feature is not the same as deleting its code

Two of the three decisions in this removal are about people, not code.

**A policy file that says `lend` still loads.** Every folder someone opened with lending on has a `policy.json` with the
key in it, and there were three ways to answer that: refuse to load (an upgrade that breaks a working setup), ignore the
key (the file now says something untrue, silently), or load it, drop the key, rewrite the file, and say so once. The
third is taken. The sentence is one constant, printed on the Policy tab and on the command line, because a script is as
much a reader as a person:

> this folder's policy asked for lending, and lending was removed in 1.9.0: the row and the folder list are gone, and
> nothing outside the workspace is reachable. the file was rewritten without them

The import path does the same and puts it in `kept_mine`, since an export from another machine is the same situation with
a different file name.

**`--lend`, `proxtrace lend` and `proxtrace unlend` refuse out loud.** Not ignored, not a warning — a non-zero exit and
a sentence. A person who typed one of those believes a folder was handed over, and a program that says nothing leaves
them believing it. Silence is only safe when the thing that did not happen is invisible; this one would change what the
agent can reach.

### D-179. `@` goes back to being a character

The `@name` prefix was the jail's way of saying *"a lent folder"*. With the feature gone it would have meant nothing, so
a leading `@` is an ordinary character again — `@invoices/march.pdf` is a path inside the workspace, and legal. The
tests that used to prove `@` could only mean one thing now prove it means none: `@invoices/C:\Windows\win.ini` is
refused as an **alternate stream** rather than a drive letter (there is no lend for a drive to hide behind any more),
and a doubled separator in the middle is not "rooted in disguise", just a spelling of the same name. Both are in
`core/tests/jail.rs` under a name that says so.

The jail is one root again: one `contains_final`, one admit, no `is_lent`, no `LentReadOnly`, no second branch in the
tool-path check. Nothing was kept "in case".

### D-180. The field that is always empty

`/px1/self` had a `lent` list. It becomes `[]` in every session, and the temptation is to leave it there so no agent
breaks. It is not left there. The wire is a promise, and an always-empty promise is worse than an absent one: an agent
that reads `lent: []` learns the tool supports lending and has none today, which is a lie about tomorrow.

### Counting

502 tests, 0 failed. The removal deletes more than it adds: `core/tests/lending.rs` is gone entirely, the two lend tests
in `app/tests/edge.rs` are replaced by two about the refusal and the migration, and four tests are new elsewhere (the
policy file that loads and is rewritten, the export that is imported without it, the two jail spellings). 517 → 502,
and the drop is the point of the release.

# Part 49 — one act, one page, one key

1.10.0 is five notes the owner wrote in an afternoon, and they turn out to be one idea in five places: **the program was
making a person keep two things in their head at once.** Two tools for one intention, two pages' worth of sections on
one page, a cursor that had to be aimed at something invisible, four different keys for one verb, and a path that had to
be typed exactly. Each fix removes one of those pairs.

### D-181. A file and a folder are one delete, and the count is what is different

`fs.delete`, `fs.rmdir` and `fs.delete_tree` were not duplicates on the day they were written — a file, an empty folder
and a tree really are three amounts of damage, and 1.8.9 wrote each refusal to teach the difference. But the owner's
reading is the better one: a person does not want "a folder gone" to be a different tool from "a file gone", and the
guard that matters is not *which route was called* but **whether the caller said how much it believed was there**.

So there is one verb and the ceremony scales with the target. A file: bytes back. A folder: `expect`, the count from a
listing, checked by a walk before anything goes. A folder without `expect`: refused *with* the count it found, so the
failure mode is one extra round trip rather than one lost folder. `expect: 0` is an empty folder, and that is the whole
of the special case.

Three things did not get simpler with it, and all three were kept on purpose: one `delete.intent` line per file (a
record that says "a folder went" answers nothing), a symlink that stops the whole act rather than being followed, and a
walk that stops on a policy rule and names the path.

### D-182. The count moved; the ceremony stayed

`delete_tree`'s one genuinely new idea in 1.8.9 was that its mode **cannot** be `auto`: the capability can be allowed,
and the act can never happen while nobody is watching. Folding the tool away could have folded that away with it.

It did not. A request carrying `expect` is a request to take a folder, and it goes to the desk whatever the tool row
says — enforced at the gate, where requests arrive, rather than in a row that could only speak for all `fs.delete`
calls at once. A file deletion can still run unasked if the person allowed it; a tree cannot. That is the same sentence
as last release, said about a different thing.

### D-183. `PROTOCOL` was not bumped, and that is the decision

Removing two routes is a breaking change, and the reflex is to bump the protocol name so that an agent still calling
`/px1/fs/delete_tree` is refused by the version rather than by a 404. That reflex is wrong here: the header is checked
before anything else, so a bump refuses **every** agent — including one that only ever calls `fs.read` — over a header it
cannot negotiate. A 404 with a sentence that names the replacement is a smaller lie than locking out a session that was
working. The compatibility surface is `crates/core/src/wire.rs`, one constant, and the comment above it now says why it
still reads `px1`.

### D-184. Sections became pages, and the rail became a table of contents with pages

1.8.6 drew all four policy sections on one page and put a verdict above them, because the tab used to open on five rows
in a body with room for twenty-eight. Both halves of that have since been overtaken: the verdict was deleted in 1.8.9
(the rows are the answer), and the rail meanwhile grew `(empty)` labels, so the tab was showing everything to answer a
question the rail already answered — while putting four headings and four rules between a person and the row they came
to change.

Pages it is, through the same `sectioned` shape Settings uses, which also means `heading()` — the section's name and the
sentence about what it is for — is drawn on the Policy tab for the first time since 1.8.6. The two decisions inside it:

- **The arrows stay inside the page.** A cursor that walked off the bottom of one page onto the top of another would
  change what is on screen while the person was still pressing a movement key.
- **Each page remembers its row**, so `]` and `[` are a round trip rather than a reset.

### D-185. `Enter` is the verb, and the cycle goes stricter first

Every list in the window had its own key: `R`/`W` for a path's flags, `A`/`S`/`D` for a tool's mode, `P`/`M`/`S`/`A` for
the Settings switches, `Enter` for a capability. Four verbs for "change the thing in front of me". `Enter` now does all
of them, and the letters stay because the guides name them and O-13 says the guides do not change.

Two cycles had to be chosen rather than left to taste:

- a path row goes *read and write → read only → write only → back*, and **never through "neither"**: neither is not a
  rule, it is a row that should not exist, and `x` is the key that removes rows. A cycle through it would delete the row
  it was cycling.
- a tool mode goes `auto → ask → deny → auto` — **stricter first**. The natural reading of "cycle" would put `auto` one
  press from `deny`, i.e. one accidental `Enter` could make a program run unasked. Going stricter first means a single
  press can only ever make a tool ask, and a second can make it refuse.

And a row that cannot change says where the thing *is* acted on (the session id is copied with `c`, a key is typed with
`k`) instead of swallowing the key. A fact row that did nothing quietly would be indistinguishable from a broken key.

### Counting

509 tests, 0 failed. The delete merge trades three sets of tests for one sharper set (the `folders` kernel tests are
rewritten around `expect`, the server's two folder tests become one plus the "a folder asks even when the row says
`auto`" test), the window batch adds six, and the picker adds none because it is the same function it always was. 502 →
509, and the tools count went 12 → 10.

## Part 49a — the rule that was written as the only rule (1.11.0)

### D-186. A paged tab is not every tab

1.10.0 taught the arrow keys to stay inside the page they are on, and wrote that as the handler rather than as a case
inside it. The handler asks `active_page()` where a page begins and ends, and `active_page()` is built on the thing that
names sections — which Session and Tools do not have. Both arrows therefore did nothing on the two tabs that never asked
for pages, and on Tools that meant `a` and `x` had no reachable target: the exact fault O-15 had just fixed the
visibility of, one release later, through a different door.

The fix is two `match` arms and a sentence. The lesson is the shape: a rule introduced for one kind of screen gets
written as *the* rule for the shared handler, and the screens it does not describe go quiet instead of falling back. The
test that catches it is three lines and was written after the report rather than before — `the_arrows_move_on_the_two_tabs_that_have_no_sections`, which also asserts the cursor stops at the end of the list, because "did nothing" and
"nothing to do" have to be distinguishable.


## Part 50 — the window stops talking about what it can see (1.11.0)

### D-187. A line that only reports the visible has nothing to say, however short

The instruction was *"de ai ify the app"*, and it arrived attached to a specific complaint about the footer. That is the
useful kind of report: not "make it less wordy" but *this* line, *this* text.

Two faults, one shape. The Settings body drew a key guide one row above the footer's key guide — two answers to "what
does this key do", stacked, disagreeing. And the footer, whenever anything happened, replaced the keys with a sentence
describing what had just visibly changed: a folder read again, a switch flipped, a dialog cancelled, a page turned. The
second fault is the one that reads as generated, and it is not a length problem: *the tools folder was read again.* is
nine words and still wrong, because the answer is on the screen twice already.

So the rule is a scope rule, not a style rule. **The bottom line carries what to type next, or why the last key did
nothing. Nothing else gets on it.** A success is silent. A cancellation is silent. A page turn is silent — the page has
a heading and a sentence at its top, which is where a person is already looking.

The exception is worth stating because it looks like a contradiction: **a no-op speaks.** Pressing a key whose target is
not there leaves the frame identical, and silence there is indistinguishable from a dead key — which is exactly the
fault O-19 recorded one day earlier, from the other direction. So refusals stay, as fragments: `not a switch`, `no rows
in this section`, `outside this workspace`. Lowercase, no full stop, no sentence that explains itself.

The same rule has a rendering half. Keys are named **once**, in the footer, where they are always in the same place; a
body never repeats them. Facts that are not keys — `Limits:` on Tools, `▾ 5 more lines` on Policy — are untouched, since
they say things the frame cannot.

## Part 51 — the files a person edits become YAML (1.11.0)

### D-188. A format change is a promise to the files that already exist

Four files change format and the record does not. `settings`, `opened`, `policy` and `paired` become YAML; the audit
chain stays one JSON object per line, because YAML has no line: one entry can span fifty, and a crash mid-write would
leave something that cannot be told from a valid entry, which is the one property the record exists to have.

The crate is `serde_norway` — a maintained continuation of the archived `serde_yaml` API, rather than `serde_yml`
(provenance publicly questioned) or `yaml-rust2` (no serde layer). In a program whose argument is that its dependencies
have been read, choosing a parser is a trust decision and not a convenience.

The part that needed deciding was not the format but the upgrade. Three options were on the table:

1. **Refuse a JSON file** and tell the person to convert it by hand. Honest, and it stops a working setup dead on the
   one morning they wanted to get some work done.
2. **Read the JSON, write the YAML, leave both files there.** Friendly, and a trap: the old file is inert, so somebody
   edits the one with the familiar name, watches nothing happen, and concludes the program is broken.
3. **Read it, write the YAML, and rename the old file to `.migrated`.** Nothing disappears; nothing pretends to be
   live; the name says what happened.

The third. The rename is the only unfriendly-looking part and the only honest one: a file that cannot be mistaken for
the live file is worth more than a file that merely still exists.

The conversion happens **at load, not at first save**, and is said **once** — on the line a person reads and as one
`config.migrated` entry in the record, written through the chain (`Kernel::note`) before the server listens, so the
record still verifies end to end. A program that moves somebody's files in silence is worse than one that keeps the
wrong format; and a program that says it twice is a program nobody believes the third time.

Deleting the `.migrated` file is scheduled for 1.12.0 — one full release in which every machine that upgrades has had
the chance to convert. That deadline is written here rather than remembered because the whole migration is worthless if
the leftovers stay forever.

## Part 52 — a document is not compiled (1.11.0)

### D-189. The note is generated, so its facts have to be gathered rather than written

The note handed to an agent told it that a refused path answers `px1.jail.escape`. That code does not exist. It was
found by pairing a real agent with the running program and asking for `../../` — thirty seconds of use, after a written
review that read the same file and did not catch it, because a sentence in a string literal has no type.

The constant it came from, `codes::JAIL_REFUSED = "px1.jail"`, was itself dead: the jail never answers with a family
name, only with a reason. So one dead constant produced one dead code, in the one document whose closing promise is that
a code is the whole answer.

The rule this leaves: **anything the program tells an agent about itself is gathered from the thing that decides it**,
not typed beside it. The note names `RefusalKind::ALL` now, and a test parses every `px1.` token out of the generated
text and asks the build whether it can send that code. A list written twice drifts twice; a list read from its source
cannot.

The constant is deleted rather than used, because making a dead name true by starting to send it would have been the
wrong direction: it was the *description* that was wrong, not the behaviour.

## Part 53 — waiting, and what a window says while it waits (1.12.0)

### D-190. A wait is a place, not a hint

Two waits in this program are long enough to look like a hang: a 55 MB tunnel helper, and the program itself. Both used
to be a sentence on the line above the keys — *"fetching, about 55 MB"* — which is the same line a keystroke lands on,
the same line that ages out after six seconds, and the same line that says what just happened. A sentence in that place
is a promise that something is happening, with no evidence.

So a wait gets a bar, and the bar gets a slot of its own (`View.busy`). Three rules fell out of building it:

1. **A bar without a denominator is a bar that lies.** Cloudflare's release arrives through a redirect chain that does
   not always say the size. When there is no total the bar fills by nothing and shows bytes — `41 MB` — because `41%`
   of an unknown whole is a number somebody made up.
2. **It does not age.** The hint line is a moment by design: six seconds and the keys come back. A download is not a
   moment, and a bar that vanishes while the work continues teaches people to distrust the bar.
3. **The ask outranks it.** An agent held is a person who must answer; a download can wait one frame. Two things on
   one line, one precedence, decided rather than discovered.

The download itself moved off the window's thread for the same reason. A frozen window and a working download look
identical to the person watching, and only one of them is acceptable.

### D-191. After the swap, ask the smaller question

The old flow ended with *"installed. close and open the window to run it"* — an instruction to go and do something the
program could do. The new one asks **`y` closes this window and opens it; any other key keeps working**, because at
that point the program on disk is already the new one and the only open question is whether to interrupt what the
person is doing.

`y` starts the new program and ends this window, so there are never two windows open on one session — the whole promise
of the app is that a session ends when its window does. Every other key keeps the running program, says so, and the new
version opens next time, which is what would have happened anyway. A launch that fails does not close the window that
still works: the installed copy is on disk either way, and a program that quits on the strength of a failed `spawn` has
left the person with nothing.

### D-192. A no-op speaks when the screen is unchanged, and not when the answer is already drawn

O-20 said a key that does nothing must say why, because silence is indistinguishable from a dead key. O-22 found the
edge of that rule: `]` on the last section said *"no section that way"* under a rail that shows four sections with the
last one lit — the answer was already on the screen, at the place the person is looking.

The rule survives, sharpened: **a no-op speaks when the frame is identical afterwards.** Here it is not identical; the
rail is the evidence. That distinction is what was missing from the version of the rule that produced the sentence.

## Part 54 — the release key (2.0.0)

### D-193. The machine that builds cannot sign

A release key on the build machine is a release key that signs whatever the build machine can be made to build. So the
private half is not in this repository, not in a workflow secret, and not reachable from the workflow at all: GitHub
produces `proxtrace.exe`, `proxtrace.zip` and two hashes; a person holding the key then signs a manifest and uploads it.

The cost is real and is paid every release: there is a window in which the release exists and 2.0.0+ machines will not
install it, because the manifest is not there yet. It is the right way round — a release that is briefly unavailable is
a nuisance, a release signed by something that got into CI is the end of the update path.

The second cost: **there is one key file and losing it means a rotation** (O-26). The keypair's fingerprint is written
into the source, the notes and the release body precisely so that losing custody is noticed rather than papered over.

### D-194. Two statements, not one

A helper pin and a program manifest are the same shape — a version and a hash — and were signed by the same code with
the same first line (`proxtrace-tunnel-v1`). Same key, same statement shape, two meanings: an invitation for one to be
read as the other.

So there are two domains now. `proxtrace-tunnel-v1` is a claim about a cloudflared release; `proxtrace-update-v1` is a
claim about Proxtrace itself. The test that matters signs one and demands the other be refused, because a domain nobody
tests is a domain that quietly regresses to "almost the same string".

### D-195. A signature names a version, and the version has to be the release's

The manifest is checked against the version of the release it was published in, not only against the key. Without that
check, a genuinely signed manifest about 1.0.0 could be served in the 2.0.0 release slot and the app would install
1.0.0 — with a valid signature, because it *is* a valid signature, of the wrong sentence for that address.

### D-196. The pin is checked before the swap and written after it

Two failures look alike and are not. Checking the pin *before* replacing anything is what makes a stranger's release a
refusal; writing the pin *after* a successful swap is what stops a half-finished update from convincing this machine
that it has seen a key it never ran. So the order is: signature, version, hash, pin comparison, swap, then remember.

The pin lives in the app's own folder and not in the workspace, for the reason `keys` has always given: an agent can
write to the workspace.

## Part 55 — the tool pack (2.1.0)

### D-197. exec is admitted, and the reason it was refused is kept

§8.1 said `exec.pwsh` was "not built, and not planned", because an agent that can run PowerShell inside the folder can
leave the folder. 2.1.0 ships it. Both halves of that are worth recording, because the second does not undo the first.

The reason was correct and is written into the tool's own manifest summary, into the question the window asks, and into
the answer the agent gets back: *this ran with your rights and could reach outside the workspace*. What changed is not
the analysis, it is what the app does with it. The folder line is kept by the app's own file operations, which is where
it was always kept; a shell is the operation that opts out, and the choice was between an app that says so in one line
and an agent that gets a person to run `pwsh` by hand in a terminal with none of the record.

What makes it a decision rather than a hole: every call stops at the window (`tools.call` is `ask`), the question names
the command, the environment is whitelisted, and `pwsh` is its own program so approving it does not approve `edit`.

### D-198. A curated runner, because the argv is the whole argument

`run` takes one of four words. The program and its arguments come from a table in the tool's own source, chosen by what
kind of project is in the folder. Nothing a model says becomes part of a command line.

That is the difference between this and a shell, and it is the difference that matters: a shell gives the agent
authority it was never granted, and a runner gives it four named acts. The catching-up — that `cargo test` runs the
project's code, which runs with the person's rights — is why `run` declares `write` and asks first.

### D-199. `pull` and `push` are two programs, not one with two commands

Access is a property of a tool, not of a command. One program holding both directions would have declared `write` and
then a read-only session could not pull a file out, which is the one thing a read-only session should be able to do.
Two programs, two hashes, two permission rows. The cost is two approvals for one idea; the benefit is that a folder
somebody opened read-only can still hand files over.

The direction, written down because it is the thing people get backwards: **pull** = machine's workspace → agent,
**push** = agent → machine's workspace.

### D-200. Every write is a compare-and-swap, and the hash comes back

An agent that writes a file from memory is an agent that can silently delete a change somebody else made between the
read and the write. So the writing tools take `expect` — the blake3 the file had when it was read — and refuse when it
does not match, and every write returns the hash it produced, so a chain of edits can prove it saw each state.

`expect` is optional, because requiring it would make creating a file impossible. Where it is absent, the rule becomes
that a file which already exists needs `overwrite` instead: the two ways of being sure are both one word, and neither is
a silent default.

### D-201. A screenshot is authority, and it is small enough to grant

The screen is not part of the folder. A capture is every window, every message, whatever was open — and it lands in a
folder an agent reads. That is real, and it is smaller than a shell, so it is its own tool with its own line in its
manifest rather than a command on one of the others.

It always writes inside the workspace, which is the part of the promise that can be kept, and the answer carries the
dimensions read out of the PNG header: a screenshot that "worked" and produced an empty image is something an agent
will otherwise describe confidently to somebody who cannot see it.

## Part 56 — one row per tool, and a gate that asks by name (2.1.2)

### D-202. A tool call is judged by the tool's name, not by the route

The question *"why do i not see them in policy?"* had two answers stacked on each other, and the second one was the
worse one.

The first was that `ToolPerms::rows()` listed the fixed built-ins and the rows somebody had changed, and nothing else.
A row existed only once a mode had been set, and a mode could only be set on a row that was shown. So the six tools
that shipped in 2.1.0 were not mis-sorted or cut off below the fold: they were absent, and the only way to make one
appear was to change a mode on it, which was not possible. A list that shows what you have configured is a settings
file; a list that shows what is in force is a policy tab, and the tab was the first kind while claiming to be the
second.

The second was that every program arrived on `/px1/tools/call`, so every program was judged by the row named
`tools.call`. Per-tool rows would have been a decoration under that: `pwsh: deny` and `find: auto` in the same list,
with one answer for both. So the gate now reads the `tool` field out of the request body and asks about that name.
`tools.call` keeps its meaning as the catch-all, because that is what the folders which already contain it decided:
"no tool runs unasked" must not decay into "the ones nobody listed run unasked" on upgrade.

The reason this is a decision and not a bug fix is the shape of it. A permission list is only worth the specificity
of its keys, and the keys here were a route — an implementation detail of how a tool is invoked — rather than a
subject. Naming the subject is what makes "this one, not that one" sayable at all.

### D-203. The default is the manifest's own word, and nothing else

A registered tool's row is seeded from its manifest's `access`: `read` starts at `auto`, `write` starts at `ask`. No
third table of names in the permission code, no `if name == "pwsh"`. The manifest already had to say whether a tool
reads or writes — it is what the tool host checks before it starts one — so a second opinion in `perm.rs` would be a
second thing to keep true, and the two would drift on the day somebody added the eighth tool.

Registration happens where the tools are started, from the manifests the host actually loaded, so the tab lists what
this session has rather than what a build was compiled with. A tool nobody approved is not running and therefore has
no row, which is right: there is nothing to decide about a program that was never started.

### D-204. "Set back to the default" now means "back to what it would do anyway"

`set()` used to forget a row when the value equalled the tool's own default. With a catch-all in force that is wrong:
if `tools.call` is `deny` and somebody sets `find` to `auto`, forgetting the row would silently re-deny `find`,
because the default it was compared against was not the answer it would actually get. The comparison is now against
what the tool would do with no row of its own — computed by removing the row and asking — so a change to `auto` under
a `deny` catch-all is stored, and a change to `auto` with no catch-all still leaves the file as clean as it was.

This is one line different and it is the difference between a setting and an illusion.

## Part 57 — the other side of the connection (2.2.0)

### D-205. An admission lasts one run, and the name is the only thing left behind

A folder remembered the agent it had admitted, and the file was read back on the next start. That is a reasonable
thing for a settings file to do and the wrong thing for a permission to do: the person who reopened yesterday's
workspace did not decide to let anybody in today, and nothing on the screen said anybody was in. The way back was `F`,
which works exactly once — the once where somebody already knows it exists.

So the room starts empty, every run, and the file that used to say "this agent may come back" now says only "this is
who was here last". That distinction is the whole decision: the *name* is useful, because the note handed to the next
agent can say "you have been here before and the session id has changed", which is the sentence that saves a returning
agent the twenty minutes it would otherwise spend on a `401` it cannot explain. The *public key* in the same file was
never the problem either — but a file that looks like an admission is a file somebody will wire back into the decision
one day, so it is deleted at the first write and `last-agent.yaml` holds a name and nothing else.

The cost is a paste per run, and it is deliberately taken. A ritual that is visible beats a convenience that depends
on knowing a key. The startup line says `pairing: unpaired, as every run starts; NAME was here last time and has to
ask again` — not `paired:` — because the word a person greps for should not be the word that claims somebody is in.

### D-206. A shell call must say what it does, and the refusal comes before the question

`pwsh` asks every time, which is the right default and not enough on its own: the person being asked was shown
`run pwsh: Get-ChildItem ..\..` and left to work out what that does. An ask that requires the person to do the
thinking is an ask that trains them to press `y`.

So `explain` is required, and the refusal happens *before* the desk is asked rather than after: `px1.pwsh.no_explanation`
goes back to the agent with the argument named, and nobody is interrupted. The tool refuses the same thing with the
same code when it is called by hand, and the manifest marks the argument required so an agent that reads the tool once
knows before it calls. Three places, one word — an agent that reads the code once has read the rule.

The question shows both: the command, then `it says: …`. The second line is labelled as the agent's claim because that
is exactly what it is; the app has not checked it, cannot, and should not appear to have. The claim is the agent's
words on the wire, carried through untouched apart from being made one line and bounded.

### D-207. Say what is signed, or the note is a riddle

Every request is signed. That sentence was true, was in the handoff note, and left an agent with no move: the canonical
string lived only in `auth::canonical`, in Rust, on the other machine. The agent's choices were to guess or to ask the
person, and the person cannot answer either.

`proxtrace guide` is the answer in prose and `clients/proxtrace_agent.py` is the answer as a program. Both, not one:
a document with no implementation drifts from the code, and an implementation with no document is a thing the person
looking over the agent's shoulder cannot check. The client is deliberately one file with one dependency — Ed25519 is
the RFC 8032 reference in sixty lines rather than a second package — because the friction of installing things is
measured in agents that give up and read instead, and reading was the thing that was failing.

The test that keeps them honest does not check that the client does what the client says. It pairs the shipped client
with the real program through the real signing code and reads a file back: any drift in the canonical string, the
base64, the headers or the key derivation turns it red. It skips — out loud, with the reason — on machines without
python or `blake3`, because a test that fails for a reason that is not about the code is a test that gets muted.

### D-208. The two documents share one list of codes

O-21 established that a note telling an agent to act on a code the program never sends is a note that sends the agent
looking for a refusal that never comes, and fixed it for one document. There are two now, so `wire::codes::ALL` exists
as the single list both are checked against: a code added to the module and not to the list fails the documents' tests,
and a document naming a code that is not in the list fails the same way.

## Part 58 — the documents, and the one thing they can do that a promise cannot (2.2.1)

### D-209. A trust page is a list of claims that can be falsified, not an assurance

The request was to document the program so people would trust it, and the temptation is obvious: a page that says it is
safe, in a confident voice, with a heading. That page would be worth nothing, because every piece of malware on a
machine arrived with a paragraph about how it was fine, and because a reader who believes an assurance has learned
nothing they can check.

So `docs/TRUST.md` is written the other way round. It says what runs, in five lines; what the program asks for and what
it never asks for, each with the command that would catch it lying; and then ten claims a person can falsify in an
afternoon with Process Monitor, `Get-NetTCPConnection` and the record file. It also says, in the same voice, that the
tunnel plus PowerShell plus a screen capture is exactly what a remote-access trojan looks like, and that a heuristic
guessing "malware" from that is a reasonable guess about an unsigned binary from one author. The answer it offers is not
"add an exclusion"; it is "verify the hash, or run it in a VM".

The section that matters most is the one naming the three genuinely dangerous capabilities — the shell, the screenshot,
the fact that a tool is a program with your rights — and saying which file to delete for each. A document that will not
tell a reader how to turn off the part that could hurt them is a brochure.

### D-210. Documentation is an artifact, so it is checked like one

A document is a claim about code, and a claim nobody checks is wrong within a year. This project already learned that
the hard way (O-21: a note telling agents to act on `px1.jail.escape`, which no build has ever sent), and the lesson was
in a test for one generated note. There are now ten documents, so the lesson is a test for all of them
(`crates/app/tests/docs.rs`):

- every link resolves;
- every path a document names as code exists;
- every tool that is built is described in `docs/TOOLS.md`;
- every `px1.` code any document names is a string literal in the source — with the source scanned at test time rather
  than a table copied into the test, because a table copied into a test drifts exactly like a table in a document;
- the release-key fingerprint the documents quote is the one `proxtrace key` prints, read by running the binary.

That last one is the shape worth keeping: the documents and the program are checked against each other, not against a
transcription of each other.

### D-211. What the documents deliberately say about themselves

Three sentences were written into the set because leaving them out would have made the rest of it dishonest:

1. **`spec/RED-TEAM.md` is a program, largely unimplemented**, and its coverage checker has been broken and out of CI for
   long enough that nobody noticed. `docs/ADVERSARIAL-TESTING.md` says so, with the error message, and O-31 records what
   reviving it would take. A security page that inherited that document's promise ("every artifact has an adversary")
   without inheriting its implementation would be the most damaging page in the repository.
2. **There has been no outside audit.** One author, no pentest, no professional review. That sentence is on the trust
   page and on the security page, in bold, because it is the single most useful thing a reader can know.
3. **The trademark is asserted by use and is not registered.** `TRADEMARK.md` says it in its first line, explains why
   ™ and not ®, and separates the code licence (MIT/Apache-2.0, which grants everything) from the name (which it does
   not). Registering a mark is a legal step with a fee and an attorney, and a repository cannot take it; pretending
   otherwise in the document would be a lie with a paper trail.

### D-212. One name rule for forks, and the reason it is not vanity

`TRADEMARK.md` asks a modified build distributed to others to carry its own name while saying it is derived from
Proxtrace. The reason is not ownership of a word: the entire project is an argument about what its guarantees are worth,
and a modified build keeping the name is a build whose behaviour will be held against guarantees it does not keep. That
is also why the nominative uses are spelled out generously — saying, describing, teaching, criticising, forking, and
naming a dependency after what it talks to are all allowed without asking.

## Part 59 — the community files, written for this project rather than in general (2.2.1)

### D-213. A code of conduct that says what this project needs, not what the template says

`CODE_OF_CONDUCT.md` is based on the Contributor Covenant 2.1 and says where it departs from it. Three departures, each
because the ordinary text is insufficient for a program whose subject is other people's files:

1. **Criticism of the security posture is explicitly a contribution.** A conduct document written for a mailing list can
   be read to forbid bluntness. Here bluntness about a broken guarantee is the most valuable thing anybody can send, so
   the document says so before it says anything about tone, and the scope section excludes criticism of the code, the
   design and the documentation from its own reach.
2. **Overstating what the program defends is a conduct matter, not a style matter.** Every claim in this repository is
   load bearing: the trust page is a list of falsifiable claims and the security page publishes what is not defended.
   One contributor writing "makes Proxtrace secure" in a README undoes work that took a month, in a sentence.
3. **Sending somebody an unread program to run is not acceptable here.** "Just run this and tell me if it works" is the
   exact failure this project exists to prevent, and it is not a thing a contributor gets to do in its name.

The document also states its own limitation in a section of its own: one maintainer, no committee, no appeal above them.
A conduct policy that implies a body that does not exist protects nobody and misleads everybody.

### D-214. Contributing is written as the constraints, because the constraints are the project

`CONTRIBUTING.md` leads with four rules that are not negotiable — the folder line holds, `session.jsonl` stays JSONL,
every capability is visible in the policy, and the two ruled-out features stay ruled out — rather than with a code of
style. That ordering is deliberate: a contributor can adjust their formatting in review, and cannot adjust a boundary
the program's whole argument depends on after the fact.

It also records the operational facts that have cost this project time, so they cost it once: a warning is a failure
(`-D warnings`, and Linux green is not Windows green); `proxtrace-app` has no lib target so `cargo test -p` is not
enough; `crates/app/tests/app.rs` cannot reach `paths`; nothing in `process::run` may pipe a child's output. And it says
that CI does not gate clippy or rustfmt — that is a gap rather than a policy, and saying so is better than letting a
contributor infer a standard the build does not hold them to.

### D-215. Issue forms that route a security report away from the tracker

Four forms: something is wrong, a change to behaviour, a tool or a client, and a chooser. Every one of them says that a
security problem belongs in the private advisory instead, and the chooser puts that link above the forms, because the
first thing a stranger does with a suspicion is look for the nearest box to type in. The bug form asks for the refusal
code rather than a description, because a `px1.…` code is a reproduction and "it did not work" is not.

A test enforces the routing: every file in `.github/ISSUE_TEMPLATE/` has to mention `SECURITY.md`, and the chooser has
to link the advisory. That is the smallest possible guard against the most expensive possible mistake — a public issue
with a working exploit in it.

## Part 60 — the vet (2.2.6)

### D-216. Pins, attributes, and the difference between a cleanup and a rewrite

The vet that produced [`AUDIT.md`](AUDIT.md) found no secret in 1 329 objects of history, no `panic!` outside a test
module, no `TODO`, and no `unwrap` in the file that turns untrusted bytes into decisions. It also found a dead wrapper
kept alive by an `#[allow]`, a README sentence that had been false for one release, a header missing from a table, three
workflows trusting a moving tag, and a `.git` that had never been collected.

Every one of those is fixed in a way that leaves the argument intact: the dead function is gone rather than silenced, the
false sentence is replaced rather than softened, the missing header is added with the sentence that says what it is *not*
(a signature covers six headers, not seven), and the actions are pinned to commits with the release named beside them so
the diff of a bump says what it is. What the vet deliberately did not do is rewrite history, squash commits, tidy the raw
notes, or restructure a nine-argument constructor to quiet a lint. A cleanup that changes what the record says is not a
cleanup, it is a forgery with good intentions.

### D-217. Pinning is a promise to move the pin

An action pinned to a commit is safer than one pinned to a branch only for as long as somebody moves it. Left alone, a
pin is a slower way of going stale — the same dependency, one year older, and now nobody remembers why it was frozen.
`.github/dependabot.yml` therefore proposes the moves weekly for both `cargo` and `github-actions`, grouped so a week of
patch bumps is one review. The alternative — trusting `@v7` and taking whatever it points at tomorrow — is what this
project does not do anywhere else, and the workflows were the one place it still did.

### D-218. The gap the vet could not close is written down rather than papered over

There is no `clippy` gate and no `rustfmt` gate, and the environment the vet ran in has neither component installed, so
adding one would have meant shipping a check nobody had seen pass. It is O-37, with the order of work spelled out and
with the reason it matters stated in this project's terms: `rustc` catches unused code, and does not catch a `&PathBuf`
where `&Path` will do, a `clone` of a `Copy` type, or an `unwrap` after a check that already happened. None of those is a
security bug. Together they are what makes a codebase tiring to read, and this program's whole claim rests on being
readable.

## Part 61 — the mark (2.2.7)

### D-219. The letters come from a typeface, and the resulting paths are the asset

The first attempt drew P and T out of rectangles on a 256 grid. It was consistent, it was reproducible, and it looked
exactly like what it was: geometry pretending to be type. The second attempt extracts the outlines of `P` and `T` from
**Liberation Sans Bold** with fontTools and bakes them into the path data.

Three consequences, all of them deliberate:

- **No font is needed to render or build.** The `.svg`, the `.png` and the `.ico` carry glyph outlines, not text. A
  release machine with no fonts installed produces the same icon.
- **`build_icon.py` is committed** even though `fontTools`, Pillow and ImageMagick are needed to run it: the mark should be
  adjustable by whoever maintains it, not a picture that arrived one afternoon. None of those tools are needed to build
  the *program*.
- **The licence is stated here** because outlines from a font end up in a shipped artefact. Liberation Sans is under the
  SIL Open Font License, which permits embedding and derivative works and does not extend to the mark itself; DejaVu,
  Nimbus and FreeSans were tried and are noted in the script's history for the same reason.

### D-220. Two sizes of the mark, and honesty about why

An icon that is one drawing scaled to every size is an icon that is wrong at one end of the range. So there are two:

- the full mark from 32 px up — bar, bowl, cube, counter;
- a frame for 16, 20 and 24 px with **no cube** and a cap height four units larger, because the letters no longer share
  the square with anything.

At 16 px the cube is two pixels of grey in the corner and it takes the T's foot with it; the counter of the P is one dark
pixel and reads as a hole only because the strokes around it are thick. The silhouette is what has to survive, and it
does. Rasterising is done once at 1024 px and reduced with Lanczos for every frame, because ImageMagick's own 16 px
output is hard-aliased and hand-tuning eight frames is a maintenance problem for a mark that should not change.

### D-221. A resource is not a build log line

`build.rs` asks for an icon and prints nothing when it succeeds, so "the build passed" says nothing about whether the
binary carries one. It did not, for the whole 2.x line, and nobody noticed because nothing checked. `check_icon.py` now
reads the PE, walks the resource directory and prints the icon group's frames — and it was validated the only way that
counts: against the 2.2.6 executable, where it correctly reports that there is no resource directory at all.

The same shape as O-35 and O-36: a step that only runs at release time, and a claim ("the icon is in there") that
nothing verified. This project keeps learning that lesson in public, which is at least cheaper than learning it privately.

### D-222. `ui/` is gone, and what that costs

The folder held `tui-mockup.html`, the interactive page the terminal window was designed on before it was drawn in cells.
It is deleted, on instruction, along with the icon work-in-progress that lived beside it; the icon moved to `assets/`,
where the rest of the repository's artefacts are.

The cost is real and is written into O-32: the terminal UI is now the one part of the program that a reader cannot see
without running it or reading `crates/screen`. The mockup was not documentation in the checked sense — nothing verified
it — but it was the only picture of the window. If a page for the UI is ever written, it belongs in `docs/`, where a test
can hold it to the code.
