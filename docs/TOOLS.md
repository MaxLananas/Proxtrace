# Tools

A tool is **a separate program** that the app starts with the workspace as its argument, asks once what it can do, and
then talks to one line at a time. Nothing a tool claims is believed without a check, and nothing in the tools folder
runs for a session until a person approves **that exact file, by hash**.

This is the part of Proxtrace with the most authority, so it is the part that gets the least benefit of the doubt. Read
[§`pwsh`](#px-pwsh-the-honest-exception) even if you read nothing else.

## What the app does by itself

The built-in operations are the app's own code, inside the kernel, behind the folder line. They are not programs and
they cannot be swapped out.

| operation | capability | changes anything | what it does |
| --- | --- | --- | --- |
| `fs.list` | read | no | names in one folder |
| `fs.read` | read | no | a file, as text or as base64 when it is not text |
| `fs.stat` | read | no | size and kind, without the bytes |
| `fs.search` | read | no | text inside the folder, with line numbers, without a shell |
| `fs.write` | write | yes | replaces a file whole, in one step |
| `fs.edit` | write | yes | one piece of text, refused unless it appears exactly as often as asked |
| `fs.mkdir` | write | yes | makes a folder and any missing parents |
| `fs.move` | write | yes | renames, refusing if the destination exists |
| `fs.delete` | delete | yes | a file; a folder needs `expect` and the count has to match. No undo |
| `env.get` | env | no | one of twelve harmless environment names, never one that looks like a secret |
| `sys.info` | — | no | os, arch, cores, host name. Not the user name |
| `self` | — | no | what this session can do, what it has left, which tools exist |

Four capabilities are enforced and there is no fifth: `read`, `write`, `delete`, `env`. A capability that is not on
that list cannot be granted, asked for, or configured — the policy file refuses it rather than ignoring it, because a
dropped restriction looks exactly like a kept one.

## The tool pack, seven programs

Each is its own `.exe`, built from `crates/tools/src/bin/`, and each declares its own `access` in the manifest it
answers `describe` with.

| program | access | commands | longest call | notes |
| --- | --- | --- | --- | --- |
| `px-find` | read | `grep`, `files` | 10 s | search and listing. Cannot change anything |
| `px-edit` | write | `replace`, `write`, `insert`, `mkdir`, `move`, `copy`, `remove` | 20 s | every mutation takes `expect` (the blake3 it saw) and returns the blake3 it made |
| `px-run` | write | `steps`, `test`, `build`, `format`, `lint` | 240 s | the argv comes out of the tool's own source, never out of a model |
| `px-pwsh` | write | `run`, `version` | 180 s | arbitrary PowerShell. Requires `explain`. See below |
| `px-shot` | write | `screen`, `info` | 30 s | captures the whole screen into a png inside the workspace |
| `px-pull` | read | `file`, `list` | 30 s | reads a file out of the workspace, paged: `offset`, `max-bytes`, `next_offset` |
| `px-push` | write | `file` | 60 s | writes a file the agent is holding into the workspace, refusing to land on one nobody read |

### `expect`: every write is a compare-and-swap

An agent that writes a file from memory is an agent that silently deletes a change somebody else made between the read
and the write. So every mutating command takes `expect` — the blake3 the file had when it was read — and refuses when
the file on disk is not that file any more (`px1.edit.stale`, `px1.push.stale`). Every write returns the hash it
produced, so a chain of edits can prove it saw each state.

`expect` is optional, because requiring it would make creating a file impossible. Where it is absent the rule becomes:
a file that already exists needs `overwrite` instead. The two ways of being sure are both one word, and neither is a
silent default.

### `px-run`: a curated runner, not a shell

`px-run test` looks at the folder, works out which kind of project it is, and runs that project's own command —
`cargo test`, `npm test`, `pytest`, or `go test`. There is no way to pass a command line to it. That is the whole
design: a model that can type `npm test && curl …` into a runner has a shell with extra steps, so the runner does not
take a command line to begin with. `steps` says what it *would* run, without running anything, which is the question a
careful agent asks first.

It covers four project kinds. A folder of some other kind answers `px1.run.no_project` and names what it looked for —
honest, and not the same as helpful.

### `px-pwsh`: the honest exception

Arbitrary code, with your rights, able to leave the folder. Every word around this tool says so, because the
alternative is a program that looks like `px-edit` and is not.

- The manifest summary says **"arbitrary code, with your rights, able to leave the workspace"**, and the answer to
  every call repeats it.
- It asks on every call: the row is `ask` by default, and the question names the command.
- Since 2.2.0 it also requires `explain` — one sentence in the agent's own words about what the command does. An
  unexplained call is refused (`px1.pwsh.no_explanation`) **before anybody is asked**, so a person is never interrupted
  with a question the agent has not answered first. The question is then two lines: the command, and `it says: …`,
  labelled as the agent's claim because that is what it is.
- Its environment is a whitelist (`PATH`, `SYSTEMROOT`, `TEMP`, …) because `$env:AWS_SECRET_ACCESS_KEY` is not part of
  a workspace.
- Its `cwd` is still admitted through the folder line — a `cwd` outside is refused. That is the one part of the folder
  promise a shell can still be held to.
- `-NoProfile -NonInteractive` always: somebody's `$PROFILE` is their machine talking, and a prompt nobody can see is
  a process that never ends.

The folder line is not decoration for the app's own operations and never was. A shell is the one operation that opts
out of it, and the app says so in one sentence rather than pretending otherwise. `spec/PROXTRACE-SPEC.md` §8.1 records
the reversal: shell execution was refused for four releases and then built, deliberately, with the original objection
kept in the table rather than edited away.

### `px-shot`: authority outside the folder too

The screen is not part of the folder. A capture is every window, every message, whatever was open — and it lands
somewhere an agent reads. It always writes inside the workspace, which is the part of the promise that can be kept, and
the answer carries the dimensions read out of the PNG header: a screenshot that "worked" and produced an empty image is
something an agent will otherwise describe confidently to somebody who cannot see it.

## Approval: discovery is not permission

1. **Found.** Programs in the app's `tools` folder (and anything named with `--tool PATH`) are listed on the Tools tab.
   The app starts each one briefly to ask what it calls itself. A file that will not describe itself is shown as
   *not a tool* rather than offered for approval.
2. **Not started.** Nothing in that folder runs for a session until a person approves that exact file: `a` on the Tools
   tab, or `proxtrace tool PATH --trust`.
3. **Changed means unapproved.** A rebuilt program has different bytes, so it is a different program and it goes back
   to *changed since approval*. `tools.json` holds the hash beside the path for exactly this reason.
4. **Approved programs start with every session**, so a session opened by double-clicking has tools and no flags.

## Policy: one row per tool

Every tool gets its own row on the Policy tab, seeded from its manifest: a tool that **reads** starts at `auto`, a tool
that **writes** starts at `ask`. `tools.call` stays in the list as the catch-all, so a folder that decided "no tool runs
unasked" still refuses every tool it has no row for, and a row set later wins over it. `A`, `S` and `D` on the Policy
tab set the row under the cursor to run, ask or deny; the change is in force for the next request rather than the next
launch.

A refusal names the tool, not the route: `pwsh is set to deny`.

The tools *are* gated twice, on purpose. The policy decides whether the call happens; the kernel decides whether the act
is allowed, checks the folder line and writes the record. A tool whose manifest says `write` is refused in a read-only
session even if somebody sets its row to `auto` (`px1.tool.refused`, `capability`).

## Writing your own tool

Any language. No compile step in this project, no YAML manifest, no plugin ABI.

```
your-tool.exe <workspace-path>          # the app starts you once, with the folder as argv[1]
→ {"id":"1","command":"describe"}       # on stdin, one line of JSON
← {"id":"1","ok":true,"result":{ …manifest… }}
```

The manifest is a claim, and it is checked as untrusted input: unknown keys are refused rather than ignored, names must
be lower-case letters, digits and dashes, a summary is required (a person has to read it), a required argument cannot
also have a default, and a timeout is clamped to 300 s. A manifest that fails any of that is `px1.tool.bad_manifest`.

```json
{
  "schema": 1,
  "name": "find",
  "version": "0.1.0",
  "summary": "Search a folder for text without changing anything",
  "access": "read",
  "timeout_ms": 10000,
  "commands": [
    { "name": "grep", "summary": "Find lines containing text",
      "args": [
        { "name": "text", "kind": "text", "summary": "the text to look for", "required": true },
        { "name": "path", "kind": "path", "summary": "the folder to search", "default": "." },
        { "name": "ignore-case", "kind": "flag", "summary": "ignore case", "default": false }
      ] }
  ]
}
```

Argument kinds are `text`, `number`, `path` and `flag`. A `path` argument is admitted through the folder line **by the
app**, before the tool sees it — which is why a tool that declares a path argument is declaring the one place the app
can still check it. `access` is what the policy and the session's capabilities are checked against.

What the manifest cannot do is promise behaviour. It says which commands exist and what they take; what a command
*does* is the tool's own code. That is why installing a tool is a decision a person makes once, by hash, rather than a
setting they tune.

## Where tools run, and what stops them

Approved tool programs are started under a **Win32 job object** carrying the machine's limits:

| limit | default | setting |
| --- | --- | --- |
| memory, one process | 1 GiB | `proxtrace settings --memory-mb` |
| memory, the whole session | 2 GiB | `--total-mb`, never below the first |
| processor | 50% of one core | `--cpu` |
| processes | 32 | `--processes` |
| wall clock | **30 s** | `--seconds` |

**The job's wall clock is the machine's ceiling and it beats the tool's own deadline.** A `px-run test` that legitimately
needs four minutes is stopped at thirty seconds unless the person raises it:
`proxtrace settings --seconds 300`. That is a real sharp edge, it is the person's number rather than the tool's for a
reason (a tool asking for an hour is describing a process that outlives the call), and it is worth knowing before
concluding that `px-run` is broken.

Killing a session kills its tools: the job object has `KILL_ON_JOB_CLOSE`, so a tool cannot outlive the window, and the
tunnel cannot either.

## What is not here

- **No `make`, `dotnet`, `bundle` or `mvn`** in `px-run`. Four project kinds only, and a refusal that names what it
  looked for.
- **No allowlist for `pwsh`.** Every call is a person's decision, which is the safe end of the design and the tiring
  one: somebody who answers twenty `Get-ChildItem` questions will answer the twenty-first without reading it. A
  pattern-based "always allow these three" is the obvious next thing and is a decision about trust rather than a code
  change.
- **No region or single-window capture** in `px-shot`. The whole screen is the smaller act only in the sense that it
  avoids a UI for choosing, and it is not smaller in what it captures.
- **No tool has been through the red team.** `crates/tools` has its own tests including the escapes, but `pwsh` and
  `shot` are the first tools whose authority is *outside* the folder, and they deserve a pass in `spec/RED-TEAM.md`
  ([`ADVERSARIAL-TESTING.md`](ADVERSARIAL-TESTING.md) says what that pass would be).
- **No declarative YAML tools.** `spec/PROXTRACE-SPEC.md` §8.3 and `spec/schemas/tool-manifest.schema.yaml` describe an
  earlier plan — manifests mapping onto built-in executors, hot-reloaded from `tools/*.yaml` — which was never shipped.
  The shipped model is §8.2a: a program that describes itself. The schema is kept because the reasoning is still worth
  reading, not because anything reads it.
