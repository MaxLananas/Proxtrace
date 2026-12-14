#!/usr/bin/env python3
"""Publish compact test diagnostics via GitHub annotations (log downloads may be blocked).

Only consumes synthetic build/test output; never feed runtime journals or credentials here.
"""
import pathlib
import sys

text = pathlib.Path(sys.argv[1]).read_text(errors="replace")
failed = int(sys.argv[2]) != 0
lines = text.splitlines()
selected = []
for index, line in enumerate(lines):
    if any(key in line for key in ("test result:", "FAILED", "panicked at", "error[", "error:", "failures:")):
        selected.append(line[:350])
        if "panicked at" in line or "error[" in line:
            selected.extend(item[:350] for item in lines[index + 1:index + 3])
if not selected:
    selected = lines[-10:]
summary = "\n".join(selected)
# GitHub limits annotation messages. Keep the cause, not megabytes of ANSI frames.
summary = summary[:3700]
summary = summary.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
print("::" + ("error" if failed else "notice") + " title=Linux Rust tests::" + summary)
