#!/usr/bin/env python3
"""Verify backend selection and Cargo invalidation with the real guest rustc."""

import os
from pathlib import Path
import subprocess
import tempfile


LAUNCHER = Path(__file__).resolve().parents[1] / "guest-build.py"
TARGET = "dcpu32-unknown-none-elf"


def check(project):
    env = os.environ.copy()
    env.pop("DCPU32_LLVM_PLUGIN", None)
    passthrough = project / "rustc-passthrough"
    passthrough.write_text('#!/bin/sh\nexec "$@"\n')
    passthrough.chmod(0o755)
    env["RUSTC_WRAPPER"] = str(passthrough)
    env["RUSTC_WORKSPACE_WRAPPER"] = str(passthrough)
    (project / "Cargo.toml").write_text("""
[package]
name = "guest-backend-probe"
version = "0.1.0"
edition = "2024"

[lib]
path = "cast.rs"
""")
    (project / "cast.rs").write_text("""
#![no_std]

#[unsafe(no_mangle)]
pub extern "C" fn difference(end: i64, start: i64) -> f64 {
    (i128::from(end) - i128::from(start)) as f64
}
""")
    command = [LAUNCHER, "rustc", "-vv", "--release", "--target", TARGET,
               "--target-dir", project / "target", "--", "--emit=obj"]

    def run(args):
        result = subprocess.run(args, cwd=project, env=env, text=True, capture_output=True)
        if result.returncode:
            raise SystemExit(result.stdout + result.stderr)
        return result.stdout.strip(), result.stderr

    plugin, _ = run([LAUNCHER, "--backend"])
    _, cold = run(command)
    _, warm = run(command)
    if "Compiling guest-backend-probe" not in cold or "Fresh guest-backend-probe" not in warm:
        raise SystemExit(cold + warm)
    obj, = (project / "target" / TARGET / "release" / "deps").glob("guest_backend_probe-*.o")
    llvm_config = env.get("LLVM_CONFIG", "llvm-config")
    bindir, _ = run([llvm_config, "--bindir"])
    symbols, _ = run([Path(bindir) / "llvm-nm", obj])
    if "U __floattidf" not in symbols:
        raise SystemExit(symbols)

    override = project / "libDCPU32.so"
    original = Path(plugin).read_bytes()
    override.write_bytes(original)
    env["DCPU32_LLVM_PLUGIN"] = str(override)
    _, unchanged = run(command)
    if "Fresh guest-backend-probe" not in unchanged:
        raise SystemExit(unchanged)
    # ELF loaders ignore trailing bytes. Change the hash without requiring a
    # second LLVM build or modifying the shared checkout artifact.
    override.write_bytes(original + b"\0")
    _, changed = run(command)
    _, warmed_again = run(command)
    if "Compiling guest-backend-probe" not in changed or "Fresh guest-backend-probe" not in warmed_again:
        raise SystemExit(changed + warmed_again)
    override.unlink()
    failed = subprocess.run([LAUNCHER, "--backend"], cwd=project, env=env, capture_output=True)
    if failed.returncode == 0 or failed.stdout:
        raise SystemExit("missing explicit module must fail before invoking Cargo")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="dcpu32-guest-backend-") as directory:
        check(Path(directory))
    print("guest LLVM codegen, warm cache, content-based invalidation and missing module verified")
