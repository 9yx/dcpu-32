#!/usr/bin/env python3
"""Check the workspace's resolved Cargo package boundaries."""
import json
import subprocess
from pathlib import Path

root = Path(__file__).resolve().parents[1]
metadata = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--offline", "--format-version", "1"], cwd=root))
names = {p["id"]: p["name"] for p in metadata["packages"]}
members = set(metadata["workspace_members"])
expected = {
    "dcpu32-domain": set(),
    "dcpu32-application": {"dcpu32-domain"},
    "dcpu32-adapters": {"dcpu32-application", "dcpu32-domain"},
    "dcpu32": {"dcpu32-domain", "dcpu32-application", "dcpu32-adapters"},
    "dcpu32-rust": {"dcpu32"},
}
actual = {names[node["id"]]: {names[d] for d in node["dependencies"]}
          for node in metadata["resolve"]["nodes"] if node["id"] in members}
if actual != expected:
    raise SystemExit(f"unexpected dependency graph: {actual!r}; expected {expected!r}")
print("Cargo dependency boundaries match all five host packages")
