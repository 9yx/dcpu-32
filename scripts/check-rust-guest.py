#!/usr/bin/env python3
"""Check a Rust application end to end. Requires the guest rustc target and release host tools."""
import argparse
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def check(tool_dir, tmp):
    compiler, machine = tool_dir / "dcpu32-rust", tool_dir / "dcpu32"
    image, kernel = tmp / "hello.elf", tmp / "handler.bin"
    env = os.environ.copy()
    cargo = env.setdefault("DCPU32_GUEST_CARGO", str(ROOT / "tools/rustc-dcpu32/guest-build.py"))
    subprocess.run([compiler, "build", "--manifest-path", ROOT / "guest/hello/Cargo.toml",
                    "--bin", "hello", "--output", image, "--target-dir", tmp / "build"],
                   env=env, check=True)
    cargo_artifact = tmp / "build/dcpu32-unknown-none-elf/release/hello"
    if cargo_artifact.read_bytes() != image.read_bytes():
        raise SystemExit("expected Cargo to directly link the runnable guest ELF")
    subprocess.run([cargo, "build", "--locked", "--target", "dcpu32-unknown-none-elf",
                    "--manifest-path", ROOT / "guest/hello/Cargo.toml", "--bin", "hello",
                    "--target-dir", tmp / "build"], check=True)
    subprocess.run([machine, "asm", ROOT / "examples/handler.s", kernel], check=True)
    debug = tmp / "build/dcpu32-unknown-none-elf/debug/hello"
    result = subprocess.run([machine, "run", kernel, "100000", "--user", debug,
                             "--arg", "--upper", "--arg", "rust"], check=True, capture_output=True)
    if result.stdout != b"hello: RUST\n" or b"cause=0x1 " not in result.stderr:
        raise SystemExit(f"debug guest failed: {result.stdout!r}, {result.stderr!r}")
    cases = [
        ([], b"hello:\n"),
        (["alpha", "beta"], b"hello: alpha beta\n"),
        (["--upper", "aZ09", "", "longer-than-the-sixteen-byte-buffer"],
         b"hello: AZ09  LONGER-THAN-THE-SIXTEEN-BYTE-BUFFER\n"),
    ]
    for options in [[], ["--no-cache"]]:
        for args, expected in cases:
            cmd = [machine, "run", kernel, "100000", "--user", image, *options]
            for value in args:
                cmd.extend(["--arg", value])
            result = subprocess.run(cmd, capture_output=True, check=True)
            if result.stdout != expected or b"cause=0x1 " not in result.stderr:
                raise SystemExit(f"unexpected result for {args!r}: {result.stdout!r}, {result.stderr!r}")
    print(f"1 debug and {2*len(cases)} release Rust guest runs passed in user mode")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--tools", type=Path, default=ROOT / "target/release")
    with tempfile.TemporaryDirectory(prefix="dcpu32-rust-") as path:
        check(cli.parse_args().tools.resolve(), Path(path))
