"""Generate private data for the local debug build, never for distribution."""
import os
from pathlib import Path
import secrets
import sys

root = Path(sys.argv[1])
root.mkdir(parents=True, exist_ok=True)
os.umask(0o077)
key = root / "monitor.key"
if not key.exists():
    with key.open("xb") as f:
        f.write(secrets.token_bytes(32))
if key.is_symlink() or key.stat().st_mode & 0o077 or key.stat().st_size != 32:
    raise SystemExit("Expected private 32-byte monitor.key")
if sys.argv[2:] != ["--key-only"]:
    (root / "build.id").write_bytes(secrets.token_bytes(8))
