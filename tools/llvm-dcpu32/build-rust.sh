#!/bin/sh
# Make a standalone crate root available through the native Cargo build driver.
set -eu
if [ "$#" != 2 ]; then
    echo "usage: $0 CRATE_ROOT.rs OUTPUT.elf" >&2
    exit 2
fi
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH='' cd -- "$here/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
python3 - "$1" "$root/guest/sdk" "$tmp/Cargo.toml" <<'PY'
from pathlib import Path
import json
import sys
source, sdk, manifest = map(Path, sys.argv[1:])
def quote(path):
    return json.dumps(str(path.resolve(strict=True)), ensure_ascii=False)
manifest.write_text(f'''[workspace]
[package]
name = "app"
version = "0.1.0"
edition = "2021"
[[bin]]
name = "app"
path = {quote(source)}
[dependencies]
dcpu32-guest = {{path = {quote(sdk)}}}
''')
PY
DCPU32_GUEST_CARGO="${DCPU32_GUEST_CARGO:-$root/tools/rustc-dcpu32/guest-build.py}" \
    "${DCPU32_RUST:-$root/target/release/dcpu32-rust}" build --manifest-path "$tmp/Cargo.toml" \
    --bin app --output "$2" --target-dir "$tmp/target"
