> **Harness Arena-first** : reprise en un appel, checkpoints persistants, pause propre entre les tours, fichiers de sortie contrôlés et nouveau Mission Control. [Utilisation et garanties réelles](docs/ARENA-HARNESS.md). Aucun réveil automatique de conversation ni partage bureau fictif.

> **Nouveau parcours simple Multi-agents** : ouvrir Proxtrace → Multi-agents → choisir un dossier → Ajouter un agent. L’archive Windows complète embarque le composant : aucun Python à installer sur le PC. [Guide sans programmation](docs/MULTI-AGENTS-SIMPLE.md) · [Validation et limites](docs/MULTI-AGENTS-SIMPLE-VALIDATION.md).

> **Multi-agents (optionnel)** : orchestrateur local signé, identités et permissions séparées, tâches/tentatives, résultats persistés et ressources exclusives. Tranche dossier read/create réellement testée à sept clients ; commandes/bureau/navigateur multi-agents non exposés. [Lancer deux puis sept agents](docs/MULTI-AGENTS.md) · [Validation et limites Arena](docs/MULTI-AGENTS-VALIDATION.md).

> **Suite des capacités agent** : navigateur conservé entre plusieurs tours dans un job révocable, observation/action UIA dans un worker borné, export volontaire du carnet. [Guide actuel et limites](docs/NEXT-STAGE.md). Le courtier UAC reste non livré.

> **Poste de contrôle agent Windows (évolution de branche)** : `/setup` guide les accès, `/dashboard` montre la session et `/recap` distingue les états vérifiés des effets inconnus. Mode `full` automatique explicitement confirmé, bureau DPI/fenêtres/focus et missions navigateur Playwright optionnelles. Aucun administrateur implicite. [Essayer le produit et connaître ses limites](docs/PRODUCT-LAB.md).

> **Interface terminal conversationnelle** : l’ouverture interactive dispose d’une saisie, de commandes `/help`, `/status`, `/permissions`, `/journal`, et d’un transport de messages signé optionnel `chat-v1`. Aucun modèle ni lien automatique vers un service d’agent n’est intégré. Voir [utilisation, raccourcis et limites](docs/TERMINAL-CHAT.md).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo.svg">
  <img src="assets/logo-256.png" alt="Proxtrace" width="96" height="96" align="right">
</picture>

# Proxtrace

**Lends your machine to an agent, and writes down every act before it happens.**

Proxtrace is a Windows-only Rust program that publishes one folder from your machine over a Cloudflare Quick
Tunnel, so an agent (Arena, Claude Code, Codex, anything that speaks HTTP) can read, write and search inside it,
and nothing else **by default**. Explicit temporary PC grants can widen this to account-level execution and desktop control; see the product guide above.

You stay the gatekeeper. One session, one agent, one tunnel, and the admission is per folder. An agent is admitted
only after you read a pairing code to it, every request after that is signed and replay-protected, every act is
recorded before it happens and the record is written outside the folder, and tracked jobs are terminated when you close the window. Past effects and delegated external processes are not universally reversible.

**Opening the program is the way in.** Double-click it and you get a window of folders: the ones this machine has
opened before with the last one already selected, and a line at the top for making a new one. Enter opens the folder
under the cursor, `n` makes a folder and opens it, `x` takes one off the list without touching it, `q` quits. When a
session ends you come back to that list instead of back to a command prompt. Drag a folder onto the program and it
opens that one; nothing else about it needs typing.

The commands are still there for a terminal, a script or a colleague's machine. `proxtrace --workspace DIR` draws the
same window with the folder named up front: four tabs, the session on one of them, the pairing code on another.
`proxtrace serve --workspace DIR` does the same work and prints one line per fact, for a machine with no terminal.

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
audit: C:\Users\you\AppData\Roaming\proxtrace\audit\7f3c19a04b2e15d8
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
- Every act is **recorded before it happens**, in a hash chain kept outside the folder. Nothing is taken back
  afterwards: the record says what happened, including what it destroyed.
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

2.2.9. All six phases are built, the whole suite passes on Linux and Windows with a warning treated as a failure, one
more test is opt-in because it needs the internet, and the app runs.

**Works today.** A folder is opened and jailed, with ignore patterns and folders lent to one session. An agent
pairs with a code you read out, and is refused until it does. Signed, replay-protected requests read, list,
write and delete inside the folder. The audit chain is written before each act, flushed, and still verifies when the
privacy setting has taken the secrets out of it — and it is one chain per folder, so two folders never interleave.
Remembered agents are per folder too: being admitted to the folder you opened yesterday says nothing about the one you
open today. The policy is a file per folder, editable from the screen or from `proxtrace policy`, exportable and
importable whole. A tool is
a separate program under a deadline, a job object and an approval list: nothing starts until you approve that
exact file by its hash. Installs and updates are on their own chain.

**Opened by clicking.** With no arguments and a terminal the program shows the folders it knows and one line for
making a new one, and comes back to that list when a session ends. That list also opens a folder through the system's
own picker, edits this machine's settings without opening anything, and deletes a folder outright — the folder and
everything in it, with a word typed first, because there is no undo for that. A folder named on the command line joins the same
list, so the window and the flags never disagree about which folders exist. Without a terminal it prints the shortest
command and exits.

**Nothing joins on a correct code alone.** A code proves an agent holds the key it named; it does not prove that
anybody wants that agent in this folder right now. By default the proof stops at the desk and waits for a person, and a
refusal makes the agent pair from the beginning. `Admission` in Settings, or `"pairing": "auto"` in the settings file,
is the one place that is turned off.

**Settings and policy are four sections each, down the left.** Settings was one list of twelve switches that did not
belong together, and policy was one list of capabilities, paths, patterns and tools that grew until the part somebody
came to change was off the bottom. Both are now vertical sections with a rail down the left: `[` and `]` step between
them, the arrows still walk every row, and each section names its own keys. An empty section says so on the rail.

**A tool row opens.** Enter on a tool shows what the one line could not hold: the whole hash the file has now, the hash
that was approved and when, what a change since then means, and what each capability in its column lets it do.

**What a tool may spend is now a number, not a default.** A session's tools run inside a ceiling that belongs to the
machine: a gibibyte a process, two altogether, half the processor, thirty two processes, thirty seconds a call. The
first four are told to Windows through a job object, so they hold whether or not the window is being watched; the
deadline is the app's. Every place that starts a child uses them — a session's tools, a program being described, a
program being approved, `proxtrace tool` on the command line, and the tunnel helper — and the Tools tab says so in one
line. A tool may ask for a longer call in its own manifest with `timeout_ms`: ten seconds if it says nothing, sixty at
most. `proxtrace settings --memory-mb 512 --cpu 25 ...` changes any of them, and an imported file that would widen one
is reported as less safe rather than applied quietly.

**One sound switch.** An agent asking to pair may make a sound, and that is one setting — `sound` on the machine, `s`
on the settings tab, `--sound on|off` on the command line. Off means the code still appears on the screen and in the
record, and the line says the sound is off rather than pretending it made one.

**The two long waits show a bar, and the update asks before it restarts anything.** Cloudflare's helper and the program
itself download with a percentage — or with bytes and no percentage when the server has not said how heavy the file is,
which is not the same thing as 0%. When a new version has been put in place the window asks one question: `y` closes it
and opens the new one, any other key keeps working and the new version opens next time.

**Every file a person edits is YAML.** `settings.yaml`, `opened.yaml`, and a `policy.yaml` and `paired.yaml` per folder.
A machine that has been running an older build has JSON in those places, and the upgrade reads it, writes the YAML, and
renames the old file to `.migrated` rather than deleting it — one line on the way past, and one entry in the record.
The record itself stays one JSON object per line, because a chain that has to survive a crash cannot be a format where
one entry is fifty lines. Exports are YAML with a comment at the top, and an old JSON export still imports.

**The window reads like a title, and the keys come back.** Labels are capitalised where a person reads them — `Read`,
`Allowed`, `Ready`, `Create a new folder` — while the names the wire, the audit record and the command line use stay
exactly as they were, because those are not for reading. The line at the bottom of the window is a hint for six
seconds and then the keys return to it, which is what it is for: it used to be replaced by the last thing that happened
and never came back. And it carries two things only — what to type next, or why the last key did nothing. What the frame
can show it does not say: a switch that flipped, a folder re-read, a dialog cancelled and a page turned are all silent,
because a line that only reports the visible is a line with nothing to say. And a workspace path on the screen no longer starts with `\\?\`: the prefix is what
`canonicalize` answers on Windows, it is correct, and it is not worth reading.

**Every tool runs unasked, waits for you, or is refused — and you decide which.** The policy already said what may be
done to the folder; this says what happens *before* that, at the moment an agent asks. Each tool has one of three
modes: `auto` runs it, `ask` stops it until a person answers, `deny` refuses it before anybody is bothered. The
defaults are chosen so the safe thing is also the quiet thing — the four tools that only read run, and every tool that
changes a file asks. When something asks, the question appears on the line above the keys on whatever tab you are
looking at: `y` lets it run, `n` refuses, and **`t` refuses with a sentence the agent reads**. That sentence is the
point of the whole thing: "no" alone teaches an agent nothing and it will try again with a different spelling, while
"no, that file is generated" ends the conversation. A question nobody answers becomes a refusal after two minutes,
never a yes. Set a mode with `A`/`S`/`D` on the Policy tab, or `proxtrace policy --workspace DIR --tool fs.write:auto`.

**The window no longer defers to the command line.** The session id is on the Session tab — with the address and the
code beside it while an agent is asking — because it is the one fact an agent cannot work out for itself and, until
1.7.0, it existed only in the output of `proxtrace serve`. When an address arrives the app puts the hand-over note on
the clipboard for you, and picks the **reconnect** wording if this folder has admitted an agent before. On the settings
tab: `k` accepts a release key by its fingerprint, `x` exports the machine's settings and this folder's policy to one
file, `i` reads one back, `r` registers the program, `u` deletes everything it keeps. The clipboard is the app acting
for the person in front of it; `clip.read`/`clip.write` are still not built and still do not answer for an agent.

**The policy is a list you can edit, and a folder can have its own rules.** `allow` still says what may be done in the
folder; new `grants` say what may be done in one path inside it, and a grant on a folder covers everything under it.
The most specific grant wins, so `docs` can be read-only while the rest of the folder is writable, and `src` can be
writable while the rest of the folder is not. Deleting follows writing. On the Policy tab the capability rows, the
paths and the kept-out patterns are one list under one cursor: `R`/`W` flip a path, `G` adds one, `I` keeps a pattern
out, `X` removes the row under the cursor.

**One delete, and one page per section.** `fs.rmdir` and `fs.delete_tree` are gone — `fs.delete` takes a file, or a
folder and everything in it, and a folder needs `expect`: the number of entries you believe are below it. The walk
counts first, and a number that does not match is a refusal naming both, with nothing deleted; a folder sent without a
number is refused *with* the count it found, so a caller spends one call learning rather than one call losing. A folder
always asks whoever is at the window, whatever the row says, and the record still gets one line per file before that
file goes. The Policy tab is four pages rather than one long page — the same shape as Settings, with the rail naming the
sections and saying which are empty, each page remembering the row it was left on. `Enter` is the key that changes the
row under the cursor on every tab: a path cycles read and write, a tool mode cycles **stricter first** so one press can
never make a program run unasked, a switch cycles, and a row that is a fact says where the thing is acted on. The Tools
tab lights only its cursor again — in the accent colour, on every row including the built-ins, since `a` and `x` act on
whichever row the cursor is on. The `r` key that registered the app in installed apps is gone (it does that itself, on
every run), and with it a guide line that had been promising something no key did. `i` now opens the system's own file
dialog instead of asking for a typed path.

**Twelve tools an agent can call, and a folder for more.** `fs.list`, `fs.read`, `fs.search`, `fs.stat`, `fs.write`,
`fs.edit`, `fs.mkdir`, `fs.move`, `fs.delete`, `env.get`, `sys.info` and `self`, each admitted through the same policy
and audited before it acts. `fs.delete` takes a file, or a folder and everything in it: a folder needs `expect`, the
number of entries the caller believes are below it, the walk counts first, and a number that does not match is a refusal
that names both — with nothing deleted. `fs.edit` is the surgical one: it refuses unless the text it is told to
replace appears exactly as often as it was told, because an agent that meant one place and hit four is the failure
that matters. A program dropped in `%APPDATA%\Proxtrace\tools\` is *found* by the Tools tab — started once, briefly,
to read what it calls itself — and **not started** until you approve that exact file by its hash with `a`. Approved
programs start with every session, with no flags, which is what makes the double-clicked program have tools.

**A folder can be deleted, and it is one tool not two.** `fs.delete` is the largest irreversible act this program
offers, so the row starts denied, a folder always asks whoever is at the window whatever the row says, a symlink is
refused rather than followed out of the folder, and a record line is written for every file before that file goes.
`fs.rmdir` and `fs.delete_tree` are gone: three tools for one intention, and the count in `expect` is what makes a folder
a bigger act than a file. Alongside it: eleven small things the window said that it should not — the
verdict above the policy headings, the sentence under the folder list, `Enter` announcing itself on the Session tab,
every tool row lit the same colour, a switch narrating its own flip. Program hashes moved to `proxtrace tools`, where
they can be copied out.

**Escape cancels, the timestamps are honest, and the sound says what it decided.** Three fixes from using 1.8.7: every
typing prompt promised *"escape to cancel"* and Escape was not handled (only Control-C worked); a window opened on a
folder with history showed every older act at `0:00`, which claimed they happened when the window opened — they are a
dash now, with a count in the header; and turning the sound on makes it once, immediately, so *"I don't think the sound
works"* has an answer.

**Press Enter on a line and see what happened.** The Session tab is one line per act; `Enter` opens it **underneath the
line it belongs to** — the path and size of a write, the number of places an edit changed, a tool's command and
arguments, whether a request was answered or refused — and the rest of the list carries on below. The parameters are
held in the window's memory and are not the record: the heading says so, because an argument somebody remembers and a
record that can be verified are different things.

**The policy tab is one page.** All four groups at once — what may be done at all, the paths with their own rule, the
patterns kept out, what each tool does without asking — with a verdict in plain words at the top: *"This agent may read
and write here, and nothing else **by default**. Explicit temporary PC grants can widen this to account-level execution and desktop control; see the product guide above. 4 of 12 tools run without asking, 8 wait for you, 0 are refused."* The sentence is
built from the rows, so it cannot drift away from them.

**While an agent is at the door, its three lines are on the clipboard** — address, code and session id — so letting
somebody in is one paste rather than retyping a tunnel address. And the folder list says what it is a list of, because
it is the folders this machine has *opened*, not the folders that exist: `o` opens any other by path.

**The app tells you when there is a new version.** Once, in the background, when the list of folders appears — the
version is a fact about this machine, not about a folder, so asking about it from inside a workspace always meant
opening one first. If there is something newer, one line appears above the keys — *"1.8.7 is out. u installs it, and
nothing is downloaded until you do."* — and the key list gains `U update`. `u` asks `install 1.8.7? y replaces this
program`; any other key leaves it alone, and the offer stays. Being up to date and being offline are both silence: a
prompt that appears when the network is down is a prompt people learn to dismiss. A debug build never checks.

**The tunnel helper is fetched from the window**, not only from a command: `h` on the folder list, and `h` on the
settings tab, download Cloudflare's release for the platform, hash it, show the hash and install it. Without a helper
nothing outside the machine can reach it, so the window says that in the warning colour and offers the key rather than
leaving it to a command nobody knows about.

**Your name is not in the record.** With privacy set to `redacted` — the default — every line that reaches the disk is
passed through two rules before it is written: `C:\Users\owner` becomes `C:\Users\<user>`, `/home/owner` becomes
`/home/<user>`, and the account name and the machine name become `<user>` wherever they appear as whole words. A path
keeps its shape, because a path's shape is what a person reads the record to find. Nothing else changes: a value that
looked like a secret was already replaced, and a key was never written down.

**A `.harnessignore` in the folder, which can only take things away.** The workspace may hold a `.env` an agent should
not see, so a file with one pattern per line keeps paths out of reach, exactly like `.gitignore` for paths that are not
secrets. It is read beside the folder's policy and merged with it, never instead of it, and a negation (`!pattern`) is
refused and reported: the agent can write inside the workspace, so this file must not be able to grant anything. What it
hides, it hides everywhere — reads, lists, search and tool arguments — because it is applied in the folder line rather
than in one tool.

**One folder, and nowhere else — now literally.** Lending is gone in 1.9.0: no `--lend`, no `@name` prefix, no `lend`
row, no second root in the jail. Nothing in the protocol reaches outside the folder that was opened, so the promise has
no qualification and no second code path behind it. A `proxtrace lend`, `proxtrace unlend` or `--lend` refuses and says
so rather than doing nothing; a `policy.json` from before 1.9.0 still loads, is rewritten without the lend, and says so
once. What it costs: somebody who was lending a `Downloads` folder now opens that folder as the workspace instead, which
gets the same jail, the same ignore list and the same record.

**A change of key is never silent.** Two keys ship: one signs a manifest, the other would sign a new one. The
fingerprint of the key that signed the last accepted update is pinned on this machine, and an update signed by any other
key is refused before the version is even compared, with both fingerprints named and one command to accept the change
on purpose: `proxtrace key trust 9C11 0022 --yes`. `proxtrace key` prints all of it.

**A rename that will not quietly lose a file.** `fs.move` renames a file inside the folder and refuses to rename onto
one that is already there, because merging two files is not a rename. Delete is the same shape: it refuses anything that
is not exactly one file, and it is its own capability, off by default, because it is the one act nothing takes back.

**Nothing it destroys is taken back.** Until 1.8.4 a journal kept a copy of every file a write replaced and every file
a delete removed, and `POST /px1/undo`, the `u` key and the Journal tab reached into it. It was removed rather than
switched off: the journal was one file for the whole machine, so a folder's agent could undo a write made in another
folder, and the copy of a file kept for a restore outlived the session that made it — a second copy of your data, in a
place you had to remember to look. `delete` is `deny` by default now, and the record is the promise instead of the
undo: what happened, when, and to which path.

**The machine's own settings, from a short list.** `env.get` answers for twelve names — `PATH`, `TEMP`, `SYSTEMROOT` and
friends — and nothing else **by default**. Explicit temporary PC grants can widen this to account-level execution and desktop control; see the product guide above. A name that says it is a secret (`TOKEN`, `PASSWORD`, `AUTH`, `KEY`) is refused before the
list is even consulted, and the value never reaches the record: the record says which name was asked for and how many
bytes came back. `env` is its own row on the policy and is off by default, because the workspace is not the machine.

**One sound, when an agent asks to pair.** Because that is the only event where nothing happens until a person answers.
It plays only if the machine has been quiet for ninety seconds, so it does not beep at somebody already looking at the
window, and the window writes down what happened either way. No toasts, no tray icon, no notification centre.

**Does not exist yet, on purpose.** The rest of the tool surface the specification lists beyond the thirteen above: process control, the clipboard, the
registry, `net.dial`, screenshots, shell execution, and a real filesystem watcher. Each of those is left out for a
reason that is written down in `notes/DECISION-RECORD.md` (D-119) — a clipboard an agent can read is a clipboard with a
password in it, `net.dial` is a way out of the machine, and a shell by any other name is a shell. There is one sound and
nothing finer grained than it: no do-not-disturb tiers, no per-event choice. A release key, so
an update that arrives with a signed manifest is refused
(`notes/DECISION-RECORD.md`, D-89, D-93 and D-99); the plain road below checks a published hash instead and says
that this is not a signature. A sandbox: a tool you approve runs with
your full rights, which is why approving one asks you to read it first. And Windows execution: the `.exe` is
compiled by CI and has never been started, because the machine this was built on cannot run one.

**Tested for real, once:** `crates/app/tests/tunnel_live.rs` starts the app with a real `cloudflared`, waits for a
public `trycloudflare.com` address, pairs an agent by reading the code off the output, reads a file inside the folder
through that address and is refused a path outside it. It needs the internet, so it is `#[ignore]`d; the command to
run it is in the file.

## Download

The built Windows program is on the [releases page](https://github.com/MaxLananas/Proxtrace/releases/latest), which is
also where the hashes are. Nothing here is compiled on the machine of whoever wants to run it.

| File | What it is |
|---|---|
| `proxtrace-x86_64-pc-windows-msvc.zip` | Unpack it and run `proxtrace.exe`. The archive holds the program, the seven `px-*.exe` tools beside it, the multi-agent runtime, the clients, the documents and the spec. |
| `proxtrace.exe` | The program on its own. The seven tools are separate programs, so this file alone gives a session the folder and its own file operations, and no tools. |
| `*.sha256` | The SHA-256 of the file named beside it. It says the download arrived unchanged; it does not say who built it. |

The executable carries an icon and the four version strings Explorer shows, and no code signature, because signing a
Windows binary needs a certificate this project does not have. SmartScreen will ask once, and saying so here is more
honest than a download page that pretends otherwise.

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

The binaries are `proxtrace` and seven tools: `px-find`, `px-edit`, `px-run`, `px-pwsh`, `px-shot`, `px-pull`,
`px-push`. Tagged releases are built on Windows by
`.github/workflows/release.yml` and attached to the release with a hash beside them. **From 2.0.0 the release also
carries `latest.json`**, a manifest naming the version and the blake3 of the program, signed by the release key whose
public half is compiled into the app — fingerprint `04A9 0356`, shown on the Settings tab. The workflow cannot sign:
the private half lives with whoever publishes, nothing in this repository can reproduce it, and signing is a step after
CI has produced bytes. A release published without a signed manifest is not one 2.0.0 will install:

> **Seven tools, each its own program.** `px-find` searches. `px-edit` changes a file and refuses when the file is not
> the one that was read (every write takes the blake3 it saw, and returns the one it made). `px-run` runs a project's
> `test`, `build`, `format` or `lint` — the command line comes out of the tool's own source, never out of a model.
> `px-pull` brings a file out of the workspace to wherever the agent keeps its work, in pages if it is big; `px-push`
> puts one back, and refuses to land on a file nobody read. `px-shot` captures the screen into the folder.
>
> **`px-pwsh` runs PowerShell, which is arbitrary code with your rights and can leave the folder.** It says so in its own
> manifest, it stops at the window before every call, and the question names the command — `run pwsh: Remove-Item …` —
> rather than the word "pwsh". Its environment is whitelisted, because `$env:SECRET` is not part of a workspace.
>
> **An agent connects with a client, not with an essay.** `proxtrace guide` prints the whole protocol for the agent —
> the seven-line canonical string, the blake3 body hash, the headers, the clock, every endpoint, and what each refusal
> means — and `proxtrace guide --write` leaves that text in the folder as `AGENTS.md`. The release archive also carries
> `clients/proxtrace_agent.py`: the same document as a program, on Python 3 and one pip package (`blake3`), which makes
> a key, asks a person for the pairing code, keeps the session id and makes signed requests.
>
> **Every run starts unpaired.** A folder does not remember that an agent was in it; the code on the screen is read
> once per session, and the only thing left behind afterwards is the agent's name, so the next note can say "you were
> here before". What that costs is one paste per run, and what it buys is that nobody is ever let in by a decision they
> made yesterday and cannot see.
>
> **Approving a tool approves one program.** Tools live beside `proxtrace.exe`; a program that no person has approved
> with `proxtrace tool PATH --trust` does not start and is not offered to an agent. That is also why the pack is seven
> programs rather than one with subcommands: approving `edit` must not approve `pwsh`.

> **Documentation, and the name.** `docs/` explains the program rather than the release: [`docs/TRUST.md`](docs/TRUST.md)
> is the page for somebody whose antivirus lit up and wants claims they can falsify; [`docs/SECURITY.md`](docs/SECURITY.md)
> is the adversary model and, at length, what is *not* defended; [`docs/JAIL.md`](docs/JAIL.md) is the folder line;
> [`docs/PRIVACY.md`](docs/PRIVACY.md) is what is stored and what leaves; [`docs/TOOLS.md`](docs/TOOLS.md) is the seven
> programs; [`docs/PROTOCOL.md`](docs/PROTOCOL.md) is the wire; [`docs/ADVERSARIAL-TESTING.md`](docs/ADVERSARIAL-TESTING.md)
> is what adversarial testing exists and what does not; [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) is the shape.
> `SECURITY.md` is how to report a problem privately, and `TRADEMARK.md` is about the name — the code is MIT/Apache-2.0,
> the name is not part of that grant, and a modified build distributed to other people should carry its own name.

> **Working on it.** [`CONTRIBUTING.md`](CONTRIBUTING.md) has the four rules that are not negotiable, what CI actually
> runs (Linux tests, Windows build, `-D warnings`), where a test goes and the two traps that have cost time before.
> [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) is short and specific to this project — it says that criticism of the
> security posture is a contribution, and that sending somebody a program to run on trust is not what happens here. The
> issue forms point a security report at the private channel instead of the tracker.

> **The app carries no cloudflared.** The release archive is the program, the seven `px-*.exe` tools, the agent's
> client, `docs/`, `spec/`, `notes/`, the three policy pages and two licences — everything a person needs to read the
> claims in this README without cloning anything. What it does *not* carry is `cloudflared`. The
> helper is found in the order a person would look: `--helper`, then the one remembered in settings, then the one this
> app installed, then a `cloudflared` already on your `PATH`. With none of those and a terminal attached, `serve` asks
> once before downloading anything, and with no terminal it prints the instruction instead.
>
> **Or ask for one directly:** `proxtrace helper add` fetches Cloudflare's own release for your platform over https,
> prints the hash of what arrived, and installs it. It says what that proves: where the file came from, not who built
> it. `--expect HASH` makes the hash a condition, `--pin FILE` makes it a signature.
>
> **An update is a signed sentence, then a file.** `proxtrace update` asks GitHub what the newest release is, reads the
> `latest.json` published in it, and checks its signature against the key this build carries before it reads a byte of
> the program. The manifest names the version and the blake3 of `proxtrace.exe`; the download is hashed and must be
> those bytes. Then it replaces itself after one question. `--check` looks without replacing, `--yes` skips the
> question, `--expect HASH` names the hash yourself.
>
> **The key is pinned on first use.** The fingerprint that signed the last update a machine accepted is written down,
> and a later release signed by a different key is refused with both fingerprints in one sentence. Accepting the new
> one is `proxtrace key trust 9C11 0022 --yes`, which is meant to be typed after checking it on this project's own
> channel.
>
> **What it still does not prove** is that the person who holds the key is the person you think. That is what the
> fingerprint is for. Without a manifest — every release before 2.0.0 — the command falls back to the transport and
> the published hash, and says so rather than leaving the stronger claim implied. A build that is not for Windows
> refuses before downloading anything, because a Windows executable is not an update for it.
>
> **A problem report is yours to send.** `proxtrace report`, or `e` on the settings tab, writes a file holding the
> version, the platform, the settings, what the app keeps, which tools are approved and the *kinds* of the last few
> records — no user name, machine name, folder name, file name, file contents, key, pairing code or session id. It
> prints the address to send it to and sends nothing itself. There is no telemetry in this program and there is not
> going to be any.
>
> **Uninstalling takes its own things and nothing else **by default**. Explicit temporary PC grants can widen this to account-level execution and desktop control; see the product guide above.** `proxtrace uninstall` lists what it will delete, asks once,
> then deletes its settings, its record, its helper, its pins, its approvals, its per-folder policies and
> the program. The folders you opened to agents are not in that list: this program held a path to them and never owned
> them. `proxtrace register` puts Proxtrace in Settings → Apps with an uninstall button, and does it only when asked.

## Name

Proxtrace. Prox, for the local proxy that stands in for you on your own machine. Trace, for the record written
before every act. The word is free on crates.io, npm, PyPI and as a GitHub organisation.

Settled 10 December 2026. The binary is `proxtrace`, the agent-side helper is `px`, every crate carries the
`proxtrace-` prefix, the wire protocol is `px1` with `pxsig-v1` signatures, and config lives under
`%APPDATA%\proxtrace`. The name never appears without its subtitle: lends your machine to an agent, and writes
down every act before it happens.
