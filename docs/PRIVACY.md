# Privacy

What this program stores, where it stores it, what leaves the machine and when. Every sentence here is checkable
against the code, and the check is named where it helps.

Short version: **the app keeps a record of what the agent did, on your machine, and sends nothing anywhere unless you
sent a release download or opened a report yourself.** There is no account, no telemetry, no analytics, no crash
reporting, no licence check, and no phone-home of any kind.

## What leaves the machine, and when

There are exactly three hosts in the source, and two of them are GitHub.

| host | when | what is sent | can it be avoided |
| --- | --- | --- | --- |
| **Cloudflare** (`*.trycloudflare.com`) | while a session is open with a tunnel | the agent's requests and this machine's answers, in full, because that is what a tunnel is. TLS terminates at Cloudflare's edge | Yes. Run with `--port N` and no helper: an agent on the same machine talks to loopback and nothing leaves |
| `api.github.com` | when the launcher opens, to see whether a newer release exists | a plain GET for this repository's latest release. No query string, no identifiers, no version of yours | Yes, by having no network; the check is silent on failure by design and nothing depends on it |
| `github.com` | when a helper is fetched (`proxtrace helper add`), or when `proxtrace report --open` opens your browser | a download of Cloudflare's own release, or a page in your browser | Yes. Neither happens without being asked for. The window never fetches; `serve` asks once, and only with a terminal attached |

`grep -rn "https://" crates --include=*.rs` lists every URL in the program; there are no others. There is no endpoint
this program POSTs to anywhere.

**The tunnel is a third party in the path.** Traffic through Cloudflare is readable at their edge, exactly as with any
tunnel product. If a session must not pass through a third party, do not open one: the protocol works over loopback
alone.

## What is stored, and where

Everything is under one folder — `%APPDATA%\proxtrace` on Windows, `~/.proxtrace` elsewhere, or wherever
`PROXTRACE_APP_DIR` points.

| file | holds | contains personal data |
| --- | --- | --- |
| `settings.yaml` | privacy, motion, sound, port, limits, helper path | no |
| `opened.yaml` | the folders this machine has opened, for the launcher | **yes — folder paths** |
| `keys.json` | the release key this machine accepted, and when | no |
| `tools.json` | approved tool programs: path and blake3 | **yes — program paths** |
| `workspaces\<hash>\policy.yaml` | that folder's rules: capabilities, grants, ignore patterns, tool rows | **yes — folder-relative paths** |
| `workspaces\<hash>\last-agent.yaml` | the *name* the last agent chose | only what the agent typed as its own name |
| `audit\<hash>\session.jsonl` | every act, written before it happened | **yes, partly — see below** |
| `audit\installs.jsonl` | installs, updates, key changes | no |
| `helper\cloudflared.exe`, `helper\installed.json` | the tunnel helper and its hash | no |

The `<hash>` in those names is the first sixteen characters of the blake3 of the folder's path. It is not a secret —
anyone who can guess the path can compute it — but it means the record never *states* the path it belongs to, so a
record copied away from this machine does not name the folder it came from.

**`%APPDATA%` on Windows is the roaming profile.** On a machine joined to a domain with roaming profiles or folder
redirection, this folder may be synchronised to a server by Windows itself. Nothing in Proxtrace does that; it is a
property of where the file lives. On a managed machine, assume the record is visible to whoever manages it.

## What the record actually contains

Two lines per act — `read.intent` then `read.done`, `write.intent` then `write.done` — each line
`{seq, at_ms, kind, detail, prev, rec}`.

The `detail` field holds:

- **The path as the agent gave it**, relative to the workspace: `docs/readme.md`, not `C:\Users\you\work\docs\readme.md`.
- **Sizes and hashes**: `128 bytes`, the blake3 of a write.
- **The code of a refusal**: `px1.jail.parent_escape`, with the text that was refused.
- **For a tool call, what the agent asked for**, in the tool's own terms — which for `pwsh` includes the command line
  and the explanation the agent gave for it. That is the point of the explanation: it is what a person reads afterwards.

It never holds:

- **File contents.** A write records the size and the hash, not the bytes.
- **Environment values.** `env.get` records the name that was asked for and not what it answered, so `TEMP` appears and
  the path under it does not.
- **The pairing code.** It exists on the screen and in memory, and nowhere else — not in the record, not in a log, not
  in the note handed to the agent.
- **The agent's private key**, which the app never has, and **your session id** in the clear in the transcript, since
  the session is per run and the record is per folder.
- **Anything the agent could not reach.** A refused path is recorded as a refusal, which is the one place a path that
  was not opened still appears as text.

## Redaction, which is on by default

`privacy: redacted` is the default and `full` is a decision you make. Redaction is applied **before the line is
hashed**, so a redacted record is a valid chain and not a rewritten one: the alternative would leave every later link
pointing at text that is not on disk, and the chain would fail its own check.

With redaction on, the detail is passed through two filters (`crates/app/src/sink.rs`, `redact` and `redact_places`):

1. **Places and names.** Your account name, your machine name, `C:\Users\<name>`, `/home/<name>`, `/Users/<name>` are
   replaced with `<user>`. The segment after a user folder is replaced whatever it was.
2. **Credentials.** A word that starts `password=`, `token=`, `secret=`, `sig=`, `authorization:`, `bearer`, or a value
   that starts `sk-`, `ghp_`, `github_pat_`, `xoxb-`, `AKIA`, or that *looks* like a key, becomes `<redacted>`.

What redaction does **not** do: it does not know what a secret is. A token pasted into a `pwsh` command line in a shape
nobody has seen before will be written down, because the filter is a set of shapes and not a classifier. If a session
will touch secrets, set the policy to deny `env` and think about what the agent is running — the record is a mirror, not
a shredder.

`proxtrace settings --privacy full` turns redaction off, and says so out loud: it is going to write your user name and
machine name into the record where a path appears.

## What the agent can learn about the machine

Deliberately little, and each item is one field somebody argued for:

- `GET /px1/sys/info` → `{os, arch, cpus, host}`. The machine's *name* is there — and it is already in the tunnel
  address the agent was given. The **account name used to be there and was removed**: it was the one field that named a
  person rather than a computer, and `env.get USERNAME` was refused while the same session could read it here.
- `GET /px1/env/get` → one of twelve names: `PATH`, `PATHEXT`, `COMSPEC`, `SYSTEMROOT`, `SYSTEMDRIVE`, `WINDIR`, `TEMP`,
  `TMP`, `PROCESSOR_ARCHITECTURE`, `NUMBER_OF_PROCESSORS`, `OS`, `LANG`. An allow list, not a filter, and a name that
  looks like a secret is refused even if somebody adds it to the list later. `USERPROFILE` and `APPDATA` are absent
  because their values carry a person's name.
- `GET /px1/self` and `/px1/hello` → the version, the capabilities, what is left of the budget.
- Everything in the workspace that the folder's ignore list does not hide from it.

The ignore list (`--ignore PATTERN`, `--no-ignore PATTERN`) is a policy decision per folder: it can add hiding, never
remove it, and it lives in the app's own folder rather than inside the workspace — because the agent can write inside
the workspace, and a list the agent can edit is not a list.

## The clipboard, once

When a session opens, the note for the agent is put on the clipboard so a person can paste it. That is the only use of
the clipboard in either direction, it is the text you can read on the screen, and it contains no code and no key. On a
machine with clipboard history enabled, that note is then in the history like any other copy — which is worth knowing
and is not something this program can control.

## `proxtrace report`, and its promise

`proxtrace report` writes a text file describing the shape of the situation — version, platform, which settings are on,
whether a helper and which tools exist, how many records the log holds and what kinds they are — with a sentence at the
top stating what it does not contain, and the same sentence tested rather than asserted
(`crates/app/src/report.rs`, `PROMISE`):

> this report holds no user name, machine name, folder name, file name, file contents, key, pairing code or session id.

There are no command lines in it, because a command line is a path more often than not. It is written to a file you
choose and **nothing is sent anywhere** until you send it. `--open` opens the issue page in your browser and puts
nothing in the URL.

## What is never done

- No usage statistics, no analytics, no crash reporting, no "anonymous product improvement".
- No account, no licence server, no email, no identifier that follows you between machines.
- No reading of your files outside the workspace. The program opens what the agent asks for inside the folder, and
  nothing else, except its own folder of settings.
- No writing inside a workspace: no cache, no lock file, no log. The record lives outside the folder for exactly this
  reason — so the agent cannot read it, and so deleting a workspace does not delete what it did.
- No background work when the window is closed. There is no service and no autostart.

## Removing it

`proxtrace uninstall` deletes everything this program keeps — settings, the record, the helper, the pins, the
approvals, the per-folder policies — and then the program itself. The folders you opened are not touched, because they
are not this program's to delete. If you would rather do it by hand, deleting `%APPDATA%\proxtrace` and the `.exe` files
is complete: nothing else is written anywhere, which is a claim you can check with a file-watching tool of your choice.
