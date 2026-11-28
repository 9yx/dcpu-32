#!/usr/bin/env python3
"""Compare native assembler bytes and run the large-frame ABI probe on Linux."""
import os
import struct
from pathlib import Path
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
TOOLS = Path(os.getenv("DCPU32_TOOLS", ROOT / "target/release")).resolve()
PLUGIN = Path(os.getenv("DCPU32_PLUGIN", ROOT / "target/llvm-dcpu32/libDCPU32.so")).resolve()


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def main():
    config = os.getenv("LLVM_CONFIG", "llvm-config")
    bindir = Path(run(config, "--bindir", capture_output=True, text=True).stdout.strip())
    # llvm-mc 23.1.6 has no -load option. The shared backend registers itself at load.
    env = dict(os.environ)
    env["LD_PRELOAD"] = os.pathsep.join(filter(None, [str(PLUGIN), env.get("LD_PRELOAD")]))
    mc = [bindir / "llvm-mc", "-arch=dcpu32", "-triple=unknown-unknown-none-elf", "-filetype=obj"]
    llc = [bindir / "llc", "-load", PLUGIN, "-march=dcpu32", "-mtriple=unknown-unknown-none-elf",
           "-verify-machineinstrs", "-filetype=obj"]
    emu = TOOLS / "dcpu32"
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        obj = work / "test.o"

        def assemble(source):
            run(*mc, source, "-o", obj, env=env)

        def code():
            dest = work / "code.bin"
            run(bindir / "llvm-objcopy", "--dump-section", f".text={dest}", obj)
            return dest.read_bytes()

        assemble(HERE / "all.s")
        raw = work / "all.bin"
        run(emu, "asm", HERE / "all.s", raw)
        expected = raw.read_bytes()
        if len(expected) != 51 * 4 or code() != expected:
            raise AssertionError("LLVM and Rust encoders disagree on the 51 ISA instructions")

        aliases = work / "aliases.s"
        aliases.write_text("LI A,1\nLA B,target\nJSR target\nRET\ntarget:\nNOP\nSET C,X\n")
        assemble(aliases)
        # The address remains a link-time relocation. The target follows two
        # full-width loads, a JSR, and a RET, at offset 24 in .text.
        blob = code()
        words = [int.from_bytes(blob[i:i+4], "little") for i in range(0, len(blob), 4)]
        if [w >> 26 for w in words] != [22, 20, 22, 20, 39, 40, 0, 11] or words[1] & 1023 != 1:
            raise AssertionError(f"unexpected LI/LA/JSR/RET layout: {words}")
        if words[-1] != ((11 << 26) | (2 << 22) | (3 << 18) | (12 << 14)):
            raise AssertionError("SET C,X did not encode BOR C,X,ZERO")
        if words[4] & 0x3ffffff != 1:
            raise AssertionError("JSR displacement does not point to the local label")

        invalid = work / "invalid.s"
        for line, message in [("ADDI A,B,131072", "immediate does not fit"),
                              ("STW R16,[SP]", "expected DCPU32 register"),
                              ("LDW A,[SP+missing]", "expected absolute immediate")]:
            invalid.write_text(line + "\n")
            bad = subprocess.run([*mc, invalid, "-o", obj], env=env, capture_output=True, text=True)
            if bad.returncode <= 0 or message not in bad.stderr:
                raise AssertionError(f"expected a diagnostic for {line}: {bad.stderr}")

        # Reference a weak definition in the same module that is overridden by
        # a second object. A missing weak reference resolves to zero.
        first = work / "first.s"
        first.write_text(".text\n.globl _start\n_start:\nJMP winner\nBEQ A,B,winner\n"
                         ".weak winner\nwinner:\nNOP\n.data\n.weak absent\n"
                         ".long winner+4, local_data, absent\nlocal_data:\n.long 42\n")
        second = work / "second.s"
        second.write_text(".text\n.globl winner\nwinner:\nRET\n"
                          ".bss\n.balign 16\n.space 1048576\n")
        inputs = [work / "first.o", work / "second.o"]
        for src, dest in zip([first, second], inputs):
            run(*mc, src, "-o", dest, env=env)
        linked = work / "weak.elf"
        linker = TOOLS / "dcpu32-rust"
        run(linker, "link", linked, *inputs)
        binary = linked.read_bytes()
        phoff = struct.unpack_from("<I", binary, 28)[0]
        phnum = struct.unpack_from("<H", binary, 44)[0]
        headers = [struct.unpack_from("<8I", binary, phoff + 32 * i) for i in range(phnum)]
        rx, rw = headers
        branches = struct.unpack_from("<II", binary, rx[1])
        data = struct.unpack_from("<4I", binary, rw[1])
        if ([branches[0] & 0x3ffffff, branches[1] & 0x3ffff] != [2, 1]
                or data != (rx[2] + 16, rw[2] + 12, 0, 42)
                or (rw[4], rw[5]) != (16, 1048592)):
            raise AssertionError(f"bad weak, local or BSS layout: {headers}, {branches}, {data}")
        duplicate = subprocess.run([linker, "link", linked, *inputs, inputs[1]],
                                   capture_output=True, text=True)
        if duplicate.returncode <= 0 or "duplicate definition" not in duplicate.stderr or linked.read_bytes() != binary:
            raise AssertionError("duplicate strong symbol did not preserve the previous ELF")

        entry = work / "entry.o"
        run(*mc, HERE / "entry.s", "-o", entry, env=env)
        handler = work / "handler.bin"
        run(emu, "asm", ROOT / "examples/handler.s", handler)
        for level in (0, 2):
            frame = work / "frame.o"
            run(*llc, f"-O{level}", HERE / "frame.ll", "-o", frame)
            app = work / "frame.elf"
            run(TOOLS / "dcpu32-rust", "link", app, entry, frame)
            for mode in ([], ["--no-cache"]):
                result = run(emu, "run", handler, "2000", "--user", app, *mode,
                             capture_output=True, text=True)
                if result.stdout != "A" or "Halted" not in result.stderr or "cause=0x1 " not in result.stderr:
                    raise AssertionError(f"unexpected guest output {result.stdout!r}: {result.stderr}")
    print("51 machine encodings, alias layout, 3 assembler errors, and 4 frame ABI runs passed")


if __name__ == "__main__":
    main()
