"""Edit archives in the guest and verify an ELF symbol index on the host."""
from io import BytesIO
from pathlib import Path
from shutil import which
from struct import pack, unpack_from
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = b"""set -e
mkdir /tmp/out
cd /tmp/out
ar -rc a.a /first /long-name-for-an-archive-member /second
ar -t a.a
ar -mb first a.a second
ar -ra first a.a /extra
ar -t a.a
ar -ru a.a /old/first
ar -p a.a /not-a-directory/first
ar -d a.a /removed/second
ar -q a.a /first
ar -t a.a
ar -v -x a.a first
cmp first /first
printf 'retained\n' >first
if ar -xC a.a first; then exit 90; fi
cmp first /retained
ar -xC a.a extra
cmp extra /extra
if ar -r a.a /missing-file; then exit 91; fi
ar -t a.a
if ar -x /unsafe.a; then exit 92; fi
ar -t /bsd.a
ar -p /bsd.a
ar -r -c lib.a /long-object-file-name.o
ar -ts lib.a
ar -r lib.a /old/interrupted.o
make -s -f /interrupt.mk 'lib.a(interrupted.o)' &
runner=$!
while ! test -f /tmp/archive-ready; do :; done
kill -s TERM "$runner"
if wait "$runner"; then exit 93; else test "$?" -eq 2; fi
ar -t lib.a
ar -rc damaged.a /old/interrupted.o
make -s -f /interrupt.mk 'damaged.a(interrupted.o)' &
runner=$!
while ! test -f /tmp/damaged-ready; do :; done
kill -s TERM "$runner"
if wait "$runner"; then exit 94; else test "$?" -eq 2; fi
cmp damaged.a /damaged-bytes
printf 'ARCHIVE_START\\n'
cat lib.a
printf 'ARCHIVE_END\\n'
printf 'ar passed\\n'
"""
before = b"""$ sh /checks
first
long-name-for-an-archive-member
second
second
first
extra
long-name-for-an-archive-member
one
first
extra
long-name-for-an-archive-member
first
x - first
ar: first: cannot extract member
ar: /missing-file: cannot read member file
first
extra
long-name-for-an-archive-member
first
ar: /unsafe.a: invalid regular ar archive
bsd-long-file-name
bsd bytes
long-object-file-name.o
make: lib.a(interrupted.o): removed incomplete target after interruption
long-object-file-name.o
make: damaged.a(interrupted.o): invalid archive for interrupted target
"""
after = b"""ar passed
$ exit
console: stopped
"""


def archive_member(name, body):
    header = f"{name:<16}{0:<12}{0:<6}{0:<6}{644:<8}{len(body):<10}`\n".encode()
    return header + body + (b"\n" if len(body) % 2 else b"")


def relocatable():
    """Produce ELF32 with one defined global, a local, and an undefined symbol."""
    text = b"\xb8\x2a\0\0\0\xc3"  # i386 mov eax, 42; ret
    names = b"\0local\0answer\0unresolved\0"
    section_names = b"\0.text\0.strtab\0.symtab\0.shstrtab\0"
    symbols = bytes(16) + b"".join(
        pack("<IIIBBH", name, 0, len(text), info, 0, section)
        for name, info, section in [(1, 2, 1), (7, 0x12, 1), (14, 0x10, 0)]
    )
    text_pos = 52
    names_pos = text_pos + len(text)
    sym_pos = (names_pos + len(names) + 3) & ~3
    shstr_pos = sym_pos + len(symbols)
    sh_pos = (shstr_pos + len(section_names) + 3) & ~3
    ident = b"\x7fELF\1\1\1" + bytes(9)
    header = ident + pack("<HHIIIIIHHHHHH", 1, 3, 1, 0, 0, sh_pos, 0, 52, 0, 0, 40, 5, 4)
    sections = bytes(40) + b"".join(
        pack("<10I", name, kind, flags, 0, offset, size, link, info, align, entry_size)
        for name, kind, flags, offset, size, link, info, align, entry_size in [
            (1, 1, 6, text_pos, len(text), 0, 0, 1, 0),
            (7, 3, 0, names_pos, len(names), 0, 0, 1, 0),
            (15, 2, 0, sym_pos, len(symbols), 2, 2, 4, 16),
            (23, 3, 0, shstr_pos, len(section_names), 0, 0, 1, 0),
        ]
    )
    return (header + text + names).ljust(sym_pos, b"\0") + (
        symbols + section_names
    ).ljust(sh_pos - sym_pos, b"\0") + sections


object_data = relocatable()
interrupted_object = object_data.replace(b"\0answer\0", b"\0broken\0")
fixtures = {
    "checks": script,
    "first": b"one\n",
    "old/first": b"old version\n",
    "retained": b"retained\n",
    "second": b"two\n",
    "extra": b"three\n",
    "long-name-for-an-archive-member": b"long file\n",
    "long-object-file-name.o": object_data,
    "old/interrupted.o": interrupted_object,
    "interrupted.o": interrupted_object,
    "damaged-bytes": b"broken archive\n",
    "interrupt.mk": b""".POSIX:
lib.a(interrupted.o): /interrupted.o
	@/bin/ar -r $@ $<; : > /tmp/archive-ready; while test -f /tmp/archive-ready; do :; done
damaged.a(interrupted.o): /interrupted.o
	@/bin/cat /damaged-bytes > $@; : > /tmp/damaged-ready; while test -f /tmp/damaged-ready; do :; done
""",
    "unsafe.a": b"!<arch>\n" + archive_member("#1/9", b"../escape" + b"bad"),
    "bsd.a": b"!<arch>\n" + archive_member("#1/18", b"bsd-long-file-name" + b"bsd bytes\n"),
}


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    entry.mtime = 20 if name in ("first", "interrupted.o") else 0
    archive.addfile(entry, BytesIO(data))


def inspect(data, path):
    assert data.startswith(b"!<arch>\n/ ")
    symbol_count, target = unpack_from(">2I", data, 68)
    assert symbol_count == 1
    assert data[76:83] == b"answer\0"
    assert data[target:target + 16].strip() == b"/0"
    assert data[target + 60:] == object_data
    long_table = 68 + int(data[56:66])
    assert data[long_table:long_table + 16].strip() == b"//"
    assert data[long_table + 60:target].startswith(b"long-object-file-name.o/\n")
    nm = which("nm")
    if nm and b"GNU" in subprocess.run([nm, "--version"], capture_output=True).stdout:
        path.write_bytes(data)
        result = subprocess.run([nm, "--print-armap", path], check=True, capture_output=True)
        assert b"answer in long-object-file-name.o" in result.stdout, result.stdout
        linker = which("ld")
        if linker and b"elf_i386" in subprocess.run([linker, "-V"], capture_output=True).stdout:
            executable = path.with_suffix(".elf")
            subprocess.run(
                [linker, "-m", "elf_i386", "-u", "answer", "-e", "answer", "-o", executable, path],
                check=True, capture_output=True,
            )
            table = subprocess.run([nm, executable], check=True, capture_output=True)
            assert b" T answer\n" in table.stdout, table.stdout


with TemporaryDirectory() as directory:
    work = Path(directory)
    volume = work / "ar.ustar"
    events = work / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        entry = tarfile.TarInfo("old")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "ar", "make", "mkdir", "cmp", "cat", "printf"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name, data in fixtures.items():
            add(archive, name, data)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout)
        start, separator, rest = result.stdout.partition(b"ARCHIVE_START\n")
        assert separator and start == before, (image, start, before)
        data, separator, end = rest.partition(b"ARCHIVE_END\n")
        assert separator and end == after, (image, end, after)
        inspect(data, work / "guest.a")

print("POSIX ar operations, interrupted make archive targets and GNU ELF symbol indexing passed in both guest profiles")
