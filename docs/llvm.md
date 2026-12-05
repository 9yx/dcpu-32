English · [Русский](llvm.ru.md) · [简体中文](llvm.zh-Hans.md) · [日本語](llvm.ja.md)

<a id="нативный-backend-dcpu-32-для-llvm-2316"></a>

# Native DCPU-32 backend for LLVM 23.1.6

The `libDCPU32.so` module registers the `dcpu32` target in LLVM. `llc` accepts LLVM IR or bitcode, allocates values to DCPU-32 registers, and generates assembly or ELF32 with DCPU-32 machine code. Calls between objects use the processor ABI. [ABI specification](abi.md)

<a id="сборка-и-запуск-приложения-на-rust"></a>

## Building and running a Rust application

Building Rust applications uses the built-in `dcpu32-unknown-none-elf` target of the project rustc 1.100.0 and the native LLVM module **23.1.6**. First build the compiler according to the instructions and export `RUSTC`. [Building the sysroot](../tools/rustc-dcpu32/README.md)

```sh
tools/rustc-dcpu32/guest-build.py build --release --manifest-path guest/hello/Cargo.toml --bin hello \
    --target dcpu32-unknown-none-elf --target-dir target/guest
target/release/dcpu32 asm examples/handler.s /tmp/handler.bin
target/release/dcpu32 run /tmp/handler.bin 100000 \
    --user target/guest/dcpu32-unknown-none-elf/release/hello --arg --upper --arg rust
```

The guest prints `hello: RUST`. The `dcpu32-rust build` driver uses the same Cargo and lets you choose the output file name. For a source file without a manifest, the `tools/llvm-dcpu32/build-rust.sh INPUT.rs OUTPUT.elf` wrapper is available. [Building applications](rust-apps.md)

<a id="интерфейс-llvm"></a>

## LLVM interface

```sh
bin=$("$LLVM_CONFIG" --bindir)
plugin="$PWD/target/llvm-dcpu32/libDCPU32.so"
"$bin/llc" -load "$plugin" -march=dcpu32 -mtriple=dcpu32-unknown-none-elf \
    -O2 -verify-machineinstrs -filetype=obj input.ll -o input.o
LD_PRELOAD="$plugin" "$bin/llvm-mc" -arch=dcpu32 -triple=dcpu32-unknown-none-elf \
    -filetype=obj support.s -o support.o
target/release/dcpu32-rust link app.elf input.o support.o
```

One of the objects needs a global symbol `_start`. To get a listing, specify `-filetype=asm` and `-o input.s`. The architecture is set explicitly via `-march` on `llc` or `-arch` on `llvm-mc`. For `llvm-mc` 23.1.6 on Linux, the module is loaded via `LD_PRELOAD`. Standard LLVM MC directives allow describing sections, global symbols, and types. LLVM MC accepts every 51 hardware DCPU-32 instruction, the `[SP+16]` memory forms, and the pseudo-instructions `LI`, `LA`, `SET`, `JSR`, `RET`.

The target uses the little-endian data layout `e-m:e-p:32:32-i64:64-n32-S128`, 32-bit pointers, stack alignment of 16 bytes, static addressing, and the small code model. SelectionDAG selects native integer operations, signed and unsigned loads, branches, and calls. The call code supports register saving, stack arguments, even slots for 64-bit values, a variable number of arguments, `sret`, and `byval`. For atomic updates of aligned RAM, `CAS` and `FENCE` are used, including updating part of a word while preserving neighboring bytes. The native atomic profile covers 8, 16, and 32 bits. Operations on `float`/`double` and some operations with `i64` require compiler-rt functions built for DCPU-32. The runtime includes `memcmp`, `bcmp`, `memcpy`, `memmove`, `memset`, `strlen`, and the `SYS` gateway.

The assembly `memcpy` moves blocks of four 32-bit words when both pointers are aligned or can become aligned after the same prefix. When the alignments differ, it copies four bytes per iteration. `memmove` uses this path for forward copying. For these two functions, the linker selects implementations from the application and `compiler_builtins` before the fallback implementations from the runtime. [Runtime code](../tools/llvm-dcpu32/runtime.s)

For large buffers, `memset` advances with byte writes up to the aligned address, then fills memory in blocks of 32 bytes and writes the remainder. Short buffers are filled byte by byte. With a zero length, the function immediately returns the original pointer. When the installed runtime contains the `.text.memset` section, the standard Rust linker prefers this implementation over the weak `memset` from `compiler_builtins`. A strong symbol from the application object retains priority.

In the machine test, filling 64 KiB required **22 592** completed guest instructions, including startup and result verification. The weak `memset` from the same sysroot required **49 249** instructions. The reduction was **54,1%**. [Machine test](../tools/llvm-dcpu32/tests/memset.s) · [Verification command](../tools/llvm-dcpu32/tests/check.sh) · [LLVM contract](https://llvm.org/docs/LangRef.html#llvm-memset-intrinsics)

`memcmp` and `bcmp` compare four 32-bit words per iteration when the buffers can be aligned with a single byte prefix. At the first mismatch within a word, `memcmp` determines the order by the lowest differing byte. For short buffers, different offsets relative to the word boundary, and remaining bytes, byte-by-byte comparison is used. With the `.text.memcmp` section installed, the standard Rust linker prefers these functions over the weak versions from `compiler_builtins`. Strong symbols from application objects retain priority.

In the machine test, comparing equal buffers of 64 KiB required **65 585** completed guest instructions instead of **458 790** with the previous runtime or the weak `memcmp` from the sysroot. The reduction was **85,7%**. `bcmp` passes the same test with the same number of instructions. [Machine test](../tools/llvm-dcpu32/tests/memcmp.s) · [C contract](https://www.open-std.org/jtc1/sc22/wg14/www/docs/n1570.pdf#page=383)

`llvm.frameaddress(0)` returns the frame pointer `R10`, which remains stable when `SP` changes dynamically. `llvm.returnaddress(0)` returns the input value `L` even after a nested call. For a depth above zero, both intrinsics return a null pointer. The ABI does not define a frame chain. [LLVM contract](https://llvm.org/docs/LangRef.html#llvm-frameaddress-intrinsic) · [Machine test](../tools/llvm-dcpu32/tests/machine/frame.ll)

For a CPU profile tied to the source, build the required Rust objects with `-C debuginfo=2` and pass the linker `dcpu32-ld` the parameter `--profile-symbols`. These parameters work for executables and shared libraries. The linker computes the final addresses of the DWARF records and stores the source lines and inlined calls in the `.dcpu.source` section. In `.dcpu.unwind` it writes the rules for computing the frame address and restoring the L and R10 registers from the DWARF CFI. Both sections remain in the ELF file outside the loadable segments. `--strip-debug` preserves function names, `--strip-all` strips the profiling tables. [Building tables](../tools/dcpu32-rust/src/native_link/profile_debug.rs) · [Example with a guest library](../os/tests/bpfprof-symbols.py)

For dense `switch` LLVM can replace the comparison tree with a jump table. The standard threshold is 32 branches, after which LLVM takes the range density into account. If `default` is reachable, LLVM checks the index before reading. Gaps in the range lead to `default`. The table contains 32-bit block addresses in a read-only section. The load `LDW` and the jump `JALR ZERO` preserve the return address in `L`. The function attribute `"no-jump-tables"="true"` disables the tables. [Range check in LLVM](https://raw.githubusercontent.com/llvm/llvm-project/llvmorg-23.1.6/llvm/lib/CodeGen/SelectionDAG/SelectionDAGBuilder.cpp) · [Machine test](../tools/llvm-dcpu32/tests/machine/check.py)

In the machine test at `-O2`, a range of 64 positions with gaps, negative values and out-of-bounds access required 441 377 completed guest instructions instead of 486 433 with the tables disabled. The reduction was 9,26% over the whole test run. The check also executes a 64-bit `switch` with invalid keys whose low word matches the low word of a valid key.

In Lean, the range check, the preservation of the accepted index under truncation, the bounds of the 32-bit read and the jump without writing the return address are proven. [Proofs and trace comparison](../verification/README.md#проверенные-свойства)

The guest Rust sysroot provides conversions between `i128`, `u128` and `f32`, `f64`, as well as the remainder `%` for both formats. The LLVM module selects the functions `compiler_builtins`. For separate linking of LLVM IR, pass the archive `libcompiler_builtins-*.rlib` from the directory returned by `rustc --target dcpu32-unknown-none-elf --print target-libdir`, and the object from `runtime.s`. The standard build via Cargo links them automatically. The conversions via Rust `as` are checked for round-to-nearest-even and saturation at the bounds of the integer range. The remainder check includes subnormal values and the sign of zero. [Rust test](../tools/llvm-dcpu32/tests/soft_float.rs) · [LLVM IR linking](../tools/llvm-dcpu32/tests/check.sh) · [Rust as rules](https://doc.rust-lang.org/reference/expressions/operator-expr.html#numeric-cast)

<a id="перемещаемые-объекты"></a>

## Relocatable objects

The input format of the static linker is ELFCLASS32, little-endian, System V, `ET_REL = 1`, `EM_NONE = 0`, `e_flags = 0x44430101`. For addresses, `SHT_RELA` records with an explicit signed addend are used. Let S be the symbol address, A the addend, P the address of the word being fixed up.

| Type | No. | Field value |
|---|---:|---|
| ABS32 | 1 | Full 32-bit S + A |
| PC26 | 2 | Signed (S + A − P − 4) / 4 in the low 26 bits |
| PC18 | 3 | The same in the low 18 bits |
| HI22 | 4 | High 22 bits of S + A for LUI |
| LO10 | 5 | Low 10 bits of S + A for ORI |

For PC18 and PC26, the LLVM assembler and the linker compute the difference of byte addresses modulo 2³² and interpret it as a signed 32-bit number. They then check divisibility by four and the range of the offset in words. On overflow, the build returns an error. The high bits of the instruction encoding are preserved. Sections are merged into page-aligned RX, R and RW segments. The linker respects the alignment of each input section at its virtual address, including alignment greater than a page for static Rust objects with `#[repr(align(...))]`. The BSS tail occupies process memory and is described via `p_memsz`. Local symbols belong to their own object, a global strong definition overrides a weak one, an undefined weak reference gets zero. The result passes the standard validation of the DCPU32-ELF1 loader. [Static linker](../tools/dcpu32-rust/src/native_link.rs)

The linker extracts the required objects from the `.a` archives and the Rust libraries `.rlib`, selects one copy of a COMDAT group and, at `--gc-sections`, removes unreachable sections. The profile is designed for static ELF. PIC, dynamic linking, TLS relocations, exception unwinding and automatic far jumps are outside it.

<a id="проверка"></a>

## Verification

```sh
make -C tools/llvm-dcpu32 check
```

The verification builds the Rust tools, compares the machine words of the two assemblers, executes the combination of LLVM code and hand-written assembler at `-O0` and `-O2`, checks atomics, normal and dynamic stack frames, then runs the Rust application. The Lean module contains proofs of the HI22/LO10 and PC18/PC26 formulas and of the preservation of bits outside the modified field. They can be checked with the command `(cd verification && lake build Dcpu)` on Lean 4.35.0. The executable tests check the C++ and Rust implementations. [Backend tests](../tools/llvm-dcpu32/tests) · [Lean verification](../verification/README.md)
