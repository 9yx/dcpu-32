#!/bin/sh
# Build a freestanding Rust crate root and the project's guest SDK into DCPU32-ELF1.
set -eu
if [ "$#" != 2 ]; then
    echo "usage: $0 CRATE_ROOT.rs OUTPUT.elf" >&2
    exit 2
fi
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH='' cd -- "$here/../.." && pwd)
config=${LLVM_CONFIG:-llvm-config}
if [ "$("$config" --version)" != 23.1.6 ]; then
    echo "LLVM 23.1.6 is required" >&2
    exit 1
fi
bin=$("$config" --bindir)
plugin=${DCPU32_PLUGIN:-"$root/target/llvm-dcpu32/libDCPU32.so"}
linker=${DCPU32_RUST:-"$root/target/release/dcpu32-rust"}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
compile_rust() {
    "${RUSTC:-rustc}" --edition 2021 --target riscv32im-unknown-none-elf \
        -C opt-level=2 -C panic=abort -C relocation-model=static -C codegen-units=1 "$@"
}
compile_rust --crate-name dcpu32_guest --crate-type rlib --cfg 'feature="native-llvm"' \
    --emit="llvm-ir=$tmp/sdk.ll,link=$tmp/libdcpu32_guest.rlib" "$root/guest/sdk/src/lib.rs"
compile_rust --crate-name app --crate-type bin --emit=llvm-ir \
    --extern "dcpu32_guest=$tmp/libdcpu32_guest.rlib" "$1" -o "$tmp/app.ll"
"$bin/llvm-link" "$tmp/app.ll" "$tmp/sdk.ll" -o "$tmp/all.bc"
# rustc distributes core as an rlib with per-codegen-unit LLVM bitcode.
# Import definitions reachable from this process before lowering to DCPU32.
sysroot=$("${RUSTC:-rustc}" --print target-libdir --target riscv32im-unknown-none-elf)
mkdir "$tmp/core"
for archive in "$sysroot"/libcore-*.rlib; do
    "$bin/llvm-ar" t "$archive" > "$tmp/members"
    while IFS= read -r member; do
        case "$member" in
            *.o)
                "$bin/llvm-ar" p "$archive" "$member" > "$tmp/core.o"
                "$bin/llvm-objcopy" --dump-section ".llvmbc=$tmp/core/${member##*/}.bc" "$tmp/core.o"
                ;;
        esac
    done < "$tmp/members"
done
"$bin/llvm-link" --only-needed "$tmp/all.bc" "$tmp/core/"*.bc -o "$tmp/with-core.bc"
"$bin/opt" -passes=internalize,globaldce -internalize-public-api-list=_start "$tmp/with-core.bc" -o "$tmp/guest.bc"
"$bin/llc" -load "$plugin" -march=dcpu32 -mtriple=dcpu32-unknown-none-elf -mcpu=generic \
    -O2 -verify-machineinstrs -filetype=obj "$tmp/guest.bc" -o "$tmp/app.o"
LD_PRELOAD="$plugin${LD_PRELOAD:+:$LD_PRELOAD}" "$bin/llvm-mc" -arch=dcpu32 \
    -triple=dcpu32-unknown-none-elf -filetype=obj "$here/runtime.s" -o "$tmp/runtime.o"
"$linker" link "$2" "$tmp/app.o" "$tmp/runtime.o"
