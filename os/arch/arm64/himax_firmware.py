"""Extract the two private TB128FU zero-flash payloads from the local boot copy."""
import hashlib
from pathlib import Path
import sys
import zlib

DIGESTS = (
    "a01412b250205099a372135f244a52252a0843e8293346ece672832acf0a4299",
    "b9868f9ab35607e21ea09a40cecb0e45c1ddc6c9ccbb609d729ffe30ec7aab6a",
)


def extract(boot):
    if not boot.startswith(b"ANDROID!"):
        raise ValueError("Expected a TB128FU boot image")
    kernel = zlib.decompress(boot[4096:], 31)
    start = kernel.index(b"HX83102-P") - 0x3d0
    data = kernel[start:start+0x40000]
    for i, wanted in enumerate(DIGESTS):
        if hashlib.sha256(data[i*0x20000:(i+1)*0x20000]).hexdigest() != wanted:
            raise ValueError("Unknown Himax firmware, refusing to bundle")
    return data


if __name__ == "__main__":
    source = Path(__file__).resolve().parents[3] / "local-hardware/ZUI-15-reference/zui-boot.img"
    # The public QEMU build has no private firmware.
    Path(sys.argv[1], "himax.bin").write_bytes(extract(source.read_bytes()) if source.exists() else b"")
