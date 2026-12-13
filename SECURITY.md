# Reporting a security problem

Proxtrace opens a folder on somebody's machine to a program somebody else wrote. A way past the folder line, past the
signature check, or past the approval of a tool is a real problem, and this page is how to say so without telling
everybody at once.

## How to report

**Preferred: a private security advisory on GitHub.**
<https://github.com/goldggs/Proxtrace/security/advisories/new> — it is private between you and the maintainer, it can
hold the details and any proof of concept, and it is where a fix and a credit get recorded.

**Please do not open a public issue with a working exploit in it**, and please do not post one on social media before
there is a fix. The exception is a problem that is already being exploited in the wild; say so in the advisory and it
will be treated as urgent.

If GitHub is not an option for you, an ordinary issue that says only *"I have a security problem and would like a
private channel"* — with no details — is enough to start.

## What to send

- **Version**, from `proxtrace --version`, and how you got the build (release download, or built from source).
- **What you did**, as a list of steps: the command, the request, the tool, the policy setting.
- **What happened**, and what you expected instead. A response body or a `code:` line is ideal.
- **The environment**: Windows version, whether a tunnel was open, whether `px-pwsh` or `px-shot` was in the tools
  folder.

**What not to send:** your private key, a session id from a live session, the pairing code, or the contents of a file
you did not write. None of those are needed to demonstrate a problem, and a report is not the place for them.

## What to expect

This is a project with one maintainer, and it will say what it can rather than what a template says:

- **An acknowledgement** when the report is read — days, not hours.
- **An assessment**: whether it is a bug, a design decision that was wrong, or working as documented. The third answer
  is a real answer, and [`docs/SECURITY.md`](docs/SECURITY.md) §3 is where "working as documented" is written down in
  advance — the shell that leaves the folder, the screenshot that captures the screen, the record that is
  tamper-evident rather than tamper-proof.
- **A fix in the next release**, with the reasoning in `notes/DECISION-RECORD.md` and the problem in
  `notes/OPEN-ISSUES.md`, in the same voice as everything else.
- **Credit** in the release notes, by whatever name you ask for or by none.

There is **no bug bounty**. There is no money behind this project to pay one, and pretending otherwise would waste your
time.

## What is in scope

Everything in this repository that ships: `proxtrace.exe`, the seven `px-*` tools, `clients/proxtrace_agent.py`, and the
release process (the manifest, the hashes, the signing key, the workflow).

Things that are worth reporting even though they are documented:

- a way **out of the folder** that is not `px-pwsh` doing exactly what a shell does;
- a request that is **acted on without a valid signature**, or a valid signature that can be **replayed**;
- a **pairing** that can be completed without a person, or a code that can be guessed inside its cooldown;
- a **tool program started without approval**, or an approval that survives a change to the file;
- a **record line that can be edited** without the chain noticing, or an act that happens **without an intent line**;
- an **update** accepted from a key this machine has not accepted before;
- anything that **leaves the machine** beyond the three hosts listed in [`docs/PRIVACY.md`](docs/PRIVACY.md).

Things that are not vulnerabilities, because they are the design:

- `px-pwsh` can run a command that reaches outside the folder, or does something destructive *you approved*;
- `px-shot` captures windows that are not the agent's business;
- a tunnel's traffic is visible to Cloudflare;
- a local process running as you can edit `%APPDATA%\proxtrace` and approve a tool — there is no privilege boundary
  between you and a process you are running;
- deleting the record file defeats tamper-evidence. Integrity is what the chain proves; completeness it cannot.

If you think one of those *should* change, that is a design conversation worth having — open an ordinary issue and it
will be had.

## The one thing that would be worst

An escape that works **silently**, leaving a record that looks clean. If you find one of those, send it privately and
say so in the first line.
