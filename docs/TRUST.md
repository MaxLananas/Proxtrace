# Is this safe? (a document aimed at the person whose antivirus lit up)

You should not trust a program because it has a document that says it is safe. Every piece of malware on your machine
came with a paragraph about how it was fine. So this page is not an assurance. It is a list of **claims you can falsify
yourself**, in an afternoon, with tools you already have — and a section at the end about the parts that are genuinely
dangerous and how to remove them.

## What runs, in five lines

1. You start `proxtrace.exe` and name one folder.
2. It starts `cloudflared` — Cloudflare's tunnel program — which gives that folder a public HTTPS address.
3. An agent asks to be let in, you read a twelve-character code to it, and it is admitted.
4. The agent reads and writes **inside that folder**; anything that changes something asks you first; every act is
   written to a record outside the folder before it happens.
5. You close the window. The tunnel and every tool die with it. Nothing of this program runs again until you start it.

## What it asks for, and what it never asks for

| it needs | why |
| --- | --- |
| a folder you name | that is the whole subject |
| to write in `%APPDATA%\proxtrace` | its settings, its record, the helper |
| a loopback port | that is how the tunnel reaches it |
| to start child programs | `cloudflared`, and any tool you approve |

| it never asks for | check |
| --- | --- |
| **administrator rights** | the binary has no UAC manifest asking for `highestAvailable`, and running it as a standard user is supported |
| a **service**, driver, or scheduled task | `Get-Service | ? DisplayName -match prox` and `schtasks /query /fo list | findstr /i prox`: nothing |
| **autostart** of any kind | it writes no `Run` key, no Startup folder entry, no task — see §2 |
| a **firewall rule** | it opens a loopback socket; Windows may prompt for cloudflared, and this program never adds a rule itself |
| **your files outside the folder** | §3 has the check |
| **an account, a licence, an email** | there is no sign-up and no server to sign up to |
| **a browser extension, a driver, a font, a codec** | there is nothing else in the download but the programs |

There is no obfuscation, no packed payload, no self-modifying code, and no second stage. The download is `proxtrace.exe`
plus seven `px-*.exe` files plus a Python client, and the source of every one of them is in this repository.

## The uncomfortable part: why a scanner may not like it

An antivirus that flags this program is not necessarily wrong to be suspicious, because **most of what makes Proxtrace
useful is also what a remote-access trojan does**:

- it opens a **tunnel from your machine to the internet**;
- it **downloads and runs an executable** (cloudflared);
- it **runs PowerShell**;
- it can **capture the screen**;
- it accepts **commands from a remote party**.

Those are all true. The difference is not the capability, it is **who decides**: every one of them is off until you
start a session, the tunnel exists only while the window is open, PowerShell asks every single time and requires the
agent to explain itself, the screenshot is a tool you have to approve, and every act is written down before it happens
in a record the agent cannot reach.

Two honest caveats about scanners:

- **The binaries are not code-signed with a commercial certificate.** There is no EV certificate behind this project, so
  Windows SmartScreen will say "unknown publisher" and may hide the program behind a "More info" link. That is a
  statement about a $300/year certificate and a reputation history, not about the code. **Do not click through a
  SmartScreen warning on a file whose hash you have not checked** — check it (§4).
- **A heuristic that sees "tunnel + PowerShell + screen capture" will guess malware.** That is a reasonable guess about
  an unknown binary. The answer is not "add an exclusion", it is "verify the hash and read §2 and §3, or run it in a
  VM (§6)".

## 1. The claims, and how to falsify each one

Each of these is a claim about observable behaviour. If you find one that is false, that is a security bug and the
project wants it reported (`../SECURITY.md`).

**(a) It does not install itself.** Run it from a folder on your desktop, close it, delete the folder. Nothing of it
remains except `%APPDATA%\proxtrace`. Check with Process Monitor (filter: `Path contains proxtrace`) or by watching
`%APPDATA%`, `%LOCALAPPDATA%`, `%TEMP%`, and the registry while you run it. The only writes outside its own folder are
the workspace you named — which is the point of it.

**(b) It does not autostart.** No `Run`/`RunOnce` key, no Startup folder file, no scheduled task, no service. The two
exceptions are both things you asked for and both are visible: `proxtrace register` adds an *uninstall* entry so Windows
Settings has a Remove button, and nothing else.

**(c) It listens on loopback only.** `Get-NetTCPConnection -State Listen | ? OwningProcess -eq <pid>` shows an address
of `127.0.0.1` and nothing else, and only while a session is open. With the window closed there is no listening socket,
because there is no process.

**(d) It talks to three hosts, and two of them are GitHub.** While a session is open, traffic to Cloudflare (the tunnel).
When the launcher opens, one GET to `api.github.com`. When you ask for a helper, a download from `github.com`. Idle,
with the window closed, nothing at all. `grep -rn "https://" crates --include=*.rs` is the whole list, and the code is
in the download's source.

**(e) It starts two kinds of child process.** `cloudflared`, and tool programs you approved. Nothing else, ever — look at
the process tree while a session runs (`Get-CimInstance Win32_Process | ? ParentProcessId -eq <pid>`). A tool you did
not approve is listed but never started.

**(f) Nothing happens without a record.** Every act has an intent line written and flushed *before* it, and an outcome
line after it, in a chain each line of which carries the hash of the previous one. `proxtrace report` will tell you if
the chain has been broken. This is tamper-*evident*: somebody who deletes lines leaves a chain that still verifies, and
that limitation is written down in [`SECURITY.md`](SECURITY.md) §3 rather than hidden.

**(g) It asks.** By default every operation that changes something waits for a person, and an ask nobody answers is
refused after two minutes rather than allowed. Nothing unanswered ever becomes a yes. A session run with no window at
all refuses every ask with the reason.

**(h) It can be removed completely.** `proxtrace uninstall` deletes settings, record, helper, pins, approvals and
per-folder policies, then the program. Deleting `%APPDATA%\proxtrace` and the `.exe` files is equally complete —
there is nothing in the registry, no app data elsewhere, no cache, no log.

**(i) The update path is signed, and refuses anything else.** `latest.json` names the version and the blake3 of
`proxtrace.exe`, signed by a key whose public half is compiled into the program. `proxtrace key` prints that key's
fingerprint — `04A9 0356` for 2.x — in a form you can read out loud. An update signed by any other key is refused, and
the refusal names both fingerprints. Accepting a new key is a separate command with `--yes`, and it writes a line in the
record.

**(j) The source is the program.** `cargo build --workspace --release` from this repository produces the same program,
from the same 98 files and 71 dependencies pinned in `Cargo.lock`. The release workflow is in the repository
(`.github/workflows/release.yml`) and it cannot sign anything: it does not hold the private half of the release key.

## 2. Verifying a download, in four commands

```powershell
Get-FileHash .\proxtrace.exe -Algorithm SHA256          # compare with the .sha256 beside it on the release page
.\proxtrace.exe --version                               # the version is in the binary, not in a file next to it
.\proxtrace.exe key                                     # the release key this build carries, as a fingerprint
.\proxtrace.exe update --check                          # what it would take, and what it refuses without a signed manifest
```

If the hash does not match, stop: that file is not the file that was released, and no amount of "it is probably my
antivirus" makes that untrue.

What the hash proves is that the bytes did not change in transit. What it does not prove is who built them — that is
what the signature on `latest.json` is for, and it is checked by the program when it updates itself.

## 3. Running it with less trust than this page asks for

Every one of these is supported today and none of them requires a code change.

- **A separate Windows account.** Run Proxtrace in a standard user account that cannot read the folders you care about.
  Every tool then runs with *that* account's rights, which is the whole point of the account being separate.
- **A copy of the folder, not the folder.** Open `work-copy` rather than `work`; copy the results back yourself. The
  agent's edits are then ordinary diffs you review, not writes into your tree.
- **No tunnel.** `proxtrace serve --workspace DIR --port 41000` with no helper: the agent has to be on the same machine.
  Nothing leaves it. Everything else — the code, the signature, the folder line, the record — is identical.
- **Deny by default, then allow one thing.** `proxtrace policy --workspace DIR --deny read --deny write --deny delete
  --deny env`, then add the single capability the session actually needs. The policy file refuses to accept a
  capability it does not have, rather than ignoring it.
- **Remove the two dangerous tools.** Delete `px-pwsh.exe` and `px-shot.exe` from the tools folder. Their capabilities
  are then gone: an agent cannot ask for a program that is not there, and the refusal says so.
- **A short leash.** `proxtrace settings --seconds 10 --memory-mb 512 --total-mb 1024` — every tool call is stopped at
  ten seconds and half a gigabyte.
- **Watch the record.** `Get-Content -Wait %APPDATA%\proxtrace\audit\<hash>\session.jsonl`. It is written before every
  act, so reading it while a session runs is reading what is about to happen.
- **A virtual machine.** It is a Windows binary with no installer; copying it into a VM and running it there is a
  complete answer to "what does it touch", because the VM will tell you.

## 4. The three things that are actually dangerous

This page would be marketing if it did not say this plainly.

1. **`px-pwsh` is a shell.** It runs arbitrary PowerShell with your rights and can leave the folder. The folder line
   does not apply to what a shell does; it cannot. This is a deliberate reversal of an earlier refusal to build one
   (spec §8.1, §8.2zzb). If you are not willing to read a command line before pressing `y`, **delete `px-pwsh.exe`**.
2. **`px-shot` captures your whole screen.** Every window, every message, whatever was open. It writes inside the
   workspace, which is the only part of the promise it can keep.
3. **A tool program is a program.** It runs with your rights. Approving one by hash is the entire boundary between you
   and it, so treat "a tool somebody sent me" exactly as you would treat "a program somebody sent me", because it is
   the same thing. The seven tools that ship here can be read; anything else in that folder, read first.

The tunnel is a fourth, smaller one: traffic through it passes through Cloudflare, as with any tunnel. If that matters,
use loopback.

## 5. What this page is not claiming

- It is not claiming there are no bugs. There is no outside audit, no fuzzing of the parser, and no professional
  review — [`ADVERSARIAL-TESTING.md`](ADVERSARIAL-TESTING.md) is the honest account of what testing exists.
- It is not claiming the record cannot be deleted. It is tamper-evident, not tamper-proof.
- It is not claiming a tool is sandboxed by the operating system. It is not; it has a job object with limits, which is
  resource containment.
- It is not claiming a reproducible build. Two builds of the same source are not byte-identical today, because the
  toolchain is pinned but the build path is not. The source is the argument, not bit-for-bit equality.
- It is not claiming the release key is beyond compromise. It is one key held by one person, and the answer to a stolen
  key is the fingerprint check and `proxtrace key trust`, by hand, on purpose.

## 6. If you still do not trust it

Then do not run it. That is a reasonable answer to an unsigned binary from one author, and this project would rather you
ran it in a VM or not at all than ran it on faith. What it does offer, for the person who wants to check rather than
believe:

- the six files to read, in order, are listed in [`SECURITY.md`](SECURITY.md) §6 — about 1 200 lines in total;
- `cargo test --workspace` runs 627 tests, named after the things they refuse;
- the ten-minute attack checklist is in [`ADVERSARIAL-TESTING.md`](ADVERSARIAL-TESTING.md) §4;
- and if you find something that is wrong, privately is the right way to say so: `../SECURITY.md`.
