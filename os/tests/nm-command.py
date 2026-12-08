"""Check POSIX nm against objects, an executable, and a guest-built library."""
from io import BytesIO
from pathlib import Path
from struct import pack
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = b"""set -e
nm -P /long-object-file-name.o
nm -P -v -t d /long-object-file-name.o
nm -APg -t o /long-object-file-name.o
nm -Pu /long-object-file-name.o
nm -Pe /long-object-file-name.o
nm -Pf /long-object-file-name.o
nm -P /program /stripped 2>/tmp/diagnostics
cat /tmp/diagnostics
nm -P /stripped-dynamic
nm -Pu /bin/sh >/tmp/native-symbols 2>/tmp/native-errors
ar -rc /tmp/lib.a /long-object-file-name.o
nm -Pu /tmp/lib.a
nm -APg /tmp/lib.a
if nm -P /broken /stripped; then exit 90; fi
printf 'nm passed\\n'
"""
expected = b"""$ sh /checks
absolute A 10 0
answer T 2a 6
counter B 4 4
data_item D 8 4
helper t 3 2
missing U 0 0
missing U 0 0
helper t 3 2
counter B 4 4
data_item D 8 4
absolute A 16 0
answer T 42 6
/long-object-file-name.o: absolute A 20 0
/long-object-file-name.o: answer T 52 6
/long-object-file-name.o: counter B 4 4
/long-object-file-name.o: data_item D 10 4
/long-object-file-name.o: missing U 0 0
missing U 0 0
absolute A 10 0
answer T 2a 6
counter B 4 4
data_item D 8 4
helper t 3 2
missing U 0 0
.text t 0 0
absolute A 10 0
answer T 2a 6
counter B 4 4
data_item D 8 4
example.c a 0 0
helper t 3 2
missing U 0 0
/program:
absolute A 10 0
answer T 2a 6
counter B 4 4
data_item D 8 4
helper t 3 2
missing U 0 0
nm: /stripped: no symbols
absolute A 10 0
answer T 2a 6
counter B 4 4
data_item D 8 4
helper t 3 2
missing U 0 0
/tmp/lib.a[long-object-file-name.o]:
missing U 0 0
/tmp/lib.a[long-object-file-name.o]: absolute A 10 0
/tmp/lib.a[long-object-file-name.o]: answer T 2a 6
/tmp/lib.a[long-object-file-name.o]: counter B 4 4
/tmp/lib.a[long-object-file-name.o]: data_item D 8 4
/tmp/lib.a[long-object-file-name.o]: missing U 0 0
nm: /broken: invalid ELF32 symbol table
nm: /stripped: no symbols
nm passed
$ exit
console: stopped
"""


def elf32(kind, *, stripped=False, dynamic=False, bad_symbol=False):
    """Build a bounded ELF32 fixture with distinct bindings, values and sections."""
    names = bytearray(b"\0")
    symbols = bytearray(16)
    rows = [
        (b"example.c", 0, 0, 4, 0xfff1),
        (b"", 0, 0, 3, 1),
        (b"helper", 3, 2, 2, 1),
        (b"answer", 42, 6, 0x12, 1),
        (b"missing", 0, 0, 0x10, 0),
        (b"absolute", 16, 0, 0x10, 0xfff1),
        (b"counter", 4, 4, 0x11, 3),
        (b"data_item", 8, 4, 0x11, 2),
    ]
    for name, value, size, info, section in rows:
        offset = len(names) if name else 0
        if name:
            names.extend(name + b"\0")
        if bad_symbol and name == b"data_item":
            offset = 0xff000000
        symbols.extend(pack("<IIIBBH", offset, value, size, info, 0, section))
    ident = b"\x7fELF\1\1\1" + bytes(9)
    if stripped:
        return ident + pack("<HHIIIIIHHHHHH", kind, 0, 1, 0, 0, 0, 0, 52, 0, 0, 0, 0, 0)

    sections = [
        (b".text", 1, 6, 0, 0, 0, bytes(48)),
        (b".data", 1, 3, 0, 0, 0, bytes(12)),
        (b".bss", 8, 3, 0, 0, 0, bytes(8)),
        (b".strtab", 3, 0, 0, 0, 0, names),
        (b".dynsym" if dynamic else b".symtab", 11 if dynamic else 2, 0, 4, 4, 16, symbols),
    ]
    section_names = bytearray(b"\0")
    for section_name, *_ in [*sections, (b".shstrtab",)]:
        section_names.extend(section_name + b"\0")
    sections.append((b".shstrtab", 3, 0, 0, 0, 0, section_names))
    data = bytearray(52)
    table = bytearray(40)
    for name, section_kind, flags, link, info, stride, contents in sections:
        table.extend(pack(
            "<10I", section_names.index(name + b"\0"), section_kind, flags, 0,
            len(data), len(contents), link, info, 1, stride,
        ))
        if section_kind != 8:
            data.extend(contents)
    data[:52] = ident + pack(
        "<HHIIIIIHHHHHH", kind, 0, 1, 0, 0, len(data), 0, 52, 0, 0, 40, 7, 6,
    )
    return data + table


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    work = Path(directory)
    volume = work / "nm.ustar"
    events = work / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "ar", "nm", "printf", "cat"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        add(archive, "checks", script)
        add(archive, "long-object-file-name.o", elf32(1))
        add(archive, "program", elf32(2))
        add(archive, "stripped", elf32(2, stripped=True))
        add(archive, "stripped-dynamic", elf32(3, dynamic=True))
        add(archive, "broken", elf32(1, bad_symbol=True))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout)
        assert result.stdout == expected, (image, result.stdout, expected)

print("POSIX nm checked ELF32 files and guest-built archives in both profiles")
