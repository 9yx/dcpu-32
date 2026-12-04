#!/usr/bin/env python3
"""Run Cargo with a consistent DCPU-32 LLVM backend for the whole build."""

import fcntl
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile


ROOT = Path(__file__).resolve().parents[2]
BUILD = ROOT / "target/llvm-dcpu32"
COMPILER = ROOT / "target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
WRAPPER = Path(__file__).with_name("guest-rustc.sh")


def publish(path, data, mode):
    if path.exists():
        return
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as output:
        temporary = Path(output.name)
        try:
            output.write(data)
            output.close()
            temporary.chmod(mode)
            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)


def prepare(env):
    selected = env.get("DCPU32_LLVM_PLUGIN")
    default_plugin = BUILD / "libDCPU32.so"
    if selected is not None:
        plugin = Path(selected)
        if not plugin.is_absolute():
            raise ValueError("DCPU32_LLVM_PLUGIN must be an absolute path")
    else:
        plugin = default_plugin

    if plugin.resolve() != default_plugin.resolve():
        binary = plugin.read_bytes()
    else:
        BUILD.mkdir(parents=True, exist_ok=True)
        with (BUILD / ".guest-build.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            subprocess.run(
                ["make", "--no-print-directory", "-s", "-C", ROOT / "tools/llvm-dcpu32",
                 f"BUILD={BUILD}"],
                stdout=sys.stderr,
                check=True,
            )
            binary = default_plugin.read_bytes()

    backend_hash = hashlib.sha256(binary).hexdigest()
    snapshot = BUILD / "cache" / backend_hash
    snapshot.mkdir(parents=True, exist_ok=True)
    plugin = snapshot / "libDCPU32.so"
    publish(plugin, binary, 0o644)
    return plugin, backend_hash


def main(args):
    env = os.environ.copy()
    plugin, backend_hash = prepare(env)
    if args == ["--backend"]:
        print(plugin)
        return

    # Cargo keys its rustc query cache on the wrapper executable path. The
    # wrapper also reports the backend hash in -vV for Cargo's unit fingerprints.
    wrapper_source = WRAPPER.read_bytes()
    wrapper_hash = hashlib.sha256(wrapper_source).hexdigest()
    wrapper = plugin.parent / f"rustc-{wrapper_hash}"
    publish(wrapper, wrapper_source, 0o755)
    env["DCPU32_LLVM_PLUGIN"] = str(plugin)
    env["DCPU32_BACKEND_HASH"] = backend_hash
    env["DCPU32_INNER_RUSTC_WRAPPER"] = env.get("RUSTC_WRAPPER", "")
    env["RUSTC_WRAPPER"] = str(wrapper)
    env.setdefault("RUSTC", str(COMPILER))
    cargo = env.get("CARGO", "cargo")
    os.execvpe(cargo, [cargo, *args], env)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(f"guest-build: {error}")
