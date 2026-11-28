#!/usr/bin/env python3
"""Build stage1 rustc, its host std and the native DCPU32 sysroot on Linux."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
TARGET = "dcpu32-unknown-none-elf"
HOST = "x86_64-unknown-linux-gnu"


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def apply_patch(source, path):
    args = ["patch", "-d", source, "-p1", "--batch", "--forward", "--fuzz=0", "-i", path]
    if subprocess.run([*args, "--dry-run", "--reverse"], stdout=subprocess.DEVNULL).returncode == 0:
        return
    run(*args, "--dry-run")
    run(*args)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="disposable extracted rustc-1.100.0-src tree")
    parser.add_argument("--build-dir", type=Path, default=ROOT / "target/rustc-dcpu32")
    parser.add_argument("-j", "--jobs", type=int, default=min(os.cpu_count() or 1, 8))
    parser.add_argument("--stage0", type=Path, help="installed Rust 1.99.0 host toolchain")
    args = parser.parse_args()
    source = args.source.resolve()
    work = args.build_dir.resolve()
    if (source / "src/version").read_text().strip() != "1.100.0":
        parser.error("Rust 1.100.0 source is required")
    if args.jobs < 1:
        parser.error("jobs must be positive")
    config = shutil.which(os.environ.get("LLVM_CONFIG", "llvm-config"))
    if not config or output(config, "--version") != "23.1.6":
        parser.error("set LLVM_CONFIG to llvm-config from shared LLVM 23.1.6")
    work.mkdir(parents=True, exist_ok=True)
    # x.py unlocks its work directory before we install the DCPU32 components.
    # Keep a second invocation from recreating the sysroot during that interval.
    with (work / ".dcpu32-bootstrap.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        build(args, source, work, config)


def build(args, source, work, config):
    for name in ("target.patch", "llvm.patch"):
        apply_patch(source, HERE / name)

    q = lambda p: json.dumps(str(p), ensure_ascii=False)
    settings = ['change-id = "ignore"', '[build]', 'submodules = false', 'docs = false',
                'optimized-compiler-builtins = false', 'vendor = true']
    if args.stage0:
        stage0 = args.stage0.resolve() / "bin"
        settings.extend([f'rustc = {q(stage0 / "rustc")}', f'cargo = {q(stage0 / "cargo")}'])
    settings.extend(['[llvm]', 'download-ci-llvm = false', 'link-shared = true',
                     '[rust]', 'download-rustc = false', 'channel = "dev"', 'optimize = false',
                     'debug = false', 'debug-assertions = false', 'incremental = false',
                     'codegen-tests = false', 'lld = false', 'lto = "off"',
                     f'[target.{HOST}]', f'llvm-config = {q(config)}'])
    for key in ("CC", "CXX"):
        if key in os.environ:
            settings.append(f'{key.lower()} = {q(os.environ[key])}')
    settings.extend([f'[target.{TARGET}]', 'no-std = true'])
    config_file = work / "bootstrap.toml"
    config_file.write_text("\n".join(settings) + "\n")

    native = ROOT / "target/llvm-dcpu32"
    run("make", "-C", ROOT / "tools/llvm-dcpu32", f"-j{args.jobs}", f"LLVM_CONFIG={config}",
        f"BUILD={native}")
    run("cargo", "build", "--manifest-path", ROOT / "Cargo.toml", "--target-dir", ROOT / "target",
        "--release", "--locked", "-p", "dcpu32-rust", "-p", "dcpu32", "--bins")
    plugin = native / "libDCPU32.so"
    bindir = Path(output(config, "--bindir"))
    env = dict(os.environ, DCPU32_LLVM_PLUGIN=str(plugin))
    bootstrap = [sys.executable, source / "x.py", "build", "--config", config_file,
                 "--build-dir", work, "--stage", "1", "-j", str(args.jobs)]
    # Bootstrap recreates the stage1 sysroot per invocation. Install both
    # sets of libraries together so Cargo can also compile host build scripts.
    run(*bootstrap, "--target", f"{HOST},{TARGET}", "library", cwd=source, env=env)

    sysroot = work / HOST / "stage1"
    shutil.copy2(plugin, sysroot / "lib/libDCPU32.so")
    # rustc adds its host rustlib tools directory to the native linker search path.
    tools = sysroot / "lib/rustlib" / HOST / "bin"
    tools.mkdir(parents=True, exist_ok=True)
    shutil.copy2(ROOT / "target/release/dcpu32-ld", tools)
    mc_env = dict(os.environ)
    mc_env["LD_PRELOAD"] = os.pathsep.join(filter(None, [str(plugin), mc_env.get("LD_PRELOAD")]))
    run(bindir / "llvm-mc", "-arch=dcpu32", f"-triple={TARGET}", "-filetype=obj",
        ROOT / "tools/llvm-dcpu32/runtime.s", "-o", tools / "dcpu32-runtime.o", env=mc_env)
    rustc = sysroot / "bin/rustc"
    if TARGET not in output(rustc, "--print", "target-list").splitlines():
        raise SystemExit("built compiler did not register the DCPU32 target")
    if 'target_arch="dcpu32"' not in output(rustc, "--target", TARGET, "--print", "cfg").splitlines():
        raise SystemExit("built compiler selected the wrong guest architecture")
    host_libs = Path(output(rustc, "--target", HOST, "--print", "target-libdir"))
    for crate in ("std", "proc_macro"):
        if not any(host_libs.glob(f"lib{crate}-*.rlib")):
            raise SystemExit(f"host {crate} missing in {host_libs}")
    guest_libs = Path(output(rustc, "--target", TARGET, "--print", "target-libdir"))
    for crate in ("core", "alloc", "compiler_builtins"):
        if not any(guest_libs.glob(f"lib{crate}-*.rlib")):
            raise SystemExit(f"native {crate} missing in {guest_libs}")
    print(f"RUSTC={rustc}")


if __name__ == "__main__":
    main()
