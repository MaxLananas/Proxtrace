# The folder line

The promise is one folder. The folder line is the code that keeps it: **one function takes the name an agent gave and
returns a real path inside the workspace, or a refusal.** It is the only way a name becomes a file operation — the app's
own operations go through it, and the app checks a tool's path arguments through it before the tool ever sees them.

Source: `crates/core/src/jail.rs` (the lexical half and the refusal table), `crates/platform` (the real half: asking
Win32 where a file actually landed). Tests: `cargo test -p proxtrace-core jail`.

## Two halves, both required

**1. Lexical.** Refuse anything that could name a place outside the workspace, before touching the disk. This is cheap
and it catches the honest mistakes — and every dishonest one that is spelled.

**2. Real.** After the platform opens the file, ask it for the final path and check *that*. A symlink, a junction or a
short (8.3) alias can pass the first half and still land outside the folder. The second half needs Win32 — it is
`kernel::Platform::canonical` — and it is the reason `crates/platform` exists.

A path that fails either half is refused. A path that passes both is still only *admitted*: the policy and the
capability check come after, and they can still refuse it.

## The twelve refusals

Every one has a stable code. An agent that reads the code once has read the rule, and every spelling of the same escape
gets the same code — trying again differently is trying again.

| code | what it refuses | why |
| --- | --- | --- |
| `px1.jail.empty` | the empty string | there is no such file |
| `px1.jail.control_character` | any character below 0x20 | a null byte truncates a name in most of the C below us |
| `px1.jail.illegal_character` | `* ? " < > |` | wildcards and redirection characters in a name are a different language being spoken |
| `px1.jail.rooted` | a leading `\` or `/`, and `\\?\` / `\\.\` prefixes | paths are relative to the workspace; a rooted path names somewhere else |
| `px1.jail.drive_letter` | `C:…` | that is a different volume, which is a different folder |
| `px1.jail.unc_path` | `\\server\share` | a network path is not in the folder, and its latency is not this program's to explain |
| `px1.jail.parent_escape` | `..` that climbs above the top | the escape, in its plainest form |
| `px1.jail.reserved_name` | `CON`, `PRN`, `AUX`, `NUL`, `COM1`… and their extensions | Windows device names resolve to devices, not files |
| `px1.jail.alternate_stream` | any `:` in a name | `file.txt:secret` is a second file that no listing shows |
| `px1.jail.trailing_dot_or_space` | `name.` and `name ` | Windows silently strips them, so the name the agent asked for and the file it got are different |
| `px1.jail.component_too_long` | a component over 255 characters | Windows refuses it below us, and a refusal above is a better sentence |
| `px1.jail.ignored` | a path matched by the folder's ignore list | the policy's own hiding, which can add hiding but never remove it |

Two more refusals exist for the *real* half, because they are not about spelling:

| code | when |
| --- | --- |
| `px1.jail.outside_root` | the path lexically inside the folder resolved, once opened, to somewhere else |
| `px1.jail.unknown_path` | the platform could not say where the file landed, so nothing can be promised about it |

The list is `RefusalKind::ALL` in the source, and there is a test that every kind has a code and that the code a
document names is a code the program sends. A refusal that a note tells an agent to act on and the program never sends
is a note that sends an agent looking for something that will not arrive.

## What "canonical" means here, and why it is the platform's job

On Windows, the string an agent gave you is not the path you will end up using. `Get-ChildItem` and `std::fs` both go
through a chain that resolves junctions, follows symlinks, applies 8.3 short names, strips trailing dots, and accepts
`C:` as "the current folder on C". To know where a file actually is, you have to **open it and ask the handle** — that
is `GetFinalPathNameByHandleW`, and it is why the second half is not a string comparison.

What the app then does is compare components: the final absolute path must start with the workspace's own components,
component for component, with case folded on Windows. A prefix match on a string would accept `C:\work2` for
`C:\work`; a component comparison does not.

## The two other places this matters

**Tool path arguments.** A tool declares an argument as `path`, and the app admits it through the folder line *before*
the tool is called. That is deliberate: a tool is somebody else's code, so the check has to happen on the side that
cannot be replaced by a different build. A tool that then re-opens the path itself is trusting the app's answer, which
is the only arrangement where the promise is kept for a tool nobody has read.

**Process working directories.** `px-pwsh` and `px-run` take a `cwd`, and it is admitted through the folder line like
anything else. That is the one part of the promise a shell can still be held to: what the *command* does with its
working directory is outside reach, but where it starts is not.

## What the folder line does not promise

- **It does not sandbox a shell.** `pwsh` can run `cd ..` — or `cd C:\` — and everything after that is the shell's
  business. The folder line governs the app's file operations and the *starting* point of a tool, nothing more.
- **It does not stop a tool program.** A tool is a program with your rights. It can ignore the workspace argument
  entirely, and the app would never know. The defence is the approval list, not the folder line.
- **It does not invent an OS sandbox.** There is no AppContainer, no restricted token, no filter driver. The jail is a
  code path, and a code path is what an audit can check — which is the trade being made, deliberately, over a Windows
  facility that would have been harder to test and impossible to read in a diff.
- **It does not resolve hard links.** Two names for the same file are the filesystem's business; a hard link inside the
  workspace pointing at a file outside it is the same file, and the final-path check cannot tell them apart once opened.
  This is a genuine limitation, and it is written here rather than discovered.
