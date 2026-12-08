"""Exercise guest file metadata and ordered POSIX magic rules."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = b"""set -e
mkfifo /tmp/fifo
ln -s /script /tmp/script-link
ln -s /nonexistent /tmp/dangling
file /bin /bin/sh /tmp/fifo /tmp/script-link /tmp/dangling /missing /empty /ar /tar /cpio /source.c /hello.f /bytes
file -h /tmp/script-link
file -i /tmp/script-link /empty
LC_CTYPE=ru_RU.CP1251 file /cp1251 /cp1251-script /invalid-cp1251
LC_ALL=C.ASCII LC_CTYPE=ru_RU.CP1251 file /cp1251
LC_ALL=C.UTF-8 file /utf8 /utf8-clipped /utf8-truncated
file -m /rules /bytes /ar
file -M /rules /ar /script /offset /signed /unsigned /masks /nomatch
file -d -M /override /ar
file -M /override -d /ar
file -m /alternate -M /override /ar
file -M /override -m /alternate /ar
file -M /lead -m /details /bytes
if file -M /bad /bytes; then exit 90; fi
printf 'file passed\\n'
"""
fixtures = {
    "checks": script,
    "script": b"#!/bin/sh\necho hello\n",
    "empty": b"",
    "ar": b"!<arch>\n",
    "tar": b"\0" * 257 + b"ustar\0" + b"00" + b"\0" * 247,
    "cpio": b"07070100000001",
    "source.c": b"#include <stdio.h>\nint main(void) { return 0; }\n",
    "hello.f": b"      PROGRAM HELLO\n      END\n",
    "cp1251": "Привет\n".encode("cp1251"),
    "cp1251-script": "#!/bin/sh\n# Привет\n".encode("cp1251"),
    "invalid-cp1251": b"invalid \x98\n",
    "utf8": "Привет\n".encode(),
    "utf8-clipped": b"a" * 4095 + "ё\n".encode(),
    "utf8-truncated": b"a" * 4095 + b"\xd1",
    "bytes": b"DCPU\x85\x34\x12",
    "offset": b"\0" * 8192 + b"has space",
    "signed": b"\xffS",
    "unsigned": b"U\xff",
    "masks": b"M\x06",
    "nomatch": b"N",
    "rules": br"""# Check top-level order, continuations, endian, and all operators.
0x7fffffffffffffff byte x outside-file
>0 byte x stray
0 string DCPU image %s
>04 uC&0x80 &0x80 flags=0x%x
>5 uS =0x1234 little=%u
>8 byte x past-end
0 string DCPU shadowed
0x2000 s has\ space offset %s
0 dC <0 signed=%d
>1 s S marker
1 u1 >200 unsigned=%u
>0 s U marker
0 s M masks
>1 u1 ^0x07 missing-bit
>1 u1 &0x06 set-bits
>1 u1 &0x07 impossible
0 s N no-continuation
>1 u1 x past-end
""",
    "override": b"0 string !<arch> custom archive\n",
    "alternate": b"0 string !<arch> alternate archive\n",
    "lead": b"0 s DCPU primary\n",
    "details": b">4 uC x detail=%u\n",
    "bad": b"0 u3 =0 invalid\n",
}
expected = b"""$ sh /checks
/bin: directory
/bin/sh: ELF executable
/tmp/fifo: fifo
/tmp/script-link: shell commands text
/tmp/dangling: symbolic link to /nonexistent
/missing: cannot open
/empty: empty
/ar: ar archive
/tar: tar archive
/cpio: cpio archive
/source.c: c program text
/hello.f: fortran program text
/bytes: data
/tmp/script-link: symbolic link to /script
/tmp/script-link: regular file
/empty: regular file
/cp1251: WINDOWS-1251 text
/cp1251-script: shell commands text
/invalid-cp1251: data
/cp1251: data
/utf8: UTF-8 text
/utf8-clipped: UTF-8 text
/utf8-truncated: data
/bytes: image DCPU flags=0x80 little=4660
/ar: ar archive
/ar: data
/script: data
/offset: offset has space
/signed: signed=-1 marker
/unsigned: unsigned=255 marker
/masks: masks missing-bit set-bits
/nomatch: no-continuation
/ar: ar archive
/ar: custom archive
/ar: alternate archive
/ar: custom archive
/bytes: primary detail=133
file: /bad: line 1: invalid numeric test
file passed
$ exit
console: stopped
"""


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "file.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "file", "mkfifo", "ln", "printf"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name, data in fixtures.items():
            add(archive, name, data)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout)
        assert result.stdout == expected, (image, result.stdout, expected)

print("POSIX file classified guest filesystem objects and applied ordered magic rules in both profiles")
