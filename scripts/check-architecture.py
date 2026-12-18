#!/usr/bin/env python3
"""Check the workspace's resolved Cargo package boundaries."""
import json
import subprocess
from pathlib import Path

root = Path(__file__).resolve().parents[1]
host_packages = {
    "dcpu32-domain": set(),
    "dcpu32-application": {"dcpu32-domain"},
    "dcpu32-adapters": {"dcpu32-application", "dcpu32-domain", "dcpu32-elf", "dcpu32-hgc", "dcpu32-virtio-gpu", "getrandom", "rustix"},
    "dcpu32-elf": set(),
    "dcpu32-hgc": set(),
    "dcpu32-virtio-gpu": set(),
    "dcpu32-vt510": set(),
    "dcpu32-vt510-window": {"dcpu32-vt510", "sdl3"},
    "dcpu32-vt510-tty": {"dcpu32-vt510", "crossterm"},
    "dcpu32": {"dcpu32-vt510", "dcpu32-vt510-window", "dcpu32-vt510-tty", "dcpu32-domain", "dcpu32-application", "dcpu32-adapters", "sdl3"},
    "dcpu32-rust": {"dcpu32-elf", "addr2line", "gimli"},
}

def check(workspace, expected, *features):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--offline", "--format-version", "1", *features],
        cwd=workspace))
    for package in metadata["packages"]:
        if package["name"] == "dcpu32-microkernel" and [t["kind"] for t in package["targets"]] != [["lib"]]:
            raise SystemExit("Keep CPU entry points and build scripts outside the shared microkernel")
    names = {p["id"]: p["name"] for p in metadata["packages"]}
    members = set(metadata["workspace_members"])
    actual = {names[node["id"]]: {names[d] for d in node["dependencies"]}
              for node in metadata["resolve"]["nodes"] if node["id"] in members}
    if actual != expected:
        raise SystemExit(f"{workspace}: unexpected dependency graph {actual!r}; expected {expected!r}")
    print(f"Dependency boundaries verified for {len(actual)} packages in {workspace.name}")


check(root, host_packages, "--all-features")
check(root, {
    **host_packages,
    "dcpu32": host_packages["dcpu32"] - {"dcpu32-vt510-window", "sdl3"},
    "dcpu32-vt510-window": {"dcpu32-vt510"},
})
guest_packages = {
    "dcpu32-collation": {"databake", "icu_collator", "icu_collections", "icu_locale_core", "icu_normalizer", "icu_provider", "zerovec"},
    "dcpu32-os-abi": set(),
    "dcpu32-net": {"dcpu32-os-abi", "dcpu32-user", "smoltcp"},
    "dcpu32-arm64": {"dcpu32-microkernel", "dcpu32-os-abi", "dcpu32-khaje"},
    "dcpu32-supervisor": {"dcpu32-microkernel", "dcpu32-os-abi"},
    "dcpu32-khaje": set(),
    "dcpu32-microkernel": {"dcpu32-os-abi"},
    "dcpu32-ne-resources": set(),
    "dcpu32-pmgre": set(),
    "dcpu32-gpi": {"dcpu32-gdi", "dcpu32-pmgre", "dcpu32-ne-resources", "skrifa", "vello_cpu"},
    "dcpu32-gdi": {"dcpu32-ne-resources"},
    "dcpu32-win-user": {"dcpu32-gdi", "dcpu32-gpi", "dcpu32-ne-resources"},
    "dcpu32-user": {"dcpu32-guest", "dcpu32-os-abi", "dcpu32-gdi", "dcpu32-gpi", "dcpu32-collation", "libm", "hmac", "sha2"},
    "dcpu32-programs": {"libm", "dcpu32-guest", "dcpu32-user", "dcpu32-collation", "dcpu32-gpi", "dcpu32-gdi", "dcpu32-win-user", "miniz_oxide", "num-bigint", "vello_cpu"},
    "os-image": {"dcpu32-adapters", "dcpu32-application", "dcpu32-os-abi"},
}
check(root / "os", guest_packages, "--all-features")
check(root / "os", {
    **guest_packages,
    "dcpu32-arm64": guest_packages["dcpu32-arm64"] - {"dcpu32-khaje"},
    "dcpu32-gpi": guest_packages["dcpu32-gpi"] - {"skrifa"},
    "dcpu32-user": {"dcpu32-guest", "dcpu32-os-abi", "dcpu32-collation", "libm", "hmac", "sha2"},
    "dcpu32-programs": {"libm", "dcpu32-guest", "dcpu32-user", "dcpu32-collation"},
})
