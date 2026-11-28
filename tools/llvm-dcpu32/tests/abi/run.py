#!/usr/bin/env python3
"""Run the LLVM 23.1.6 DCPU32 ABI probe against hand-written assembly."""

import os
import re
from pathlib import Path
import struct
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
PLUGIN = Path(os.environ.get("DCPU32_PLUGIN", TARGET / "llvm-dcpu32/libDCPU32.so"))
TOOLS = Path(os.environ.get("DCPU32_TOOLS", TARGET / "release")).resolve()
VM = TOOLS / "dcpu32"
LINKER = TOOLS / "dcpu32-rust"


def run(*args):
    subprocess.run(args, check=True)


def make_boot_image(build, executable):
    # Bootstrap the CPU in physical mode, with each linked segment at its
    # normal address. The monitor gives the compiled entry a callback pointer.
    elf = executable.read_bytes()
    entry, phoff = struct.unpack_from("<II", elf, 24)
    entsize, count = struct.unpack_from("<HH", elf, 42)
    monitor = build / "monitor.s"
    monitor.write_text((HERE / "monitor.s").read_text().replace("ENTRY_ADDR", hex(entry)))
    monitor_bin = build / "monitor.bin"
    run(VM, "asm", monitor, monitor_bin)
    image = bytearray(monitor_bin.read_bytes())
    for index in range(count):
        kind, off, va, _, filesz, memsz, _, _ = struct.unpack_from(
            "<8I", elf, phoff + entsize * index
        )
        if kind == 1:  # PT_LOAD, with zero-filled tail.
            if va < 0x300000 or va + memsz > 0x1000000:
                raise ValueError("ABI test assumes segments above the monitor stack and in RAM")
            image.extend(bytes(max(0, va + memsz - len(image))))
            image[va : va + filesz] = elf[off : off + filesz]
    boot_image = build / "boot.bin"
    boot_image.write_bytes(image)
    return boot_image


def main():
    config = os.environ.get("LLVM_CONFIG", "llvm-config")
    version = subprocess.check_output([config, "--version"], text=True).strip()
    if version != "23.1.6":
        raise SystemExit(f"ABI test requires LLVM 23.1.6, found {version}")
    bindir = Path(subprocess.check_output([config, "--bindir"], text=True).strip())
    with tempfile.TemporaryDirectory(prefix="dcpu32-abi-") as tmp:
        build = Path(tmp)
        elf = build / "calls.elf"
        for optimization in ("-O0", "-O2"):
            compiler = [bindir / "llc", "-load", PLUGIN, "-march=dcpu32",
                        "-mtriple=dcpu32-unknown-none-elf", "-verify-machineinstrs",
                        optimization]
            objects = []
            for name in ("calls", "atomics"):
                obj = build / f"{name}.o"
                run(*compiler, "-filetype=obj", HERE / f"{name}.ll", "-o", obj)
                objects.append(obj)
            asm = build / "atomics.s"
            run(*compiler, "-filetype=asm", HERE / "atomics.ll", "-o", asm)
            listing = asm.read_text()
            fetch_add = listing.split("fetch_add:", 1)[1].split(".Lfunc_end", 1)[0]
            if not re.search(r"^\s*CAS\b", fetch_add, re.MULTILINE):
                raise SystemExit("fetch_add must issue a native CAS")
            if not re.search(r"^\s*FENCE\b", listing, re.MULTILINE):
                raise SystemExit("atomic fixture must issue a native FENCE")
            rtobj = build / "runtime.o"
            run(*compiler, "-filetype=obj", HERE / "runtime.ll", "-o", rtobj)
            names = subprocess.check_output([bindir / "llvm-nm", "--undefined-only", rtobj],
                                            text=True).split()
            helpers = {"__addsf3", "__muldf3", "__ltdf2", "__fixunssfsi", "__divdi3"}
            if missing := helpers.difference(names):
                raise SystemExit(f"missing expected runtime symbols {sorted(missing)}")
            run(LINKER, "link", elf, *objects)
            image = make_boot_image(build, elf)
            output = subprocess.check_output([VM, "run", image, "10000", "--ram-mib", "16"])
            if output != b"P":
                raise SystemExit(f"{optimization} ABI probe returned {output!r}; "
                                 "expected P (H: assembly callback, B/C: byval, V: varargs, A: atomics)")
            print(f"{optimization} ABI probe passed")


if __name__ == "__main__":
    main()
