#!/usr/bin/env python3
"""Compare native assembler bytes and run the large-frame ABI probe on Linux."""
import os
import re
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


def switch_sources(count, width, attribute):
    low, high = -8, -8 + count
    holes = {-2, 0, 3} if count == 64 else set()
    keys = [key for key in range(low, high) if key not in holes]
    answers = {key: 135 + index * 14 for index, key in enumerate(keys)}
    ir = [f"declare i32 @case{index}()" for index in range(len(keys))]
    ir.append(f"define i32 @dispatch(i{width} %key) {attribute} {{")
    ir.append(f"  switch i{width} %key, label %otherwise [")
    ir.extend(f"    i{width} {key}, label %block{index}" for index, key in enumerate(keys))
    ir.append("  ]")
    for index in range(len(keys)):
        ir.extend((f"block{index}:", f"  %value{index} = call i32 @case{index}()",
                   f"  ret i32 %value{index}"))
    ir.extend(("otherwise:", "  ret i32 1", "}"))

    answer_offset = width // 8
    high_word = "    LDW B,[I+4]" if width == 64 else ""
    asm = [f""".text
.globl _start
_start:
    ADDI SP,SP,-16
    LI R8,256
repeat:
    LA I,answers
    LA J,answers_end
check_case:
    LDW A,[I]
{high_word}
    CALL dispatch
    LDW B,[I+{answer_offset}]
    BNE A,B,fail
    ADDI I,I,{answer_offset + 4}
    BLTU I,J,check_case
    ADDI R8,R8,-1
    BNE R8,ZERO,repeat
    LI B,89
    JMP done
fail:
    LI B,33
done:
    LI EX,1
    SYS
    LI EX,0
    SYS"""]
    for index, key in enumerate(keys):
        asm.extend((f".globl case{index}", f"case{index}:", f"    LI A,{answers[key]}", "    RET"))
    asm.extend((".section .rodata", ".balign 4", "answers:"))
    boundary = 1 << (width - 1)
    test_keys = [*range(low, high), low - 1, high, -boundary, boundary - 1]
    if width == 64:
        # These would select real cases if the guard used only the low word.
        test_keys.extend(((1 << 32) + low, -(1 << 32) + high - 1))
    for key in test_keys:
        asm.append(f".long {key & 0xffffffff}")
        if width == 64:
            asm.append(f".long {key >> 32}")
        asm.append(f".long {answers.get(key, 1)}")
    asm.append("answers_end:")
    return "\n".join(ir) + "\n", "\n".join(asm) + "\n"


def check_switch_tables(work, llc, mc, env, emu, handler):
    def exercise(entry, dispatch):
        app = work / "switch.elf"
        run(TOOLS / "dcpu32-ld", "--gc-sections", "-o", app, entry, dispatch)
        retired_counts = []
        for mode in ([], ["--no-cache"]):
            output = run(emu, "run", handler, "3000000", "--user", app, *mode,
                         capture_output=True, text=True)
            status = re.search(r"Halted steps=\d+ retired=(\d+)", output.stderr)
            if output.stdout != "Y" or not status or "cause=0x1 " not in output.stderr:
                raise AssertionError(f"switch returned {output.stdout!r}: {output.stderr}")
            retired_counts.append(int(status[1]))
        if retired_counts[0] != retired_counts[1]:
            raise AssertionError(f"switch instruction count depends on cache mode: {retired_counts}")
        return retired_counts[0]

    source = work / "switch.ll"
    caller = work / "switch-caller.s"
    entry = work / "switch-caller.o"
    assembly = work / "switch.s"
    dispatch = work / "switch.o"
    baseline = 0
    for count, width, opt, disabled in (
        (16, 32, 2, False), (64, 32, 0, False),
        (64, 32, 2, True), (64, 32, 2, False), (64, 64, 2, False),
    ):
        attribute = '"no-jump-tables"="true"' if disabled else ""
        ir, asm = switch_sources(count, width, attribute)
        source.write_text(ir)
        caller.write_text(asm)
        run(*mc, caller, "-o", entry, env=env)
        flags = [*llc, f"-O{opt}", "-function-sections", "-data-sections", source]
        run(*flags, "-filetype=asm", "-o", assembly)
        table_expected = count >= 32 and not disabled
        if (".LJTI" in assembly.read_text()) != table_expected:
            raise AssertionError(f"unexpected jump-table selection for {count=} {width=} {opt=} {disabled=}")
        run(*flags, "-filetype=obj", "-o", dispatch)
        retired = exercise(entry, dispatch)
        if disabled:
            baseline = retired
        if table_expected and width == 32 and opt == 2:
            if not 0 < retired < baseline:
                raise AssertionError(f"jump table took {retired} instructions, branches took {baseline}")
            run(*mc, assembly, "-o", dispatch, env=env)
            if exercise(entry, dispatch) != retired:
                raise AssertionError("assembling the jump-table listing changed execution")
            print(f"64-entry switch including holes and default: {baseline} -> {retired} instructions")


def main():
    config = os.getenv("LLVM_CONFIG", "llvm-config")
    bindir = Path(run(config, "--bindir", capture_output=True, text=True).stdout.strip())
    # llvm-mc 23.1.6 has no -load option. The shared backend registers itself at load.
    env = dict(os.environ)
    env["LD_PRELOAD"] = os.pathsep.join(filter(None, [str(PLUGIN), env.get("LD_PRELOAD")]))
    mc = [bindir / "llvm-mc", "-arch=dcpu32", "-triple=unknown-unknown-none-elf", "-filetype=obj"]
    llc = [bindir / "llc", "-load", PLUGIN, "-march=dcpu32", "-mtriple=unknown-unknown-none-elf",
           "-verify-machineinstrs"]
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

        alignment = work / "alignment.s"
        for size in range(1, 9):
            alignment.write_text("JMP target\n.byte " + ",".join(["17"] * size)
                                 + "\n.align 16\ntarget: HALT\n")
            assemble(alignment)
            run(emu, "asm", alignment, raw)
            expected = (struct.pack("<I", (38 << 26) | 3) + bytes([17]) * size
                        + bytes(12 - size) + struct.pack("<I", 50 << 26))
            if code() != expected or raw.read_bytes() != expected:
                raise AssertionError(f"incorrect instruction alignment after {size} data bytes")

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

        wrapped = work / "wrapped.s"
        wrapped.write_text("here:\nJMP here+0xfffffffc\nBEQ A,B,here+0xfffffffc\n.word 0xc8000000\n")
        assemble(wrapped)
        run(emu, "asm", wrapped, raw)
        if raw.read_bytes() != code():
            raise AssertionError("Rust and LLVM disagree on wrapped label addends")
        jump, branch = struct.unpack_from("<II", raw.read_bytes())
        if jump & 0x3ffffff != 0x3fffffe or branch & 0x3ffff != 0x3fffd:
            raise AssertionError("wrapped local targets must encode word displacements -2 and -3")

        # The external symbol lands immediately after the branch. Its RELA
        # addend therefore equals the byte displacement from the next PC.
        destination = work / "destination.s"
        destination.write_text(".text\n.globl destination\ndestination: HALT\n")
        dest_obj = destination.with_suffix(".o")
        run(*mc, destination, "-o", dest_obj, env=env)
        branch_src = work / "branch.s"
        linked_branch = work / "branch.elf"
        for instruction, bits in [("BEQ A,B,", 18), ("JMP ", 26)]:
            span = 1 << (bits + 1)
            mask = (1 << bits) - 1
            for delta in [-span, span - 4, -span - 4, span, 2]:
                branch_src.write_text(f".text\n.globl _start\n_start: {instruction}destination{delta:+}\n")
                assemble(branch_src)
                args = [TOOLS / "dcpu32-ld", obj, dest_obj, "-o", linked_branch]
                if -span <= delta < span and delta % 4 == 0:
                    run(*args)
                    previous = linked_branch.read_bytes()
                    entry, phoff = struct.unpack_from("<II", previous, 24)
                    _, offset, va = struct.unpack_from("<III", previous, phoff)
                    encoded, = struct.unpack_from("<I", previous, offset + entry - va)
                    if encoded & mask != (delta // 4) & mask:
                        raise AssertionError(f"incorrect PC{bits} field for {delta}")
                else:
                    failed = subprocess.run(args, capture_output=True, text=True)
                    if (failed.returncode <= 0 or f"PC{bits} relocation" not in failed.stderr
                            or linked_branch.read_bytes() != previous):
                        raise AssertionError(f"incorrect PC{bits} rejection for {delta}: {failed.stderr}")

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
                         ".long winner+4, local_data, absent, buffer\nlocal_data:\n.long 42\n")
        second = work / "second.s"
        second.write_text(".text\n.globl winner\nwinner:\nRET\n"
                          ".bss\n.globl buffer\n.balign 16384\nbuffer: .space 1048576\n")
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
        data = struct.unpack_from("<5I", binary, rw[1])
        buffer = data[3]
        if ([branches[0] & 0x3ffffff, branches[1] & 0x3ffff] != [2, 1]
                or data != (rx[2] + 16, rw[2] + 16, 0, buffer, 42)
                or buffer % 16384 or buffer < rw[2] + 20
                or (rw[4], rw[5]) != (20, buffer - rw[2] + 1048576)):
            raise AssertionError(f"bad weak, local or BSS layout: {headers}, {branches}, {data}")
        duplicate = subprocess.run([linker, "link", linked, *inputs, inputs[1]],
                                   capture_output=True, text=True)
        if duplicate.returncode <= 0 or "duplicate definition" not in duplicate.stderr or linked.read_bytes() != binary:
            raise AssertionError("duplicate strong symbol did not preserve the previous ELF")

        # Resolving buffer from the archive also brings in the strong winner.
        # With section GC enabled the requested entry must point to its RET.
        archive = work / "libwinner.a"
        run(bindir / "llvm-ar", "rcs", archive, inputs[1])
        for lib, root in (("winner", "--undefined=buffer"), (":libwinner.a", "-ubuffer")):
            run(TOOLS / "dcpu32-ld", "--entry=winner", "--gc-sections", root,
                f"--library-path={work}", f"--library={lib}", inputs[0], "-o", linked)
            image = linked.read_bytes()
            start, phoff = struct.unpack_from("<II", image, 24)
            _, offset, va, _, size = struct.unpack_from("<5I", image, phoff)
            if start != va or size != 4 or struct.unpack_from("<I", image, offset)[0] != 0xa3380000:
                raise AssertionError("entry did not select the archive's strong definition")

            loads = [struct.unpack_from("<8I", image, phoff + i * 32)
                     for i in range(struct.unpack_from("<H", image, 44)[0])]
            writable = [(va, filesz, memsz) for typ, _, va, _, filesz, memsz, flags, _ in loads
                        if typ == 1 and flags == 6]
            if len(writable) != 1 or writable[0][0] % 16384 or writable[0][1:] != (0, 1048576):
                raise AssertionError(f"explicit undefined root lost its aligned BSS: {writable}")

        # The inner pop forces extraction, the outer pop makes the second
        # occurrence lazy. A second forced extraction would duplicate winner.
        weak = work / "weak-entry.s"
        weak.write_text(".text\n.weak winner\nwinner:\nNOP\n")
        weak_obj = weak.with_suffix(".o")
        run(*mc, weak, "-o", weak_obj, env=env)
        run(TOOLS / "dcpu32-ld", "--entry=winner", "--gc-sections", weak_obj,
            "--push-state", "--whole-archive", "--push-state", "--no-whole-archive",
            "--pop-state", archive, "--pop-state", archive, "-o", linked)
        image = linked.read_bytes()
        phoff = struct.unpack_from("<I", image, 28)[0]
        offset = struct.unpack_from("<I", image, phoff + 4)[0]
        if struct.unpack_from("<I", image, offset)[0] != 0xa3380000:
            raise AssertionError("nested linker state failed to select the strong RET")

        entry = work / "entry.o"
        run(*mc, HERE / "entry.s", "-o", entry, env=env)
        handler = work / "handler.bin"
        run(emu, "asm", ROOT / "examples/handler.s", handler)
        for level in (0, 2):
            frame = work / "frame.o"
            run(*llc, f"-O{level}", "-filetype=obj", HERE / "frame.ll", "-o", frame)
            app = work / "frame.elf"
            run(TOOLS / "dcpu32-rust", "link", app, entry, frame)
            for mode in ([], ["--no-cache"]):
                result = run(emu, "run", handler, "2000", "--user", app, *mode,
                             capture_output=True, text=True)
                if result.stdout != "A" or "Halted" not in result.stderr or "cause=0x1 " not in result.stderr:
                    raise AssertionError(f"unexpected guest output {result.stdout!r}: {result.stderr}")
        check_switch_tables(work, llc, mc, env, emu, handler)
    print("51 machine encodings, alias layout, 10 branch relocation cases, 3 assembler errors, and 4 frame ABI runs passed")


if __name__ == "__main__":
    main()
