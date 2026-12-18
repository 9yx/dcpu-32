#!/usr/bin/env python3
"""Build a private, single-threaded Rust 1.100 sysroot and its guest probe."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
WORK = ROOT / "target/guest-std"
PATCH = Path(__file__).resolve().with_suffix(".patch")
TARGETS = {"arm": "aarch64-unknown-none-softfloat", "dc": "dcpu32-unknown-none-elf"}


def prepare(library, patches=(PATCH,)):
    if not (library / "vendor").is_dir():
        raise SystemExit("Pass the library directory of a vendored Rust 1.100 source tree")
    identity = hashlib.sha256(b"".join(p.read_bytes() for p in patches) + os.fsencode(library)).hexdigest()
    staged = WORK / "library"
    if staged.exists() and not (staged / identity).is_file():
        staged = WORK / identity
    if not staged.exists():
        with tempfile.TemporaryDirectory(dir=WORK) as tmp:
            copy = Path(tmp) / "library"
            shutil.copytree(library, copy)
            for patch in patches:
                subprocess.run(["patch", "--batch", "--fuzz=0", "-p1", "-i", patch],
                               cwd=copy, check=True)
            (copy / identity).touch()
            copy.rename(staged)
    return staged


def build_std(arch, env, library):
    target = TARGETS[arch]
    demo = WORK / "demo"
    (demo / "src").mkdir(parents=True, exist_ok=True)
    (demo / ".cargo").mkdir(exist_ok=True)
    (demo / ".cargo/config.toml").write_text(
        '[source.crates-io]\nreplace-with="vendored"\n[source.vendored]\n'
        f'directory={json.dumps(str(library / "vendor"))}\n')
    (demo / "Cargo.toml").write_text(
        '[package]\nname="stdtest"\nversion="0.1.0"\nedition="2021"\n'
        '[profile.release]\npanic="abort"\nopt-level="s"\n[workspace]\n')
    (demo / "src/lib.rs").write_text('#![feature(restricted_std)]\npub fn smoke() { println!("std"); }\n')
    build = WORK / "dcbuild" if arch == "dc" else demo / "target"
    result = subprocess.run([
        "cargo", "build", "--release", "--offline", "--target", target,
        "--target-dir", build, "--message-format=json-render-diagnostics",
        "-Zbuild-std=std,panic_abort", "-Zbuild-std-features=compiler-builtins-mem",
    ], cwd=demo, env=dict(env, __CARGO_TESTS_ONLY_SRC_ROOT=str(library),
                          CARGO_HOME=str(WORK / "cargo")), stdout=subprocess.PIPE, check=True)
    # Copy only this build's artifacts. Never mix old hashes or host libraries.
    dest = WORK / "sysroot/lib/rustlib" / target / "lib"
    dest.mkdir(parents=True, exist_ok=True)
    files = set()
    for line in result.stdout.splitlines():
        event = json.loads(line)
        if event["reason"] != "compiler-artifact" or event["target"]["name"] == "stdtest":
            continue
        for path in map(Path, event["filenames"]):
            if path.suffix == ".rlib" and path.is_relative_to(build / target):
                files.add(path.name)
                shutil.copy2(path, dest / path.name)
    if not any(name.startswith("libstd-") for name in files):
        raise SystemExit("Cargo did not return a target std archive")
    for old in dest.glob("*.rlib"):
        if old.name not in files:
            old.unlink()


def main():
    global WORK
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("arch", choices=TARGETS)
    parser.add_argument("library", type=Path)
    parser.add_argument("--applications", action="store_true",
                        help="build the ARM64 application sysroot instead of the QEMU probe")
    args = parser.parse_args()
    patches = [PATCH]
    if args.applications:
        if args.arch != "arm":
            parser.error("--applications requires arm")
        WORK = WORK / "applications"
        patches.append(PATCH.with_name("guest-std-app.patch"))
    os.chdir(ROOT)
    WORK.mkdir(parents=True, exist_ok=True)
    target = TARGETS[args.arch]
    compiler = ROOT / "target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
    env = dict(os.environ, RUSTC=str(compiler), RUSTC_BOOTSTRAP="1")
    if "DCPU32_LLVM_PLUGIN" not in env:
        env["DCPU32_LLVM_PLUGIN"] = subprocess.check_output(
            [PATCH.with_name("guest-build.py"), "--backend"], env=env, text=True).strip()
    build_std(args.arch, env, prepare(args.library.resolve(), patches))
    if args.applications:
        return
    sysroot = WORK / "sysroot"
    build = WORK / ("guest-" + target)
    env.update(RUSTFLAGS=f"--sysroot={sysroot}", CARGO_PROFILE_RELEASE_OPT_LEVEL="s")
    subprocess.run(["cargo", "build", "--locked", "--manifest-path", "os/Cargo.toml",
                    "--target", target, "--target-dir", build, "--release", "-p",
                    "dcpu32-user", "--lib"], env=env, check=True)
    deps = build / target / "release"
    link = ["--cfg", "guest_std_probe", "-C", "link-arg=-Tos/user/arm64/console.ld"] if args.arch == "arm" else []
    subprocess.run([compiler, "--sysroot", sysroot, "--target", target, "--edition=2021",
                    "-C", "opt-level=s", "-C", "panic=abort", "-L", f"dependency={deps}/deps",
                    "--extern", f"dcpu32_user={deps}/libdcpu32_user.rlib",
                    "os/user/guest-std/probe.rs", "-o", WORK / (target + "-probe"), *link],
                   env=env, check=True)


if __name__ == "__main__":
    main()
