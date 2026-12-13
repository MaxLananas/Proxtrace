# Security

This is the document to read if your question is "what could go wrong". It is written to be checkable: every claim here
names the file and, where there is one, the test that holds it. Where something is **not** defended, it says so in the
same voice as the rest — a security document that only lists what works is a sales document.

The promise, in one paragraph: **an agent that has been read a code by the person at this machine can read and write
inside one folder, and nothing else, while a record of every act is written outside that folder before the act happens,
and the person can take any single act back by refusing it.** The rest of this page is what "and nothing else" is worth.

---

## 1. The adversaries

| adversary | what they want | what they can do from where they are |
| --- | --- | --- |
| **A scanner on the internet** | to find a service, then a way in | the tunnel address is public for the life of the session. They can send requests; every one is refused at the gate |
| **Somebody who has the address** | to act as the agent | needs the agent's **private key**, the **session id**, a fresh clock and an unused nonce. Any of those missing is one refusal |
| **The agent, including a prompt-injected agent** | to do something you did not agree to | this is the assumed adversary. It is inside the gate and must be defended against by the folder line, the policy and the record, not by the gate |
| **A malicious tool program** | your machine | a tool runs with your rights. It is defended against only by *not being installed*: the approval list is the whole boundary, and it is by hash |
| **A local process** | your machine's Proxtrace state | it can write to `%APPDATA%\proxtrace` and approve tools, read the record, or run the program as you. There is no privilege boundary between you and it, and this program does not pretend to make one |
| **Hostile environment** | nothing | disk full, clock jump, sleep/resume, antivirus lock, tunnel flap, 1×1 terminal, unicode names. These are treated as adversaries too, because a program that panics when the disk fills is a program that lost the record |

The design assumption is the third row: **the agent is inside**. Everything that matters is arranged so that an agent
that is trying to escape the folder has nothing to try it with.

## 2. The defences, in the order a request meets them

**(1) Loopback, and only loopback.** The server binds `127.0.0.1`. It never binds `0.0.0.0`, there is no setting that
makes it, and the tunnel is the only way in from outside. A firewall prompt is expected once; Proxtrace never adds a
firewall rule itself.

**(2) A bounded parser.** 8 KiB of headers, 1 MiB of body, one request per connection, no chunked-plus-length ambiguity,
no obs-fold, no duplicate signature header where the last one wins. Reading an unbounded body is the cheapest attack
there is, so it is not available. `crates/server/src/http1.rs`.

**(3) A twelve-character code, read out loud.** Pairing is the only way to become an agent, the code exists only on the
screen and in memory, it is single-use, it expires in five minutes, and a wrong guess starts a 30-second cooldown. The
code is never sent over the network to anybody, and never written to the record.
`crates/core/src/pairing.rs`, `crates/server/src/pairing.rs`.

**(4) A signature over everything that matters.** Ed25519 (`ed25519-dalek`), over
`px1sig-v1 \n method \n path \n hex(blake3(body)) \n ts \n nonce \n session`. Timestamp inside 30 s, nonce remembered
for 120 s, session id checked against the one this run issued. **Every reason is one refusal code**
(`px1.auth.bad_signature`); the server does not say whether the key, the clock, the nonce or the session was wrong,
because that answer is a probe oracle.

**(5) One agent at a time, and only for this run.** A second pairing while somebody is in is refused. There is no
"remember me" between runs: every start is unpaired, and the file that survives holds the agent's *name* and nothing
else.

**(6) The folder line, twice.** Lexically, then after the platform has opened the file and reported where it actually
landed. A symlink, a junction or a Windows 8.3 alias can pass the first check and still be outside; the second check is
what catches it. Twelve kinds of refusal, each with its own code. [§`JAIL.md`](JAIL.md) is the detail.

**(7) One pure policy function, and a row per tool.** `allow`, `deny` or `ask`, computed from four capabilities, path
grants and the tool's own row. It is a pure function so it can be tested exhaustively, and so there is exactly one
place where "may this happen" is answered.

**(8) A question, when the answer is not obvious.** Anything that changes something asks by default. The request is
held on its own thread; the window answers through a mutex that is never held across the wait, which is what keeps a
deadlock from ever being possible between "waiting for a person" and "drawing the screen".

**(9) A budget, so a loop ends in a sentence.** 500 operations per session. Not a rate limit — a runaway agent ends
with `px1.budget.exhausted` rather than a full disk.

**(10) A record written before the act.** Two lines per act — intent, then outcome — chained: each line carries `seq`,
the hash of the previous line and its own blake3. The chain is in the app's own folder, outside the workspace, so the
agent cannot read it or edit it. `crates/core/src/audit.rs`, verified by `proxtrace report`.

**(11) Nothing outlives the window.** cloudflared and every tool process run in Win32 job objects with
`KILL_ON_JOB_CLOSE`: closing the window kills the tunnel and the tools, and no orphan tunnel survives a crash. There is
no service, no driver, no scheduled task and no autostart.

**(12) A signed release.** `latest.json` names the version and the blake3 of `proxtrace.exe` and is signed by a key
whose public half is compiled into the app. An update signed by a key this machine has not seen is refused with both
fingerprints named, and can only be accepted deliberately with `proxtrace key trust`. The release workflow cannot sign:
it does not hold the private half.

## 3. What is **not** defended

This is the part that matters. Every item here is a real property of the program, not a caveat.

**A shell leaves the folder, by design.** `px-pwsh` runs arbitrary PowerShell with your rights. `Get-ChildItem ..\..`
works. `Remove-Item -Recurse` on a path outside the folder works, if your account may. The folder line is not applied
to what a shell does — it cannot be — and the program's answer is to say so in the manifest, ask every time, require an
explanation, and record it. If you cannot accept that, remove `px-pwsh.exe` from the tools folder and the capability is
gone. This was a deliberate reversal of an earlier refusal to build a shell at all (spec §8.1, §8.2zzb).

**A screenshot is the whole screen.** `px-shot` captures every window, including the ones that are none of the agent's
business. It writes inside the workspace, which is the smaller half of the promise.

**The tunnel is Cloudflare's.** TLS terminates at Cloudflare's edge, and cloudflared then forwards to loopback. That
means the *content* of a session passes through a third party in a form they can read, exactly as any tunnel works. The
address is public while the session is up, and Cloudflare sees who connects to it. If that is not acceptable, run with
no tunnel: `--port` on loopback and an agent on the same machine. Nothing in the protocol requires the tunnel.

**The address is enough to knock.** Anyone who has the tunnel URL can open a connection and get a `401`. They learn
that something is listening; they do not learn what routes exist, because unknown paths are answered after the gate.

**The approval list is a local file.** A process running as you can add an entry to `tools.json` and approve a
program. There is no local privilege boundary here and it would be dishonest to imply one: anybody who can run code as
you can already run anything as you. The approval list protects you from *the agent*, not from *yourself*.

**The record is tamper-evident, not tamper-proof.** A chain that verifies proves that no line was edited or reordered.
It does not prove that the file is complete: somebody who deletes the last twenty lines, or the whole file, leaves a
chain that verifies. Nothing is written to a second location, there is no external timestamp, and there is no
append-only medium.

**Nothing is encrypted at rest.** `settings.yaml`, `policy.yaml` and the record are plain files readable by your
account (and by an administrator). The redaction setting is about what is *written*, not about who can read it.

**A tool program is not sandboxed.** It runs with your rights under a job object that caps memory, CPU, process count
and wall clock. That is resource containment, not a security boundary: a malicious tool can read your files. The only
defence is that you approved it by hash — so approve programs you have read, and treat "a tool somebody sent me" the
same way you would treat "a program somebody sent me", because it is the same thing.

**The release key is one key, held by one person.** There is no threshold signature, no HSM, and no separate signing
machine. If the private half is lost, a new key means `proxtrace key trust` on every machine by hand (which is the
deliberate friction). If it is stolen, the theft is detectable only by the fingerprint changing — which is why that
change is refused loudly rather than accepted quietly.

**cloudflared is fetched, not built here.** When there is no helper anywhere and a terminal is attached, the app fetches
Cloudflare's own release over https, prints its hash, and can be pinned with `--expect` or `--pin`. That proves which
file arrived, not who built it. Cloudflare's release is a third-party program that runs with your rights.

**Windows-only, and one author.** There has been no external audit and no third-party security review. The code has
never been through a professional pentest. `spec/RED-TEAM.md` is a program of adversarial tests, and
[`ADVERSARIAL-TESTING.md`](ADVERSARIAL-TESTING.md) is honest about how much of it is actually implemented.

**A deleted workspace is deleted.** `proxtrace delete DIR` removes a folder the person opened, everything in it and the
rules for it, with no undo. It refuses a folder too close to the root of the drive, and it asks once without `--yes`.

## 4. The scenarios, worked through

| what happens | what the person sees | what the agent can do |
| --- | --- | --- |
| A scanner finds the tunnel URL | nothing | send requests. Every one is `401` before the route is even looked at |
| Someone guesses pairing codes | the code, and a cooldown after a wrong guess | the code is 12 characters from a 32-symbol alphabet (~10¹⁸), single use, five minutes, and one wrong guess costs 30 seconds |
| The agent is prompt-injected mid-session | an ask, if it changes something | whatever the policy allows. The folder line and the record still hold; the *person* is the last line of defence for "it asked for something odd" |
| The agent asks for `../../` | nothing, or an ask | `px1.jail.parent_escape`. Every spelling is the same refusal |
| The agent tries to write outside via a symlink | nothing, or an ask | refused at the second half of the folder line, after the file is opened and its final path is known |
| A malicious tool is dropped in the tools folder | it is listed as *not approved*, and does not run | nothing. Discovery is not permission |
| The person walks away mid-session | the session stays open, asks time out after 120 s | refuses rather than allows. Nothing unanswered ever becomes a yes |
| The laptop is stolen, mid-session | the tunnel dies with the process | nothing: nothing survives the process, and the next start is unpaired |
| The record is edited afterwards | `proxtrace report` reports the break | the agent's acts are still there; a break is loud rather than silent |
| A release is published by somebody else | the update is refused, both fingerprints named | nothing: the manifest signature does not verify against the key in the binary |

## 5. The cryptography, plainly

- **Ed25519** for request signatures (RFC 8032, via `ed25519-dalek`). The private key never leaves the agent; the app
  only ever holds a public key.
- **BLAKE3** for the body hash, the record chain and every file hash (`expect`, tool approvals, release manifests).
- **Nothing else.** No homegrown cipher, no hand-rolled MAC, no key derivation invented here — the only "invented"
  part is the canonical string, and that is a formatting decision, not a cryptographic one. It is spelled out in
  [`PROTOCOL.md`](PROTOCOL.md) so it can be checked byte for byte.
- **Base64** is standard, with padding, everywhere.

## 6. How to check this page instead of believing it

```bash
cargo test --workspace                     # 626 tests; the security ones are named after what they refuse
cargo test -p proxtrace-core jail          # the folder line, kind by kind
cargo test -p proxtrace-core auth          # signatures, skew, replay
cargo test -p proxtrace-server --test server   # the gate, the questions, the refusals
grep -rn "px1.jail" crates/core/src/jail.rs    # the twelve refusals and their codes
```

The files to read, in the order that answers the most questions per line:

1. `crates/core/src/jail.rs` — ~330 lines, the folder line, and the only function that turns a name into a path.
2. `crates/core/src/auth.rs` — ~200 lines, the canonical string and the one refusal.
3. `crates/core/src/policy.rs` and `perm.rs` — the decision, and what a tool does unasked.
4. `crates/server/src/lib.rs` § `gate` and `tool_call` — the order, and the one explanation gate.
5. `crates/app/src/approval.rs` — ~100 lines, the whole tool boundary.
6. `crates/core/src/audit.rs` — the chain.

## 7. Known weaknesses, kept as a list

These are in `notes/OPEN-ISSUES.md` with numbers, because a weakness that only exists in a document like this one is a
weakness that gets forgotten:

- The red-team program (`spec/RED-TEAM.md`) is **mostly not implemented**, and its coverage checker has drifted out of
  agreement with the spec and is not in CI. See [`ADVERSARIAL-TESTING.md`](ADVERSARIAL-TESTING.md) § 3.
- `pwsh` and `shot` have **no red-team pass** at all, and they are the two tools whose authority is outside the folder.
- `pwsh` has **no allowlist or denylist**: every call is a person's decision, which is tiring in exactly the way that
  makes people stop reading questions.
- Unpairing mid-session is **the `F` key**, which is not discoverable. Sessions now start unpaired, which removes the
  worst case, but a person who wants the agent out *now* still has to know about a key.
- The record has **no external anchor**: completeness is not proven, only integrity.
- There is **no audit of this program by anybody else**, and saying so is the most useful sentence on this page.

## 8. Reporting a problem

`SECURITY.md` at the root of the repository is how: what to send, what not to send, and what to expect. Short version:
open a private security advisory on GitHub, or mail the maintainer if you have the address, and please do not open a
public issue with a working escape in it.
