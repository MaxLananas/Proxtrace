# Lending a folder

One page on the one feature that reaches outside the workspace, because it is the one most likely to be asked about.

## What it is

An agent's whole world is the folder somebody opened. Sometimes the answer is in a folder that is not that one — the
invoices, the CSV somebody exported, a shared drive — and the honest choices are "copy it in" or "let the agent read it
where it is". This is the second one, made small.

## The three commands

```
proxtrace lend D:\paperwork --workspace C:\work\site      # lent as @paperwork
proxtrace lend D:\paperwork paper --workspace C:\work\site # lent as @paper
proxtrace unlend paper --workspace C:\work\site            # taken back, folder untouched
proxtrace policy --workspace C:\work\site                  # lists it with everything else
```

The line it writes lands in that folder's `policy.json` inside `%APPDATA%\Proxtrace\workspaces\<hash>\`, as
`paper=D:\paperwork`. It survives a restart. Nothing is written inside the lent folder, ever.

## What the agent sees

`GET /px1/self` lists `"lent": ["@paperwork"]`. The agent then asks for `@paperwork/march.pdf` and gets it, and
`@paperwork` alone lists the folder.

A leading `@` names a lent folder and nothing else: `@taxes/x` is `px1.jail.unknown_lend`, not a file called `@taxes`.
An `@` anywhere else in a name is ordinary, so `notes/@home.txt` still works.

## What it cannot do

| Attempt | Answer |
|---|---|
| write, edit, mkdir, delete, undo inside it | `px1.jail.lent_read_only`, before the policy is consulted |
| hand a lent path to a tool | `px1.jail.lent_read_only` — a tool is a program this app did not write |
| `@paperwork/../../etc/passwd` | `px1.jail.parent_escape` |
| read it while the `lend` row is off | `px1.policy.denied` (the row is off by default) |
| lend a folder inside the workspace | refused: it is already open, with your ignore list on it |
| lend a file, a missing folder, a relative path | refused, with the line named |
| lend more than eight | refused: a list of twenty is a list nobody checked |

## Why the list is not a file in the workspace

The notes called it `.harnessallow`, and the shape is right: a person lists what an agent may also touch. The placement is
what had to change. The workspace is writable by the agent, so a file inside it that grants access is a permission slip
the prisoner can sign. `.harnessignore` can live there because its only power is to take things away (see D-111);
granting is a thing only a person does, from the app's own folder.

## Why read only

Because the ask was "let it read this", and a lend that grew a write bit would grow it silently: nobody re-reads a list
they wrote a month ago. If somebody wants an agent to *change* a folder, that is what opening that folder as the
workspace is for — the whole policy, the journal and the undo come with it.
