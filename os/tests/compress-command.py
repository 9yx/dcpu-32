"""Cross-check guest UNIX .Z and GZIP streams against independent tools."""
from gzip import compress as gzip_encode, decompress as gzip_decode
from io import BytesIO
from pathlib import Path
from random import Random
from shutil import which
from struct import pack
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
from zlib import crc32

emulator, direct, ninep, binaries = sys.argv[1:]
script = b"""set -e
cp /tiny /tmp/tiny
if compress /tmp/tiny; then exit 90; else code=$?; fi
case "$code" in 2) : ;; *) exit 91 ;; esac
cmp /tmp/tiny /tiny
compress -f /tmp/tiny
uncompress /tmp/tiny
cmp /tmp/tiny /tiny
cp /executable /tmp/program
compress -g /tmp/program
uncompress /tmp/program.gz
/tmp/program
cp /bad-gzip /tmp/bad.gz
cp /tiny /tmp/bad
if uncompress -f /tmp/bad.gz; then exit 92; fi
cmp /tmp/bad.gz /bad-gzip
cmp /tmp/bad /tiny
cp /tiny /tmp/existing
cp /tiny /tmp/existing.Z
if compress /tmp/existing </dev/null; then exit 93; fi
if compress /tmp/existing; then exit 96; fi
cmp /tmp/existing /tiny
cmp /tmp/existing.Z /tiny
cp /tiny /tmp/shared
ln /tmp/shared /tmp/shared-link
if compress -f /tmp/shared; then exit 97; fi
cmp /tmp/shared /tmp/shared-link
zcat - /external-Z </external-gzip >/tmp/joined
cmp /tmp/joined /joined
compress -fc -b9 /mixed >/tmp/lzw9
zcat /tmp/lzw9 >/tmp/output
cmp /tmp/output /mixed
if compress -m unknown /tmp/tiny; then exit 94; else code=$?; fi
case "$code" in 3) : ;; *) exit 95 ;; esac
printf 'LZW_START\\n'
compress -g -m lzw -fc -b12 /mixed
printf 'LZW9_START\\n'
cat /tmp/lzw9
printf 'LZW16_START\\n'
compress -fc /mixed
printf 'GZIP_START\\n'
compress -m deflate -c -b9 /mixed
printf 'STREAM_END\\n'
printf 'compression passed\\n'
"""
before = b"""$ sh /checks
run after compression
uncompress: /tmp/bad.gz: invalid compressed data
compress: /tmp/existing: output already exists
/tmp/existing.Z: overwrite? n
compress: /tmp/existing: output was not overwritten
compress: /tmp/shared: input has multiple hard links
compress: unsupported compression algorithm
"""
after = b"""compression passed
$ exit
console: stopped
"""
mixed = b"alphabet sequence\n" * 1000 + Random(41).randbytes(44_000)


def gzip_with_options():
    plain = b"gzip optional fields\n"
    base = gzip_encode(plain, mtime=0)
    header = bytearray(base[:10])
    header[3] = 4 | 8 | 16 | 2
    header.extend(b"\x03\x00XYZarchive\0a comment\0")
    header.extend(pack("<H", crc32(header) & 0xFFFF))
    return bytes(header) + base[10:] + gzip_encode(plain, mtime=0), plain * 2


def lzw_reference():
    executable = which("compress")
    if executable:
        result = subprocess.run(
            [executable, "-fc", "-b12"], input=mixed, capture_output=True, check=True,
        )
        return result.stdout, mixed
    # A short .Z member composed only of literal codes.
    text = b"LZW from the host\n"
    bits = sum(byte << (9 * index) for index, byte in enumerate(text))
    return b"\x1f\x9d\x8c" + bits.to_bytes((9 * len(text) + 7) // 8, "little"), text


gzip_reference, gzip_text = gzip_with_options()
lzw_data, lzw_text = lzw_reference()
bad = bytearray(gzip_encode(b"checksum must fail", mtime=0))
bad[-8] ^= 1
fixtures = {
    "checks": script,
    "tiny": b"1",
    "executable": b"#!/bin/sh\nprintf 'run after compression\\n'\n" + b"# repeated padding\n" * 24,
    "bad-gzip": bad,
    "external-gzip": gzip_reference,
    "external-Z": lzw_data,
    "joined": gzip_text + lzw_text,
    "mixed": mixed,
}


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    work = Path(directory)
    volume = work / "compression.ustar"
    events = work / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "compress", "uncompress", "zcat", "cat", "cmp", "cp", "ln", "printf"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name, data in fixtures.items():
            add(archive, name, data, 0o755 if name == "executable" else 0o644)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nn\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "850000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=90,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout[:2000])
        start, separator, data = result.stdout.partition(b"LZW_START\n")
        assert separator and start == before, (image, start[:2000], before)
        lzw, separator, data = data.partition(b"LZW9_START\n")
        assert separator and lzw[:3] == b"\x1f\x9d\x8c"
        lzw9, separator, data = data.partition(b"LZW16_START\n")
        assert separator and lzw9[:3] == b"\x1f\x9d\x89", (image, len(lzw9), lzw9[:100], lzw9[-150:], separator)
        lzw16, separator, data = data.partition(b"GZIP_START\n")
        assert separator and lzw16[:3] == b"\x1f\x9d\x90", (image, len(lzw16), lzw16[:100], separator)
        gzipped, separator, end = data.partition(b"STREAM_END\n")
        assert separator and end == after, (image, end)
        assert gzip_decode(gzipped) == mixed
        if gzip := which("gzip"):
            for encoded in (lzw, lzw9, lzw16):
                decoded = subprocess.run([gzip, "-dc"], input=encoded, capture_output=True, check=True)
                assert decoded.stdout == mixed

print("POSIX compression passed .Z and GZIP interoperability and file safety checks in both guest profiles")
