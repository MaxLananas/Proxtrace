# Lending a folder — removed in 1.9.0

This page described a feature that no longer exists. It is kept, shortened, because a person who searches for "lend"
in this repository deserves an answer rather than an absence, and because the reasons the feature existed are the
reasons its removal costs something.

## What it was

An agent's whole world is the folder somebody opened. Sometimes the answer is in a folder that is not that one — the
invoices, a CSV somebody exported, a shared drive. From 1.4.0 there was a second way in: a folder could be *lent* to a
session, read only, under a name the agent could type.

```
proxtrace lend D:\paperwork --workspace C:\work\site       # lent as @paperwork
proxtrace lend D:\paperwork paper --workspace C:\work\site # lent as @paper
proxtrace unlend paper --workspace C:\work\site            # taken back, folder untouched
```

The agent then read `@paper/2024/march.pdf`, and `fs.write`, `fs.edit`, `fs.mkdir` and `fs.delete` into a lent path were
refused whatever the policy said. The list lived in the folder's own `policy.json` inside `%APPDATA%\Proxtrace`, not in
the workspace, because a guard the agent can edit is not a guard.

## Why it went

The owner asked for it to be removed completely. The reason that is right is not that it was unsafe — it was written
carefully — but that it was the only place in the protocol where "one folder, and nowhere else" was not literally true.
Every other guarantee, from the jail to the ignore list to the record, was written for one root, and lending was the
exception that every one of them had to be reasoned about twice for.

After 1.9.0:

- there is no `--lend`, no `proxtrace lend`, no `proxtrace unlend`, and no `lend` row on the Policy tab;
- a leading `@` in a path is an ordinary character again;
- `/px1/self` has no `lent` key — an always-empty list would be a promise the jail no longer keeps;
- a `policy.json` written before 1.9.0 still loads, is rewritten without the lend, and says so once, on the tab and on
  the command line.

## What to do instead

Open the folder you want the agent to work in **as the workspace**. That gets the jail, the ignore list, the policy and
the record — everything a lend was trying to borrow, applied to the right folder. It is a real replacement and not an
apology: the only thing lost is having two folders at once, which is exactly the qualification this release removed.

If both folders matter, run two sessions — one per folder — each with its own policy and its own record.
