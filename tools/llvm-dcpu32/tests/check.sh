#!/bin/sh
# Assemble and run LLVM modules through DCPU32's native tools.
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH='' cd -- "$here/../../.." && pwd)
llc=${LLC:-"$( "${LLVM_CONFIG:-llvm-config}" --bindir )/llc"}
rustc=${RUSTC:-rustc}
plugin=${DCPU32_PLUGIN:-"$root/target/llvm-dcpu32/libDCPU32.so"}
case "$plugin" in /*) ;; *) plugin="$PWD/$plugin" ;; esac
export DCPU32_LLVM_PLUGIN="$plugin"
tools=${DCPU32_TOOLS:-"$root/target/release"}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

"$tools/dcpu32" asm "$root/examples/handler.s" "$tmp/handler.bin"
printf Y > "$tmp/expected"
printf W > "$tmp/expected-wide"
printf T > "$tmp/expected-emutls"
target_lib=$("$rustc" --target dcpu32-unknown-none-elf --print target-libdir)
LD_PRELOAD="$plugin" "$(dirname -- "$llc")/llvm-mc" -arch=dcpu32 -triple=dcpu32-unknown-none-elf \
    -filetype=obj "$here/../runtime.s" -o "$tmp/runtime.o"
for opt in 0 2; do
    "$llc" -load "$plugin" -march=dcpu32 -mtriple=dcpu32-unknown-none-elf \
        -emulated-tls -O"$opt" -verify-machineinstrs -filetype=obj "$here/emutls.ll" -o "$tmp/emutls.o"
    "$tools/dcpu32-ld" --gc-sections -o "$tmp/emutls.elf" "$tmp/emutls.o"
    "$tools/dcpu32" run "$tmp/handler.bin" 200000 --user "$tmp/emutls.elf" \
        >"$tmp/stdout" 2>"$tmp/status"
    cmp "$tmp/expected-emutls" "$tmp/stdout"
    grep -Eq 'Halted .*cause=0x1 ' "$tmp/status"
    "$llc" -load "$plugin" -march=dcpu32 -mtriple=dcpu32-unknown-none-elf \
        -mcpu=generic -O"$opt" -verify-machineinstrs -filetype=obj "$here/wide.ll" -o "$tmp/wide.o"
    "$tools/dcpu32-ld" --gc-sections -o "$tmp/wide.elf" "$tmp/wide.o" \
        "$target_lib"/libcompiler_builtins-*.rlib "$tmp/runtime.o"
    "$tools/dcpu32" run "$tmp/handler.bin" 200000 --user "$tmp/wide.elf" \
        >"$tmp/stdout" 2>"$tmp/status"
    cmp "$tmp/expected-wide" "$tmp/stdout"
    grep -Eq 'Halted .*cause=0x1 ' "$tmp/status"
    "$llc" -load "$plugin" -march=dcpu32 -mtriple=dcpu32-unknown-none-elf \
        -mcpu=generic -O"$opt" -verify-machineinstrs -filetype=obj "$here/entry.ll" -o "$tmp/entry.o"
    "$rustc" --target dcpu32-unknown-none-elf --edition 2021 -C opt-level="$opt" \
        -C panic=abort -C link-arg="$tmp/entry.o" "$here/arithmetic.rs" -o "$tmp/app.elf"
    for cache in cached uncached; do
        set --
        if [ "$cache" = uncached ]; then set -- --no-cache; fi
        "$tools/dcpu32" run "$tmp/handler.bin" 50000 --user "$tmp/app.elf" "$@" \
            >"$tmp/stdout" 2>"$tmp/status"
        cmp "$tmp/expected" "$tmp/stdout"
        grep -Eq 'Halted .*cause=0x1 ' "$tmp/status"
    done
done
printf M > "$tmp/expected-memory"
# Resolve memcpy before the probe pulls in the runtime for its exit syscall.
DCPU32_RUNTIME="$tmp/runtime.o" "$rustc" --target dcpu32-unknown-none-elf --edition 2021 \
    -C opt-level=2 -C panic=abort -C linker="$tools/dcpu32-ld" -C link-arg=-u -C link-arg=memcpy \
    "$here/memcpy.rs" -o "$tmp/memcpy.elf"
"$tools/dcpu32" run "$tmp/handler.bin" 60000 --user "$tmp/memcpy.elf" >"$tmp/stdout" 2>"$tmp/status"
cmp "$tmp/expected-memory" "$tmp/stdout"
grep -Eq 'Halted .*cause=0x1 ' "$tmp/status"
for runtime in explicit selected; do
    set --
    if [ "$runtime" = explicit ]; then set -- -C link-arg="$tmp/runtime.o"; fi
    DCPU32_RUNTIME="$tmp/runtime.o" "$rustc" --target dcpu32-unknown-none-elf --edition 2021 \
        -C opt-level=2 -C panic=abort -C linker="$tools/dcpu32-ld" "$@" "$here/memory.rs" -o "$tmp/memory.elf"
    "$tools/dcpu32" run "$tmp/handler.bin" 30000000 --user "$tmp/memory.elf" \
        >"$tmp/stdout" 2>"$tmp/status"
    cmp "$tmp/expected-memory" "$tmp/stdout"
    grep -Eq 'Halted .*cause=0x1 ' "$tmp/status"
done
LD_PRELOAD="$plugin" "$(dirname -- "$llc")/llvm-mc" -arch=dcpu32 -triple=dcpu32-unknown-none-elf \
    -filetype=obj "$here/memset.s" -o "$tmp/memset.o"
DCPU32_RUNTIME="$tmp/runtime.o" "$tools/dcpu32-ld" --gc-sections -o "$tmp/memset.elf" \
    "$tmp/memset.o" "$target_lib"/libcompiler_builtins-*.rlib
"$tools/dcpu32" run "$tmp/handler.bin" 300000 --user "$tmp/memset.elf" \
    >"$tmp/stdout" 2>"$tmp/status"
cmp "$tmp/expected-memory" "$tmp/stdout"
retired=$(sed -n 's/^Halted steps=[0-9]* retired=\([0-9]*\) .*cause=0x1 .*/\1/p' "$tmp/status")
test -n "$retired"
test "$retired" -lt 40000
echo "memset (64 KiB): $retired retired instructions"
printf C > "$tmp/expected-compare"
for symbol in memcmp bcmp; do
    sed "s/CALL memcmp/CALL $symbol/" "$here/memcmp.s" > "$tmp/compare.s"
    LD_PRELOAD="$plugin" "$(dirname -- "$llc")/llvm-mc" -arch=dcpu32 -triple=dcpu32-unknown-none-elf \
        -filetype=obj "$tmp/compare.s" -o "$tmp/compare.o"
    DCPU32_RUNTIME="$tmp/runtime.o" "$tools/dcpu32-ld" --gc-sections -o "$tmp/compare.elf" \
        "$tmp/compare.o" "$target_lib"/libcompiler_builtins-*.rlib
    "$tools/dcpu32" run "$tmp/handler.bin" 750000 --user "$tmp/compare.elf" \
        >"$tmp/stdout" 2>"$tmp/status"
    cmp "$tmp/expected-compare" "$tmp/stdout"
    retired=$(sed -n 's/^Halted steps=[0-9]* retired=\([0-9]*\) .*cause=0x1 .*/\1/p' "$tmp/status")
    test -n "$retired"
    test "$retired" -lt 100000
    echo "$symbol (64 KiB): $retired retired instructions"
done
cat > "$tmp/override.s" <<'ASM'
.text
.globl memset
memset:
    RET
ASM
LD_PRELOAD="$plugin" "$(dirname -- "$llc")/llvm-mc" -arch=dcpu32 -triple=dcpu32-unknown-none-elf \
    -filetype=obj "$tmp/override.s" -o "$tmp/override.o"
DCPU32_RUNTIME="$tmp/runtime.o" "$tools/dcpu32-ld" --gc-sections -u __dcpu32_syscall \
    -o "$tmp/override.elf" "$tmp/memset.o" "$target_lib"/libcompiler_builtins-*.rlib "$tmp/override.o"
"$tools/dcpu32" run "$tmp/handler.bin" 300000 --user "$tmp/override.elf" \
    >"$tmp/stdout" 2>"$tmp/status"
test ! -s "$tmp/stdout"
grep -Eq 'Halted .*cause=0x1 ' "$tmp/status"
"$here/../build-rust.sh" "$root/guest/hello/src/main.rs" "$tmp/hello.elf"
printf 'hello: RUST\n' > "$tmp/expected"
"$tools/dcpu32" run "$tmp/handler.bin" 100000 --user "$tmp/hello.elf" --arg --upper --arg rust \
    > "$tmp/stdout" 2>"$tmp/status"
cmp "$tmp/expected" "$tmp/stdout"
grep -Eq 'Halted .*cause=0x1 ' "$tmp/status"
echo "LLVM IR, Rust objects, soft-float conversions, remainder and native memory operations passed. The SDK application printed hello: RUST."
LD_PRELOAD="$plugin" "$(dirname -- "$llc")/llvm-mc" -arch=dcpu32 -triple=dcpu32-unknown-none-elf \
    -filetype=obj "$here/shared.s" -o "$tmp/shared.o"
"$tools/dcpu32-ld" -shared -soname libfixture.so --gc-sections -o "$tmp/libfixture.so" "$tmp/shared.o"
"$(dirname -- "$llc")/llvm-readelf" -h -l -d -r --dyn-syms "$tmp/libfixture.so" > "$tmp/shared.elfinfo"
grep -Eq 'Type:.*DYN' "$tmp/shared.elfinfo"
grep -Eq 'DYNAMIC ' "$tmp/shared.elfinfo"
grep -Eq 'SONAME.*libfixture\.so' "$tmp/shared.elfinfo"
grep -Eq 'TEXTREL' "$tmp/shared.elfinfo"
grep -Eq 'FUNC.* address$' "$tmp/shared.elfinfo"
grep -Eq 'OBJECT.* counter$' "$tmp/shared.elfinfo"
grep -Eq 'UND library_hook$' "$tmp/shared.elfinfo"
if grep -q 'private_function' "$tmp/shared.elfinfo"; then
    echo "hidden function escaped into the dynamic symbol table" >&2
    exit 1
fi
if "$tools/dcpu32-ld" -shared -z text -o "$tmp/rejected.so" "$tmp/shared.o" >"$tmp/stdout" 2>"$tmp/status"; then
    echo "expected -z text to reject a relocation in an RX segment" >&2
    exit 1
fi
grep -q 'read-only dynamic relocations are forbidden' "$tmp/status"
echo "DCPU32 shared object exports, imports and RELA tables passed LLVM inspection."
