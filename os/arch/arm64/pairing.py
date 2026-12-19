"""Generate private data for the local debug build, never for distribution."""
import os
from pathlib import Path
import secrets
import sys

root = Path(sys.argv[1])
root.mkdir(parents=True, exist_ok=True)
os.umask(0o077)
key = root / "monitor.key"
check_image = sys.argv[2:] == ["--check-image"]
if not key.exists() and not check_image:
    with key.open("xb") as f:
        f.write(secrets.token_bytes(32))
if key.is_symlink() or key.stat().st_mode & 0o077 or key.stat().st_size != 32:
    raise SystemExit("Expected private 32-byte monitor.key")
if check_image:
    # The flat tablet image starts at 0x40080000. Only service data may
    # contain the key, even if the optimizer duplicates a constant.
    image = (root / "tablet/Image").read_bytes()
    offset = 0x40904000 - 0x40080000
    secret = key.read_bytes()
    if image[offset:offset + 32] != secret or image.count(secret) != 1:
        raise SystemExit("Expected one pairing key in service data")
elif sys.argv[2:] != ["--key-only"]:
    (root / "build.id").write_bytes(secrets.token_bytes(8))
