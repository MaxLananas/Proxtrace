* [Harness Arena-first](ARENA-HARNESS.md) : tours, checkpoints, pauses, contrats de sortie, références et limites.

* [Multi-agents sans programmation](MULTI-AGENTS-SIMPLE.md) : installer l’archive complète, inviter des agents et créer une mission par formulaires.
* [Validation du parcours guidé](MULTI-AGENTS-SIMPLE-VALIDATION.md).

# Multi-agents

* [Guide opérationnel multi-agents](MULTI-AGENTS.md) : architecture, appairages séparés, mission complète, commandes terminal et limites Arena.
* [Validation multi-agents](MULTI-AGENTS-VALIDATION.md) : tests réels du transport, clients simulés et limites du contrôle PC.

# The documentation

Proxtrace publishes one folder from one machine to one agent at a time, records every act before it happens, and
stops at a person according to the explicitly selected access profile. The off-default `full` profile is automatic, not per-action approval. Everything below is written against the code in this
repository — where a document and the code disagree, the code is right and the document is a bug.

| document | who it is for | what it answers |
| --- | --- | --- |
| [`NEXT-STAGE.md`](NEXT-STAGE.md) | agent Windows et utilisateur | navigateur multi-tours révocable, UIA isolée, export et pack de validation standard |
| [`PRODUCT-LAB.md`](PRODUCT-LAB.md) | Windows user and integrator | setup, dashboard, evidence ledger, desktop and isolated browser missions |
| [`PRODUCT-VALIDATION.md`](PRODUCT-VALIDATION.md) | reviewer | actual tests and missing interactive validation |
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | somebody deciding whether to trust the shape of it | what the program is made of, what happens to a request, where every file on disk comes from |
| [`PROTOCOL.md`](PROTOCOL.md) | somebody writing a client, or checking ours | the wire: signing, pairing, every endpoint, every refusal, and the numbers the server enforces |
| [`TOOLS.md`](TOOLS.md) | anybody using or writing a tool | the seven programs and the built-in operations, how approval works, and how to write your own |
| [`SECURITY.md`](SECURITY.md) | a reviewer, an auditor, a cautious user | the adversary model, the defences in order, and — at length — what is **not** defended |
| [`JAIL.md`](JAIL.md) | a reviewer of the folder line | how a name becomes a path or a refusal, on Windows, in detail |
| [`PRIVACY.md`](PRIVACY.md) | anybody asking "what does it send" | what is stored, where, what leaves the machine and when, and what redaction does and does not do |
| [`ADVERSARIAL-TESTING.md`](ADVERSARIAL-TESTING.md) | somebody who wants to break it | what is actually tested, what is only *planned*, and how to attack it yourself |
| [`TRUST.md`](TRUST.md) | somebody whose antivirus lit up | why this is not malware, how to verify a download and a build, and how to run it with less trust than this page asks for |

Four pages live outside this folder, and a person looking for them will guess why:
[`../SECURITY.md`](../SECURITY.md) is how to report a vulnerability privately,
[`../TRADEMARK.md`](../TRADEMARK.md) is about the name,
[`../CONTRIBUTING.md`](../CONTRIBUTING.md) is how to change the code — the four rules that are not negotiable, what CI
runs, and where a test goes — and [`../CODE_OF_CONDUCT.md`](../CODE_OF_CONDUCT.md) is how people are expected to treat
each other here, which in this project includes not overstating what the program defends against.

The design itself is not here. `spec/PROXTRACE-SPEC.md` is the specification, section by section, including the
decisions that were reversed and why; `notes/DECISION-RECORD.md` is the reasoning behind each one;
`notes/OPEN-ISSUES.md` is what is not done, and `notes/AUDIT.md` is the one pass that went over the whole repository
looking for what should not be there — secrets, dead code, stale claims, unpinned actions — with what it found and,
more usefully, what it deliberately left alone. Those are the project's own working record and are kept as written, in
order, rather than tidied afterwards — a record that is edited into looking right is not a record.

---

## The repository, file by file

```
crates/app          the program you run: the command line, the window's driver, the session in the middle,
                     the policy files, tool approval, updates, `guide`, the report
crates/core         the kernel, with no I/O and no platform code: the folder line, the policy, the record,
                     the session states, the wire format, signing, error codes. #![forbid(unsafe_code)]
crates/platform     the only crate allowed `unsafe`: the Win32 half of the folder line, job objects, the
                     clipboard, the screen capture, the folder picker
crates/server       HTTP/1.1 on loopback, the auth gate, the routes, the question the person answers, the
                     host that runs tool programs
crates/screen       the window: one pure function per frame, cells in and cells out, plus the driver
crates/tools        the tool protocol and the seven programs: px-find, px-edit, px-run, px-pwsh, px-shot,
                     px-pull, px-push
crates/tunnel       cloudflared supervision, the address in its output, and hash checks for what it fetches
clients             proxtrace_agent.py — the agent's side of the protocol, as a program
spec               PROXTRACE-SPEC.md, RED-TEAM.md, the JSON/YAML schemas, the coverage ledger and checker
notes              DECISION-RECORD.md, OPEN-ISSUES.md, and older working notes kept as they were
assets             logo.svg, logo-256.png, proxtrace.ico, logo-small.svg and build_icon.py — the mark, from the font
                     outlines it was set in to the eight icon frames the program carries
docs               this folder
.github/workflows  ci.yml (build on Windows, test on Linux) and release.yml (build, hash, publish)
Cargo.toml         the workspace; rust-toolchain.toml pins 1.85.1
LICENSE-MIT         the code is under MIT or Apache-2.0, at your choice
LICENSE-APACHE
```

About 33 000 lines of Rust in 98 files, and 627 tests. The split between `app` and everything else is deliberate:
the kernel can be tested without a filesystem, and the server without a socket.

## How it is built and released

- `cargo build --workspace --all-targets` under `RUSTFLAGS=-D warnings`. **A warning is a failure**, in CI and
  locally, because a warning count that drifts is a count nobody reads.
- `cargo test --workspace` on Linux; the Windows job compiles everything including tests but runs them on a machine
  that has Windows, because the platform crate is where the Windows behaviour is and compiling it is the check that
  it still builds.
- A tag `vX.Y.Z` builds `proxtrace.exe` and the seven `px-*.exe` on Windows, hashes them, and publishes them.
  The workflow **cannot sign**: the private half of the release key is not in this repository, and a build machine
  that can sign is a build machine that can be made to sign anything. Signing is a step after CI, and
  `latest.json` — the signed manifest naming the version and the blake3 of `proxtrace.exe` — is uploaded by the
  person who holds the key.
- The public half is compiled into the app. `proxtrace key` prints its fingerprint in a form a person can read out
  loud; it is `04A9 0356` for the 2.x releases. An update signed by any other key is refused, and the refusal names
  both fingerprints.

## Reading order, if you want the short version

1. [`TRUST.md`](TRUST.md), if the question is "should I run this".
2. [`SECURITY.md`](SECURITY.md) § "What is not defended", if the question is "what could go wrong".
3. [`TOOLS.md`](TOOLS.md), because tools are the part that can act outside the folder, and `pwsh` is the whole of
   that argument.
4. [`PROTOCOL.md`](PROTOCOL.md), if you are going to write anything that talks to it.

- [Interface terminal et extension chat-v1](TERMINAL-CHAT.md) : commandes, raccourcis, intégration distante et limites.

- [Validation préalable à l’accès PC étendu](ACCESS-VALIDATION.md) : résultats réels, blocages et tests Windows reproductibles.

- [Exécution PC explicite](HOST-EXECUTION.md) : permission temporaire, commandes contrôlées, révocation et limites.
