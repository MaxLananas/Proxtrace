#!/usr/bin/env python3
"""Coverage ledger checker.

Derives the artifact inventory from the specification and schemas themselves,
then verifies every artifact is mapped to at least one existing test ID in
spec/RED-TEAM.md.

A field with no adversary fails this check. That is the whole point.

Status (2.2.1): **this script does not currently run.** It parses the specification
with markers the specification no longer has and stops before it builds an
inventory, and it is not in CI, so nothing has been checking the ledger. That is
recorded as O-31 in notes/OPEN-ISSUES.md, together with what reviving it needs.
Do not read a passing run as a passing ledger: a run over an empty inventory is
the failure mode that matters, which is why `main` now refuses one.

Usage:
    python3 spec/tools/coverage_check.py              # check, exit 1 on gaps
    python3 spec/tools/coverage_check.py --scaffold   # print ledger skeleton
    python3 spec/tools/coverage_check.py --verbose
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

try:
    import yaml
except ImportError:  # pragma: no cover
    sys.exit("requires pyyaml:  pip install pyyaml")

ROOT = Path(__file__).resolve().parents[2]
SPEC = ROOT / "spec" / "PROXTRACE-SPEC.md"
REDTEAM = ROOT / "spec" / "RED-TEAM.md"
LEDGER = ROOT / "spec" / "ledger" / "coverage.yaml"
SCHEMAS = ROOT / "spec" / "schemas"

TEST_ID_RE = re.compile(r"RT-D(\d{1,2})-(\d{2})")


# --------------------------------------------------------------------------- #
# inventory extraction
# --------------------------------------------------------------------------- #
def read(p: Path) -> str:
    if not p.exists():
        sys.exit(f"missing file: {p}")
    return p.read_text(encoding="utf-8")


def section(text: str, start: str, end: str | None) -> str:
    i = text.find(start)
    if i < 0:
        sys.exit(f"section marker not found: {start!r}")
    j = len(text) if end is None else text.find(end, i)
    if j < 0:
        sys.exit(f"section end not found: {end!r}")
    return text[i:j]


def extract_endpoints(spec: str) -> set[str]:
    return {
        f"{m.group(1)} {m.group(2)}"
        for m in re.finditer(r"^\|\s*`(GET|POST)`\s*\|\s*`(/v1[^`]*)`", spec, re.M)
    }


def extract_error_codes(spec: str) -> set[str]:
    app = section(spec, "## Appendix A", "## Appendix B")
    return set(re.findall(r"`(px1\.[a-z_]+\.[a-z_]+)`", app))


def extract_tools(spec: str) -> set[str]:
    sec = section(spec, "### 8.1", "**Universal limits")
    tools = set()
    for line in sec.splitlines():
        m = re.match(r"^\|\s*`([a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+)`", line)
        if m:
            tools.add(m.group(1))
    return tools


def extract_states(spec: str) -> set[str]:
    sec = section(spec, "### 4.4", "Transitions are the only way")
    tokens = set(re.findall(r"\b([A-Z][A-Z_]{3,})\b", sec))
    stop = {"SESSION", "STATE", "INPUT", "ERR", "OK", "TTL", "ADR", "HX", "API", "URL"}
    return {t for t in tokens if t not in stop}


def flatten(node, prefix: str = "") -> set[str]:
    out: set[str] = set()
    if isinstance(node, dict):
        for k, v in node.items():
            path = f"{prefix}{k}"
            out.add(path)
            out |= flatten(v, f"{path}.")
    return out


def extract_config_keys() -> set[str]:
    data = yaml.safe_load(read(SCHEMAS / "config.schema.yaml"))
    return flatten(data)


def extract_caps() -> set[str]:
    perm = yaml.safe_load(read(SCHEMAS / "permissions.schema.yaml"))
    caps: set[str] = set(perm.get("scopes", {}).keys())
    for k in ("grant", "deny_always", "high_risk"):
        caps |= set(perm.get("defaults", {}).get(k, []) or [])
    for _, spec_ in perm.get("scopes", {}).items():
        pass
    # capability names referenced as `requires` in the tool manifest example
    man = read(SCHEMAS / "tool-manifest.schema.yaml")
    caps |= set(re.findall(r"requires:\s*\[([^\]]+)\]", man)[0].replace(" ", "").split(","))
    caps.discard("")
    return caps


def extract_permission_keys() -> set[str]:
    perm = yaml.safe_load(read(SCHEMAS / "permissions.schema.yaml"))
    out = set(perm.keys())
    for k, v in perm.items():
        if isinstance(v, dict):
            out |= {f"{k}.{sub}" for sub in v.keys()}
        if k == "approval":
            for sub, vv in v.items():
                out.add(f"{k}.{sub}")
    out |= {f"redaction.{k}" for k in perm.get("redaction", {}).keys()}
    return out


def extract_invariants(spec: str) -> set[str]:
    app = section(spec, "## Appendix B", None)
    return set(re.findall(r"\*\*(I-\d+)\*\*", app))


def inventory() -> dict[str, set[str]]:
    spec = read(SPEC)
    return {
        "endpoints": extract_endpoints(spec),
        "error_codes": extract_error_codes(spec),
        "tools": extract_tools(spec),
        "states": extract_states(spec),
        "config_keys": extract_config_keys(),
        "caps": extract_caps(),
        "permission_keys": extract_permission_keys(),
        "invariants": extract_invariants(spec),
    }


# --------------------------------------------------------------------------- #
# ledger resolution
# --------------------------------------------------------------------------- #
def expand(ref: str, known: set[str]) -> set[str]:
    """Expand a wildcard ref like RT-D5-* against known test ids."""
    if "*" not in ref:
        return {ref}
    if ref.endswith("-*"):
        prefix = ref[:-1]  # "RT-D5-"
        return {t for t in known if t.startswith(prefix)}
    return set()


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--scaffold", action="store_true")
    ap.add_argument("--verbose", action="store_true")
    args = ap.parse_args()

    inv = inventory()

    # An inventory that came back empty is not a pass. This checker derives its
    # artifacts from the specification, so a spec that no longer matches the
    # markers below yields nothing to check -- and a green "0 / 0 artifacts"
    # would be the most misleading output this file could produce.
    empty = sorted(kind for kind, items in inv.items() if not items)
    if empty:
        print("inventory is empty for: " + ", ".join(empty))
        print("this checker does not match the current specification; see O-31 in notes/OPEN-ISSUES.md")
        return 2

    if args.scaffold:
        for kind, items in inv.items():
            print(f"{kind}:")
            for it in sorted(items):
                print(f'  "{it}": []')
        return 0

    redteam = read(REDTEAM)
    known_tests = {m.group(0) for m in TEST_ID_RE.finditer(redteam)}
    referenced_tests: set[str] = set()
    problems: list[str] = []

    ledger = yaml.safe_load(read(LEDGER)) or {}
    transitions: dict = ledger.get("transitions") or {}

    for kind, items in inv.items():
        entries = ledger.get(kind) or {}
        for item in sorted(items):
            refs = entries.get(item)
            if refs is None:
                problems.append(f"MISSING  {kind}: {item!r} has no ledger entry")
                continue
            if not refs:
                problems.append(f"EMPTY    {kind}: {item!r} maps to no test")
                continue
            resolved: set[str] = set()
            for ref in refs:
                if "*" in ref:
                    got = expand(ref, known_tests)
                    if not got:
                        problems.append(
                            f"DEADREF  {kind}: {item!r} -> {ref!r} matches no known test"
                        )
                    resolved |= got
                else:
                    if ref not in known_tests:
                        problems.append(
                            f"DEADREF  {kind}: {item!r} -> {ref!r} does not exist in RED-TEAM.md"
                        )
                    resolved.add(ref)
            referenced_tests |= resolved

    # transitions: both endpoints must be real states
    states = inv["states"]
    for t, refs in transitions.items():
        for ref in (refs or []):
            if ref not in known_tests:
                problems.append(f"DEADREF  transition {t!r} -> {ref!r} does not exist")
            referenced_tests.add(ref)
        for side in str(t).split("->"):
            side = side.strip()
            if side not in states:
                problems.append(f"BADTRANS transition {t!r}: unknown state {side!r}")

    # orphan tests: defined but not cited by any artifact entry.
    # Informational, not a gate -- an uncited test still runs. It is reported so a
    # human must triage it at release (RT-D17-09): either cite it or declare it
    # cross-cutting in `meta.orphans_allowed`.
    orphans = sorted(known_tests - referenced_tests)
    declared: set[str] = set()
    for ref in (ledger.get("meta", {}).get("orphans_allowed", []) or []):
        if "*" in ref:
            declared |= expand(ref, known_tests)
        else:
            if ref not in known_tests:
                problems.append(f"DEADREF  meta.orphans_allowed -> {ref!r} does not exist")
            declared.add(ref)
    uncited = [o for o in orphans if o not in declared]

    counts = {k: (len(ledger.get(k) or {}), len(v)) for k, v in inv.items()}

    print("coverage ledger")
    print("---------------")
    for kind, (have, total) in counts.items():
        flag = "ok " if have >= total else "GAP"
        print(f"  {flag} {kind:<16} {have:>3} / {total:<3} artifacts mapped")
    print(f"  ok  tests defined   {len(known_tests):>3} in RED-TEAM.md")
    print(f"  ok  cited by artifacts {len(referenced_tests):>3}")
    print(f"  {'ok ' if not uncited else 'info'} declared cross-cutting {len(declared):>3}")
    print(f"  {'ok ' if not uncited else 'info'} uncited (triage at release) {len(uncited):>3}")
    print(f"  ok  transitions     {len(transitions):>3}")

    if uncited and args.verbose:
        print("\n  uncited test ids -- cite them from an artifact or declare in meta:")
        for o in uncited:
            print(f"    - {o}")

    if problems:
        print(f"\n{len(problems)} problem(s):")
        for p in problems:
            print(f"  {p}")
        return 1

    print("\nOK: every spec artifact has at least one adversary; no dead references.")
    if uncited:
        print("    (uncited tests are listed with --verbose and must be triaged before release)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
