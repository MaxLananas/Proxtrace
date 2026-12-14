> Évolution produit ultérieure : [PRODUCT-LAB.md](PRODUCT-LAB.md) décrit maintenant assistant, tableau de bord, carnet de preuves, bureau enrichi et navigateur Playwright optionnel. [PRODUCT-VALIDATION.md](PRODUCT-VALIDATION.md) contient la validation actuelle. Les limites « pas de DOM navigateur » ci-dessous concernent le binaire Rust seul et la tranche historique.

> Mise à jour accès PC : profils temporisés `full` automatique / `supervised` réglable et appels bureau Windows désormais implémentés. Les descriptions antérieures « toujours demander » concernent le mode historique, pas `full`. Contrat actuel : [HOST-EXECUTION.md](HOST-EXECUTION.md). UAC non implémenté.

# The wire protocol (px1)

Everything an agent does, it does by making an HTTP request to the machine's local server through the tunnel. There is
no SDK required, no handshake beyond pairing, and no hidden channel: if it is not in this document, the server does not
do it. The same protocol in prose-but-shorter form is printed by `proxtrace guide`, and the same thing as code is
`clients/proxtrace_agent.py`.

An agent reading this instead of `proxtrace guide` is not missing anything. `guide` is for the agent that is about to
connect; this page is for the person reviewing what the connection is.

## Envelope

Every answer, success or refusal, has the same shape. There is no other shape.

```json
{"v": "px1", "ok": true,  "id": "-", "ts": 1760000000000, "result": { }}
{"v": "px1", "ok": false, "id": "-", "ts": 1760000000000,
 "error": {"code": "px1.policy.denied", "detail": "…", "hint": "…", "tool": "fs.write"}}
```

`id` echoes `x-px-id` when the request carried one. `detail` is written for the agent that has to decide what to do
next; `hint` is the sentence that usually ends the conversation.

Status codes are coarse on purpose: `400` bad request, `401` not authenticated, `403` not allowed, `404` no such
route, `405` wrong method, `413` too large, `503` the tool stopped answering. Which refusal it was is in `code`, not in
the status, because a status a proxy could rewrite is not a decision.

## The signed request

Six headers, and the request is refused if any is missing — then one more that is optional:

| header | what it holds |
| --- | --- |
| `x-px-proto` | `px1` |
| `x-px-agent` | the agent's Ed25519 **public** key, standard base64 |
| `x-px-ts` | milliseconds since the unix epoch |
| `x-px-nonce` | any string not used in the last 120 seconds |
| `x-px-sig` | Ed25519 signature, standard base64 |
| `x-px-session` | the session id, or the literal `pair` for the two pairing requests |
| `x-px-id` | *optional.* A request id of the caller's choosing, echoed as `id` in the answer so a client can match a reply to the request that made it. **Not** in the signed string, so it is a label and not a claim — nothing depends on it |

What is signed is this string, joined with `\n`, no trailing newline:

```
px1sig-v1
METHOD
/px1/fs/read
<hex blake3 of the request body>
<ts, the same digits as the header>
<nonce, the same string as the header>
<session id>
```

Everything that could change what happens is inside it. The tunnel address is not, deliberately: the address is
public, and authorization may never depend on it.

- **Clock skew: 30 seconds.** Beyond that: `px1.auth.expired`.
- **Nonce: remembered for 120 seconds.** Reuse: `px1.auth.bad_signature`.
- **One refusal code for every reason.** A wrong key, a stale timestamp, a reused nonce and the wrong session all
  answer `px1.auth.bad_signature` with the same sentence. A server that said which one it was would be a server that
  lets an agent binary-search its way in.

## Pairing

Two requests and one person. Both are signed with `x-px-session: pair`.

```json
POST /px1/pair/begin   {"name": "laptop"}
POST /px1/pair/prove   {"code": "F85BNHZWTZR8"}
```

1. `begin` puts a row in front of the person at the machine: the name the agent chose, and a **twelve character code**
   drawn from `0123456789ABCDEFGHJKMNPQRSTVWXYZ` — no I, L, O or U, because a person reads this out loud and those
   are the four letters people get wrong.
2. The person reads the code to the agent. It is **never sent over the network to anybody**: it exists on the screen,
   and in the server's memory, and nowhere else. It is not logged and it is not in the record.
3. `prove` with the code revokes the code and answers with the session id. That is the single moment an agent can be
   told which session to sign for.

The code is single-use, lives **five minutes**, and a wrong guess starts a **30-second cooldown** so the screen cannot
be flooded with guesses. A refusal by the person is a cooldown too, and the code stays open for the agent that was
meant to have it. Only one agent can be admitted at a time: a second `begin` while somebody is in is refused
(`px1.pair.code_open`, or `px1.session.already_active` once admitted).

**Every run starts unpaired.** The pairing is not remembered between runs — the name of the last agent is, so the note
handed over can say "you were here before and the session id has changed", but the admission is not.

## The endpoints

Paths are relative to the folder and never absolute: `/etc/passwd`, `C:\Windows\win.ini` and `..\..` are all one
refusal, and every spelling of the same escape is the same refusal.

| request | body | result |
| --- | --- | --- |
| `GET /px1/hello` | — | `{state, session, left}` — where this stands, and the operations left |
| `GET /px1/self` | — | the version, every capability and what the policy says about it, every built-in operation, every tool |
| `GET /px1/sys/info` | — | `{os, arch, cpus, host}`. No user name: the account name used to be here and was removed |
| `POST /px1/fs/list` | `{"path": "."}` | names in one folder |
| `POST /px1/fs/read` | `{"path": "a.txt"}` | `{text}` when it is text, `{base64}` when it is not, with size and hashes |
| `POST /px1/fs/stat` | `{"path": "a.txt"}` | size and kind, without the bytes |
| `POST /px1/fs/search` | `{"needle": "x", "path": "."}` | matches with line numbers. The field is `needle`, not `query` |
| `POST /px1/fs/write` | `{"path": "a.txt", "text": "…"}` | replaces the file whole, in one step |
| `POST /px1/fs/edit` | `{"path": "a.txt", "find": "old", "replace": "new"}` | one piece of text; refused when `find` is absent or ambiguous |
| `POST /px1/fs/mkdir` | `{"path": "sub"}` | makes the folder and any missing parent |
| `POST /px1/fs/move` | `{"from": "a", "to": "b"}` | refuses if `b` is taken |
| `POST /px1/fs/delete` | `{"path": "a.txt"}` | a file. No undo |
| `POST /px1/fs/delete` | `{"path": "sub", "expect": 7}` | a folder and everything in it, `expect` being the number of entries below it. A different number is a refusal that names both |
| `POST /px1/env/get` | `{"name": "TEMP"}` | one of twelve harmless names. A name that looks like a secret is refused even if it is on the list |
| `GET /px1/tools` | — | the tool programs this session has, each with its commands |
| `POST /px1/tools/call` | `{"tool": "find", "command": "grep", "args": {"text": "TODO"}}` | one command of one tool |

`/px1/hello` and `/px1/pair/*` are answered before the gate, because they are how an agent becomes somebody the gate
can ask about. Everything else is behind it.

## What the server enforces, in numbers

| limit | value | where it bites |
| --- | --- | --- |
| request body | 1 MiB | `px1.request.too_large`, `413` |
| header block | 8 KiB | `400` |
| clock skew | 30 s | `px1.auth.expired` |
| nonce life | 120 s | replay is `px1.auth.bad_signature` |
| pairing code | 12 chars, 5 min, one use | `px1.pair.expired`, `px1.pair.already_used` |
| pairing cooldown | 30 s after a wrong guess or a refusal | `px1.pair.cooldown` |
| agent name | 64 characters | `px1.pair.bad_name` |
| operations per session | 500 | `px1.budget.exhausted` |
| an unanswered question | 120 s, then refused | `px1.policy.needs_approval`-shaped refusal with the reason |
| one tool call | whatever the manifest asks, ceiling 300 s | `px1.tool.stuck`, `503` |

The operation budget is per session and it is not a rate limit: it is there so a runaway loop ends in a sentence rather
than in a full disk or a flat battery.

## The two refusals an agent is most likely to meet

- **`px1.policy.denied`** — the person said no, or the folder's rules did. If a person said no, their words are in
  `detail` and they are the answer. Asking again in a different spelling is asking again.
- **`px1.pwsh.no_explanation`** — a `pwsh` call that did not say what the command does. Since 2.2.0 that argument
  (`explain`) is required, and the refusal happens *before* anybody is asked, so nobody is interrupted with a question
  the agent has not answered first.

The full list of codes is 102 strings, and every one of them is in the source (`grep '"px1\.' crates`). Two documents
tell an agent to act on these codes, and both are checked against the source by a test: a document naming a code the
program never sends is a document that sends an agent looking for something that will not arrive.

## What the protocol does not have

No websocket, no streaming, no long poll, no push, no callback, no upload endpoint, no way for the machine to contact
the agent first. The agent asks and the machine answers. When nothing is asking, the server is a thread waiting on
`accept` and the tunnel is a pipe with nothing in it.

## Optional extension: chat-v1

`GET /px1/self` advertises `chat-v1` in `extensions`. Existing clients need not use it.
Authenticated, admitted sessions may `POST /px1/chat/poll` with `{"after":0}` to retrieve
`result.messages: [{"id":1,"text":"…"}]`, then confirm the last handled id with the next cursor.
`POST /px1/chat/send` with `{"text":"…"}` queues a real remote message for the terminal.
Both requests use all existing signed headers and fresh nonces. Paused/revoked/ended sessions are refused.
No execution or filesystem permission is granted by chat. Both directions are bounded to 128 messages of 4096
UTF-8 bytes each. Invalid requests and full queues return the existing bad-request envelope.
The channel is volatile, separate from the operation audit, and requires an agent-side polling integration;
there is still no server-initiated network connection or automatic LLM integration.
See [terminal chat](TERMINAL-CHAT.md) for cursor/retry semantics, examples and limitations.

## Optional extension: host-exec-v1

Explicit, session-only authority to execute a program outside the shared folder. Disabled by default and always
requires per-command approval; no automatic mode, persistence or UAC broker. `POST /px1/host/exec` starts an
asynchronous job after approval; `GET /px1/host/status` returns the last job and bounded output;
`POST /px1/host/cancel` requests cancellation. All routes use the existing authentication and replay gate.
See [the complete contract and risks](HOST-EXECUTION.md). `privilege: "user"` describes the initial process,
not an OS sandbox. Workspace filesystem routes are unchanged.


## Autorité multi-agents optionnelle

Le scheduler `proxtrace multi` utilise un port/service distinct et le namespace `/pxm1/`, sans ouvrir les grants du serveur `/px1/` à plusieurs identités. Même canonicalisation de signatures et headers px1 ; session aléatoire propre par démarrage et nonces contrôlés. Le client `multi` conserve `.multi-session`, séparée de la session historique. Les routes sont POST JSON : pair/begin, pair/prove, pair/resume, hello, poll, claim, result, read, create, message, propose. Les routes administratives ne sont pas exposées sur le réseau : la console locale seule accorde/révoque et applique un plan. Les codes ne circulent jamais dans les réponses. Voir [le guide multi-agents](MULTI-AGENTS.md) pour les corps exacts, bornes, retries et limites. Aucun endpoint exec/desktop/browser n’est exposé par ce namespace.
