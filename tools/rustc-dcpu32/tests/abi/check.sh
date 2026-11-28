#!/bin/sh
# Run both directions of the Rust/DCPU32 extern "C" ABI.
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH='' cd -- "$here/../../../.." && pwd)
rustc=${RUSTC:-rustc}
tools=${DCPU32_TOOLS:-"$root/target/release"}
llvm_bin=$("${LLVM_CONFIG:-llvm-config}" --bindir)
plugin=${DCPU32_LLVM_PLUGIN:-"$root/target/llvm-dcpu32/libDCPU32.so"}
export DCPU32_LLVM_PLUGIN="$plugin"
target=dcpu32-unknown-none-elf
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

LD_PRELOAD="$plugin${LD_PRELOAD:+:$LD_PRELOAD}" "$llvm_bin/llvm-mc" -triple="$target" -arch=dcpu32 -filetype=obj \
    "$here/caller.s" -o "$tmp/caller.o"
"$tools/dcpu32" asm "$root/examples/handler.s" "$tmp/kernel.bin"
printf P > "$tmp/expected"
for opt in 0 2; do
    "$rustc" --edition 2024 --crate-type lib --target "$target" \
        -C opt-level="$opt" -C panic=abort -C debug-assertions=no -C overflow-checks=no -C codegen-units=1 \
        --emit=obj="$tmp/interface.o",llvm-ir="$tmp/interface.ll" "$here/interface.rs"
    grep -E 'define.*@rust_take\(.*sret\(.*byval\(.*i64.*signext' "$tmp/interface.ll" >/dev/null
    "$tools/dcpu32-ld" -o "$tmp/probe.elf" "$tmp/caller.o" "$tmp/interface.o"
    "$tools/dcpu32" run "$tmp/kernel.bin" 20000 --user "$tmp/probe.elf" > "$tmp/out"
    cmp "$tmp/expected" "$tmp/out"
done
printf '%s\n' 'Rust extern C ABI passed at opt-level 0 and 2'
