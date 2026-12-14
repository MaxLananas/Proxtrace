#!/usr/bin/env python3
"""A client for the agent's side of Proxtrace, so connecting is a command rather than an essay.

The app never tells you how to sign; it only tells you when you signed wrong. This is the other half: it makes a key,
asks a person for the code, keeps the session it is given, and then makes signed requests. It is a reference as much
as a tool — every byte of the protocol is in `canonical()` and `send()` below, in about forty lines.

What it needs: Python 3.8 or newer, and `blake3` (`pip install blake3`). Nothing else. Ed25519 is implemented here
from RFC 8032 in sixty lines rather than taking a dependency, because an agent that has to install two packages to
connect will read the document instead of connecting.

    python3 proxtrace_agent.py keygen --key agent.key
    python3 proxtrace_agent.py pair   --address http://127.0.0.1:41000 --key agent.key --name laptop
    python3 proxtrace_agent.py hello  --address http://127.0.0.1:41000 --key agent.key
    python3 proxtrace_agent.py read   --address http://127.0.0.1:41000 --key agent.key --path notes.txt
    python3 proxtrace_agent.py call   --address http://127.0.0.1:41000 --key agent.key \
        --path /px1/fs/write --json '{"path": "notes.txt", "text": "hello"}'

The session id is kept beside the key (`agent.key.session`), so it is typed once per session rather than once per
command. Every run starts unpaired, so `pair` is what a fresh session needs first.
"""

import argparse
import base64
import hashlib
import json
import os
import sys
import time
import urllib.error
import urllib.request
import uuid

PAIR_SESSION = "pair"
SIGNING_SCHEME = "px1sig-v1"
PROTO = "px1"


# ---------------------------------------------------------------------------------------------------------------
# Ed25519, from RFC 8032 section 6. Public domain reference, kept unrolled so it is readable rather than clever.
# ---------------------------------------------------------------------------------------------------------------

_p = 2 ** 255 - 19
_q = 2 ** 252 + 27742317777372353535851937790883648493
_d = -121665 * pow(121666, _p - 2, _p) % _p
_I = pow(2, (_p - 1) // 4, _p)


def _sha512(data):
    return hashlib.sha512(data).digest()


def _inv(x):
    return pow(x, _p - 2, _p)


def _xrecover(y):
    xx = (y * y - 1) * _inv(_d * y * y + 1)
    x = pow(xx, (_p + 3) // 8, _p)
    if (x * x - xx) % _p != 0:
        x = (x * _I) % _p
    if x % 2 != 0:
        x = _p - x
    return x


_By = 4 * _inv(5) % _p
_Bx = _xrecover(_By)
_B = (_Bx % _p, _By % _p, 1, (_Bx * _By) % _p)


def _edwards(P, Q):
    x1, y1, z1, t1 = P
    x2, y2, z2, t2 = Q
    A = (y1 - x1) * (y2 - x2) % _p
    B = (y1 + x1) * (y2 + x2) % _p
    C = t1 * 2 * _d * t2 % _p
    D = z1 * 2 * z2 % _p
    E, F, G, H = B - A, D - C, D + C, B + A
    return (E * F % _p, G * H % _p, F * G % _p, E * H % _p)


def _scalarmult(P, e):
    if e == 0:
        return (0, 1, 1, 0)
    Q = _scalarmult(P, e // 2)
    Q = _edwards(Q, Q)
    if e & 1:
        Q = _edwards(Q, P)
    return Q


def _encodepoint(P):
    x, y, z, _t = P
    zi = _inv(z)
    x, y = x * zi % _p, y * zi % _p
    bits = [(y >> i) & 1 for i in range(255)] + [x & 1]
    return bytes(sum(bits[i * 8 + j] << j for j in range(8)) for i in range(32))


def _clamp(h):
    a = int.from_bytes(h[:32], "little")
    a &= (1 << 254) - 8
    a |= 1 << 254
    return a


def public_key(seed):
    """The 32 bytes that go in the `x-px-agent` header."""
    h = _sha512(seed)
    return _encodepoint(_scalarmult(_B, _clamp(h)))


def sign(seed, message):
    """The 64 bytes that go in `x-px-sig`."""
    h = _sha512(seed)
    a = _clamp(h)
    A = _encodepoint(_scalarmult(_B, a))
    r = int.from_bytes(_sha512(h[32:] + message), "little") % _q
    R = _encodepoint(_scalarmult(_B, r))
    hram = int.from_bytes(_sha512(R + A + message), "little") % _q
    S = (r + hram * a) % _q
    return R + S.to_bytes(32, "little")


# ---------------------------------------------------------------------------------------------------------------
# The protocol.
# ---------------------------------------------------------------------------------------------------------------


def canonical(method, path, body, ts_ms, nonce, session):
    """What is signed. Every field an attacker could change is in here, and the tunnel address is not."""
    body_hash = blake3_hex(body)
    return "\n".join([SIGNING_SCHEME, method, path, body_hash, str(ts_ms), nonce, session]).encode()


def blake3_hex(body):
    try:
        import blake3
    except ImportError:
        sys.exit(
            "this client needs the blake3 package: pip install blake3\n"
            "(the body hash is blake3, and there is no blake3 in the standard library)"
        )
    return blake3.blake3(body).hexdigest()


def session_path(key_path):
    return key_path + ".session"


def load_seed(key_path):
    with open(key_path, "r", encoding="utf-8") as handle:
        text = handle.read().strip()
    if text.startswith("{"):
        text = json.loads(text).get("seed", "")
    for decode in (lambda s: base64.b64decode(s + "=" * (-len(s) % 4)), bytes.fromhex):
        try:
            seed = decode(text.replace("-", "+").replace("_", "/"))
        except Exception:
            continue
        if len(seed) == 32:
            return seed
    sys.exit("%s is not a 32 byte key; run keygen to make one" % key_path)


def load_session(key_path):
    try:
        with open(session_path(key_path), "r", encoding="utf-8") as handle:
            return handle.read().strip() or None
    except FileNotFoundError:
        return None


def save_session(key_path, session):
    with open(session_path(key_path), "w", encoding="utf-8") as handle:
        handle.write(session + "\n")


def send(address, seed, method, path, body, session):
    """One signed request. This function is the whole of what an agent has to implement."""
    ts_ms = int(time.time() * 1000)
    nonce = uuid.uuid4().hex
    message = canonical(method, path, body, ts_ms, nonce, session)
    signature = sign(seed, message)
    request = urllib.request.Request(address.rstrip("/") + path, data=body, method=method)
    request.add_header("x-px-proto", PROTO)
    request.add_header("x-px-agent", base64.b64encode(public_key(seed)).decode())
    request.add_header("x-px-ts", str(ts_ms))
    request.add_header("x-px-nonce", nonce)
    request.add_header("x-px-sig", base64.b64encode(signature).decode())
    request.add_header("x-px-session", session)
    request.add_header("content-type", "application/json")
    try:
        with urllib.request.urlopen(request, timeout=150) as reply:
            return reply.status, reply.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as refused:
        return refused.code, refused.read().decode("utf-8", "replace")
    except urllib.error.URLError as unreachable:
        sys.exit("could not reach %s: %s" % (address, unreachable.reason))


def ask(args):
    """A request with the stored session, or a clear sentence about why there is not one yet."""
    seed = load_seed(args.key)
    session = args.session or load_session(args.key)
    if session is None:
        sys.exit("this key has no session yet: run pair first, or pass --session")
    return send(args.address, seed, args.method, args.path, args.body, session)


def show(status, text):
    print("status: %d" % status)
    try:
        print(json.dumps(json.loads(text), indent=2))
    except ValueError:
        print(text)
    return 0 if 200 <= status < 300 else 1


def main(argv):
    parser = argparse.ArgumentParser(description="the agent's side of Proxtrace")
    verbs = parser.add_subparsers(dest="verb", required=True)

    keygen = verbs.add_parser("keygen", help="make a key, and say what its public half is")
    keygen.add_argument("--key", required=True)

    pair = verbs.add_parser("pair", help="ask to be let in, then prove you hold the key")
    pair.add_argument("--address", required=True)
    pair.add_argument("--key", required=True)
    pair.add_argument("--name", required=True)
    pair.add_argument("--code", help="the code, if a person has already read it out")
    pair.add_argument("--session", help="the session id to sign for, if it is known")

    hello = verbs.add_parser("hello", help="where this stands, and what this session is allowed")
    hello.add_argument("--address", required=True)
    hello.add_argument("--key", required=True)
    hello.add_argument("--session")
    hello.add_argument("--path", default="/px1/hello")

    read = verbs.add_parser("read", help="read one file")
    read.add_argument("--address", required=True)
    read.add_argument("--key", required=True)
    read.add_argument("--path", required=True, dest="file")
    read.add_argument("--session")

    listing = verbs.add_parser("list", help="list one folder")
    listing.add_argument("--address", required=True)
    listing.add_argument("--key", required=True)
    listing.add_argument("--path", default=".")
    listing.add_argument("--session")

    tool = verbs.add_parser("tool", help="call one tool: tool pwsh run --json {...}")
    tool.add_argument("--address", required=True)
    tool.add_argument("--key", required=True)
    tool.add_argument("name")
    tool.add_argument("command")
    tool.add_argument("--json", default="{}", dest="args_json")
    tool.add_argument("--session")

    raw = verbs.add_parser("call", help="any request, signed: call --path /px1/fs/stat --json {...}")
    raw.add_argument("--address", required=True)
    raw.add_argument("--key", required=True)
    raw.add_argument("--path", required=True)
    raw.add_argument("--method", default="POST")
    raw.add_argument("--json", default="", dest="body_json")
    raw.add_argument("--session")

    host = verbs.add_parser("host", help="discover current PC authority, execute, poll, or cancel")
    host.add_argument("--address", required=True)
    host.add_argument("--key", required=True)
    host.add_argument("--session")
    host.add_argument("action", choices=["status", "exec", "cancel", "mission", "input"])
    host.add_argument("--interactive", action="store_true", help="explicitly open bounded line input for this job")
    host.add_argument("--job", type=int)
    host.add_argument("--input-file", help="local UTF-8 JSON request file (recommended on Windows)")
    host.add_argument("--input-json", help="one JSON object for a running interactive worker; never automatically retried")
    host.add_argument("--wait", action="store_true", help="poll this job until completion; detect replacement")
    host.add_argument("--program", help="absolute path on the remote host")
    host.add_argument("--cwd", help="absolute working directory on the remote host")
    host.add_argument("--args-json", default="[]", help="JSON array of program arguments")
    host.add_argument("--timeout-ms", type=int, default=30000)
    host.add_argument("--explain", default="")

    desktop = verbs.add_parser("desktop", help="one Windows desktop operation; current lease required")
    desktop.add_argument("--address", required=True)
    desktop.add_argument("--key", required=True)
    desktop.add_argument("--session")
    desktop.add_argument("action", choices=["capture", "region", "windows", "accessibility", "accessibility_invoke", "focus", "move", "click", "right_click", "double_click", "scroll", "shortcut", "text", "key"])
    desktop.add_argument("--x", type=int)
    desktop.add_argument("--y", type=int)
    desktop.add_argument("--window", type=int)
    desktop.add_argument("--runtime-id", help="JSON integer array from a recent UIA observation")
    desktop.add_argument("--expected-window", type=int, help="refuse input if the active window changed")
    desktop.add_argument("--width", type=int)
    desktop.add_argument("--height", type=int)
    desktop.add_argument("--delta", type=int)
    desktop.add_argument("--keys", help="e.g. ctrl+l, ctrl+shift+s, alt+f4")
    desktop.add_argument("--text")
    desktop.add_argument("--press", help="enter, tab, escape, backspace, delete, arrows, home, end")
    desktop.add_argument("--output", help="local destination for captured BMP; otherwise returns base64 JSON")

    browser = verbs.add_parser("browser", help="submit an isolated browser mission through signed host execution (Node/Playwright required on host)")
    browser.add_argument("--address", required=True)
    browser.add_argument("--key", required=True)
    browser.add_argument("--session")
    browser.add_argument("--node", required=True, help="absolute Node executable path on host")
    browser.add_argument("--script", required=True, help="absolute mission.mjs path on host")
    browser.add_argument("--cwd", required=True, help="absolute working directory on host")
    browser.add_argument("--keep-open", action="store_true", help="start a revocable multi-turn browser worker instead of one mission")
    browser.add_argument("--visible", action="store_true")
    browser.add_argument("--plan", help="local JSON mission plan, max 4096 UTF-8 bytes after compact encoding")
    browser.add_argument("--timeout-ms", type=int, default=180000)
    browser.add_argument("--wait", action="store_true")

    multi = verbs.add_parser("multi", help="separate multi-agent orchestrator: signed /pxm1, not legacy PC authority")
    multi.add_argument("action", choices=["pair", "begin", "prove", "join", "status", "resume", "hello", "poll", "claim", "result", "read", "create", "message", "propose", "turn", "checkpoint", "yield", "dependency"])
    multi.add_argument("--address", required=True)
    multi.add_argument("--key", required=True)
    multi.add_argument("--name")
    multi.add_argument("--invitation", help="one-use request token; not an admission or a private key")
    multi.add_argument("--wait-seconds", type=int, default=60, help="bounded human admission wait for join (0..120)")
    multi.add_argument("--json", default="{}", dest="payload")
    multi.add_argument("--json-file", help="local UTF-8 JSON request, preferred for Windows quoting")
    multi.add_argument("--session", help="override separate .multi-session file")

    args = parser.parse_args(argv)
    if args.verb == "multi":
        seed = load_seed(args.key)
        state_path = args.key + ".multi-session"
        payload = json.loads(args.payload)
        if args.json_file:
            with open(args.json_file, encoding="utf-8-sig") as handle:
                payload = json.load(handle)
        if args.action in {"join", "status"}:
            if not 0 <= args.wait_seconds <= 120:
                parser.error("wait-seconds must be 0..120")
            if args.action == "join":
                if not args.name or not args.invitation:
                    parser.error("join requires --name and --invitation")
                status, reply = send(args.address, seed, "POST", "/pxm1/pair/begin", json.dumps({"name": args.name, "invitation": args.invitation}).encode(), "pair")
                if status != 200:
                    return show(status, reply)
            until = time.monotonic() + (args.wait_seconds if args.action == "join" else 0)
            while True:
                status, reply = send(args.address, seed, "POST", "/pxm1/pair/status", b"{}", "pair")
                result = json.loads(reply).get("result", {})
                if status != 200 or result.get("admitted") or time.monotonic() >= until:
                    break
                time.sleep(2)
            if result.get("admitted"):
                fd = os.open(state_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
                with os.fdopen(fd, "w", encoding="utf-8") as handle:
                    handle.write(result["session"])
            else:
                print("Human approval pending. If this turn ends, ask the user to resume you, then run multi status with the same key.")
            return show(status, reply)
        if args.action in {"pair", "begin", "prove", "resume"}:
            if args.action in {"pair", "begin"}:
                if not args.name:
                    parser.error("multi pair/begin requires --name")
                status, reply = send(args.address, seed, "POST", "/pxm1/pair/begin", json.dumps({"name": args.name}).encode(), "pair")
                if status != 200:
                    return show(status, reply)
                if args.action == "begin":
                    return show(status, reply)
                code = input("Private code shown on the local orchestrator (only for this key): ").strip()
                route, payload = "pair/prove", {"code": code}
            elif args.action == "prove":
                route = "pair/prove"
            else:
                route = "pair/resume"
            status, reply = send(args.address, seed, "POST", "/pxm1/" + route, json.dumps(payload).encode(), "pair")
            if status == 200:
                session = json.loads(reply)["result"]["session"]
                fd = os.open(state_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
                with os.fdopen(fd, "w", encoding="utf-8") as handle:
                    handle.write(session)
            return show(status, reply)
        if args.action == "turn" and not args.session:
            # Safe explicit session refresh, not an automatic retry of a file effect.
            status, reply = send(args.address, seed, "POST", "/pxm1/pair/resume", b"{}", "pair")
            if status != 200:
                return show(status, reply)
            session = json.loads(reply)["result"]["session"]
            fd = os.open(state_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            with os.fdopen(fd, "w", encoding="utf-8") as handle:
                handle.write(session)
        else:
            session = args.session
        if not session:
            with open(state_path, encoding="utf-8") as handle:
                session = handle.read().strip()
        status, reply = send(args.address, seed, "POST", "/pxm1/" + args.action, json.dumps(payload, ensure_ascii=True).encode(), session)
        return show(status, reply)

    if args.verb == "browser":
        if args.keep_open:
            if args.wait or args.plan:
                parser.error("--keep-open returns the job id; use host input --wait for subsequent turns, not --plan/--wait here")
            args.args_json = json.dumps([args.script, "--session"] + (["--visible"] if args.visible else []))
        else:
            if not args.plan:
                parser.error("browser requires --plan or --keep-open")
            try:
                with open(args.plan, encoding="utf-8-sig") as source:
                    plan = json.load(source)
            except (OSError, ValueError):
                parser.error("cannot read the local JSON plan")
            if args.visible:
                plan["visible"] = True
            compact = json.dumps(plan, separators=(",", ":"), ensure_ascii=True)
            if len(compact.encode()) > 4096:
                parser.error("plan exceeds the host per-argument limit of 4096 bytes")
            args.args_json = json.dumps([args.script, compact])
        args.verb, args.action, args.program = "host", "exec", args.node
        args.interactive = args.keep_open
        args.explain = "Owned temporary browser; no personal profile; lease/cancel closes its job. Inspect assertions, not just exit status."


    if args.verb == "keygen":
        seed = os.urandom(32)
        fd = os.open(args.key, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(base64.b64encode(seed).decode() + "\n")
        try:
            os.chmod(args.key, 0o600)
        except OSError:
            pass
        print("key: %s" % args.key)
        print("public: %s" % base64.b64encode(public_key(seed)).decode())
        print("the private half stays in that file; nothing here ever sends it")
        return 0

    if args.verb == "pair":
        seed = load_seed(args.key)
        begun = json.dumps({"name": args.name}).encode()
        status, text = send(args.address, seed, "POST", "/px1/pair/begin", begun, args.session or PAIR_SESSION)
        if status != 200:
            return show(status, text)
        print("asked to be let in as %s" % args.name)
        code = args.code
        if not code:
            # Read from the terminal, never from the network: a code that travels is a code that can be forwarded.
            code = input("the person at that machine has a twelve character code on screen; type it here: ").strip()
        status, text = send(
            args.address, seed, "POST", "/px1/pair/prove", json.dumps({"code": code}).encode(), PAIR_SESSION
        )
        if status != 200:
            return show(status, text)
        # The admission carries the session id, because every request from here on is signed with it and there is no
        # other moment an agent can be told. It comes back inside `result`, which is the shape every answer has.
        try:
            answer = json.loads(text)
            session = answer.get("result", {}).get("session") or answer.get("session")
        except ValueError:
            session = None
        if not session:
            sys.exit("the admission answered without a session id: %s" % text)
        save_session(args.key, session)
        print("paired; session %s kept in %s" % (session, session_path(args.key)))
        return show(status, text)

    if args.verb == "host":
        args.method = "GET" if args.action in ("status", "mission") else "POST"
        args.path = "/px1/host/" + args.action
        args.body = b""
        if args.action == "exec":
            if not args.program or not args.cwd or not args.explain:
                parser.error("host exec requires --program, --cwd and --explain")
            try:
                arguments = json.loads(args.args_json)
            except ValueError:
                parser.error("--args-json must be a JSON array of strings")
            if not isinstance(arguments, list) or not all(isinstance(arg, str) for arg in arguments):
                parser.error("--args-json must be a JSON array of strings")
            args.body = json.dumps({"program": args.program, "cwd": args.cwd, "args": arguments,
                                    "timeout_ms": args.timeout_ms, "privilege": "user", "explain": args.explain, "interactive": args.interactive}).encode()
        if args.action == "input":
            if not args.job or bool(args.input_json) == bool(args.input_file):
                parser.error("host input requires --job and exactly one of --input-json / --input-file")
            try:
                if args.input_file:
                    with open(args.input_file, encoding="utf-8-sig") as source:
                        message = json.load(source)
                else:
                    message = json.loads(args.input_json)
            except (OSError, ValueError):
                parser.error("cannot read the JSON input request")
            args.body = json.dumps({"job": args.job, "text": json.dumps(message, separators=(",", ":"))}).encode()
            if args.wait and (not isinstance(message, dict) or type(message.get("id")) is not int):
                parser.error("--wait for worker input requires an integer correlation id")
        status, text = ask(args)
        if args.action == "input" and args.wait and status == 202:
            args.method, args.path, args.body = "GET", "/px1/host/status", b""
            deadline = time.monotonic() + args.timeout_ms / 1000 + 10
            while time.monotonic() < deadline:
                status, text = ask(args)
                if status != 200:
                    return show(status, text)
                job = json.loads(text).get("result", {}).get("job") or {}
                if job.get("id") != args.job:
                    sys.exit("interactive job changed; no response verified")
                for line in job.get("stdout", "").splitlines():
                    try:
                        reply = json.loads(line)
                    except ValueError:
                        continue
                    if isinstance(reply, dict) and reply.get("id") == message["id"]:
                        show(200, json.dumps(reply))
                        return 0 if reply.get("ok") is True else 1
                if job.get("state") == "finished":
                    sys.exit("worker finished without the requested response; inspect status, never blindly replay the input")
                time.sleep(0.25)
            sys.exit("response timeout; input may have taken effect; inspect status before any retry")
        if args.action == "exec" and args.wait and status == 200:
            job_id = json.loads(text)["result"]["job"]
            args.method, args.path, args.body = "GET", "/px1/host/status", b""
            deadline = time.monotonic() + args.timeout_ms / 1000 + 10
            while time.monotonic() < deadline:
                status, text = ask(args)
                if status != 200:
                    return show(status, text)
                job = json.loads(text).get("result", {}).get("job", {})
                if job.get("id") != job_id:
                    sys.exit("job result was replaced; cannot verify this mission")
                if job.get("state") == "finished":
                    show(status, text)
                    return 0 if job.get("code") == 0 and not job.get("cancelled") and not job.get("timed_out") else 1
                time.sleep(0.25)
            sys.exit("polling deadline reached; inspect host status or cancel; no success claimed")
        return show(status, text)
    if args.verb == "desktop":
        args.method, args.path = "POST", "/px1/host/desktop"
        body = {"action": args.action}
        if args.expected_window is not None:
            body["expected_window"] = args.expected_window
        if args.action in ("move", "click", "right_click", "double_click", "region"):
            if args.x is None or args.y is None:
                parser.error("move/click requires --x and --y in original virtual-screen coordinates")
            body.update(x=args.x, y=args.y)
        if args.action == "region":
            if args.width is None or args.height is None:
                parser.error("region requires --width and --height")
            body.update(width=args.width, height=args.height)
        if args.action in ("focus", "accessibility", "accessibility_invoke"):
            if not args.window:
                parser.error("focus requires --window from a recent windows observation")
            body["window"] = args.window
        if args.action == "accessibility_invoke":
            try:
                body["runtime_id"] = json.loads(args.runtime_id or "null")
            except ValueError:
                parser.error("--runtime-id must be an integer JSON array from UIA observation")
        if args.action == "scroll":
            if not args.delta:
                parser.error("scroll requires nonzero --delta (120 units per notch)")
            body["delta"] = args.delta
        if args.action == "shortcut":
            if not args.keys:
                parser.error("shortcut requires --keys, e.g. ctrl+l")
            body["keys"] = args.keys
        if args.action == "text":
            if not args.text:
                parser.error("text requires --text")
            body["text"] = args.text
        if args.action == "key":
            if not args.press:
                parser.error("key requires --press")
            body["key"] = args.press
        if args.output and args.action not in ("capture", "region"):
            parser.error("--output is only valid for capture")
        args.body = json.dumps(body).encode()
        status, text = ask(args)
        if status == 200 and args.output:
            result = json.loads(text)
            capture = result["result"]["capture"]
            image = base64.b64decode(capture.pop("base64"), validate=True)
            # Exclusive creation avoids accidentally replacing a local file.
            with open(args.output, "xb") as output:
                output.write(image)
            capture["saved_to"] = args.output
            text = json.dumps(result)
        return show(status, text)
    if args.verb == "hello":
        args.body = b""
        args.method = "GET"
        return show(*ask(args))
    if args.verb == "read":
        args.body = json.dumps({"path": args.file}).encode()
        args.method, args.path = "POST", "/px1/fs/read"
        return show(*ask(args))
    if args.verb == "list":
        args.body = json.dumps({"path": args.path}).encode()
        args.method, args.path = "POST", "/px1/fs/list"
        return show(*ask(args))
    else:
        try:
            inner = json.loads(args.args_json) if getattr(args, "args_json", None) else {}
        except ValueError:
            sys.exit("--json is not JSON: %s" % args.args_json)
        if args.verb == "tool":
            args.body = json.dumps({"tool": args.name, "command": args.command, "args": inner}).encode()
            args.method, args.path = "POST", "/px1/tools/call"
        else:
            try:
                args.body = (json.loads(args.body_json) if args.body_json else None)
            except ValueError:
                sys.exit("--json is not JSON: %s" % args.body_json)
            args.body = json.dumps(args.body).encode() if args.body is not None else b""
        return show(*ask(args))


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
