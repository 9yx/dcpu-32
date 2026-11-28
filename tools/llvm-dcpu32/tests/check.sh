#!/bin/sh
# Assemble and run two independent LLVM modules through DCPU32's native tools.
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH='' cd -- "$here/../../.." && pwd)
llc=${LLC:-"$( "${LLVM_CONFIG:-llvm-config}" --bindir )/llc"}
rustc=${RUSTC:-rustc}
plugin=${DCPU32_LLVM_PLUGIN:-"$root/target/llvm-dcpu32/libDCPU32.so"}
tools=${DCPU32_TOOLS:-"$root/target/release"}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

"$rustc" --target riscv32im-unknown-none-elf --edition 2021 --crate-type lib \
    --emit llvm-ir -C opt-level=2 -C panic=abort "$here/arithmetic.rs" -o "$tmp/rust.ll"
"$tools/dcpu32" asm "$root/examples/handler.s" "$tmp/handler.bin"
printf Y > "$tmp/expected"
for opt in 0 2; do
    for module in rust entry; do
        ir="$tmp/rust.ll"
        if [ "$module" = entry ]; then ir="$here/entry.ll"; fi
        "$llc" -load "$plugin" -march=dcpu32 -mtriple=dcpu32-unknown-none-elf \
            -mcpu=generic -O"$opt" \
            -verify-machineinstrs -filetype=obj "$ir" -o "$tmp/$module.o"
    done
    "$tools/dcpu32-rust" link "$tmp/app.elf" "$tmp/entry.o" "$tmp/rust.o"
    for cache in cached uncached; do
        set --
        if [ "$cache" = uncached ]; then set -- --no-cache; fi
        "$tools/dcpu32" run "$tmp/handler.bin" 50000 --user "$tmp/app.elf" "$@" \
            >"$tmp/stdout" 2>"$tmp/status"
        cmp "$tmp/expected" "$tmp/stdout"
        grep -Eq 'Halted .*cause=0x1 ' "$tmp/status"
    done
done
"$here/../build-rust.sh" "$root/guest/hello/src/main.rs" "$tmp/hello.elf"
printf 'hello: RUST\n' > "$tmp/expected"
"$tools/dcpu32" run "$tmp/handler.bin" 100000 --user "$tmp/hello.elf" --arg --upper --arg rust \
    > "$tmp/stdout" 2>"$tmp/status"
cmp "$tmp/expected" "$tmp/stdout"
grep -Eq 'Halted .*cause=0x1 ' "$tmp/status"
echo "LLVM IR and Rust native objects passed; the SDK application printed hello: RUST"
