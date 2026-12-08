"""Verify guest strip preserves the loading and link-editing contracts."""
from io import BytesIO
from pathlib import Path
from shutil import which
from struct import pack, pack_into, unpack_from
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = b"""set -e
cp /original /tmp/program
/tmp/program 'before\\n'
nm -AP /tmp/program
strip /tmp/program
/tmp/program 'after\\n'
nm -AP /tmp/program
cp /tmp/program /tmp/once
strip /tmp/program
cmp /tmp/once /tmp/program
cp /sample.o /tmp/sample.o
ar -rc /tmp/library.a /sample.o
strip /tmp/sample.o /tmp/library.a
nm -APg /tmp/sample.o /tmp/library.a
ar -p /tmp/library.a sample.o >/tmp/from-archive
cmp /tmp/sample.o /tmp/from-archive
cp /broken /tmp/broken
if strip /tmp/broken; then exit 90; fi
cmp /broken /tmp/broken
printf 'PROGRAM_START\\n'
cat /tmp/program
printf 'OBJECT_START\\n'
cat /tmp/sample.o
printf 'ARCHIVE_START\\n'
cat /tmp/library.a
printf 'CHECK_END\\n'
printf 'strip passed\\n'
"""
before = b"""$ sh /checks
before
/tmp/program: debug_marker A 2a 0
after
nm: /tmp/program: no symbols
/tmp/sample.o: answer T 0 6
/tmp/sample.o: constant A 2a 0
/tmp/sample.o: required_debug N 0 4
/tmp/library.a[sample.o]: answer T 0 6
/tmp/library.a[sample.o]: constant A 2a 0
/tmp/library.a[sample.o]: required_debug N 0 4
strip: /tmp/broken: unsupported ELF input
"""
after = b"""strip passed
$ exit
console: stopped
"""
debug = b"debug bytes to discard" * 100


def add_sections(data, sections):
    """Append sections to an ELF32 header without altering the loadable payload."""
    data = bytearray(data)
    names = bytearray(b"\0")
    for section_name, *_ in [*sections, (b".shstrtab",)]:
        names.extend(section_name + b"\0")
    sections = [*sections, (b".shstrtab", 3, 0, 0, 0, 0, names)]
    table = bytearray(40)
    for name, kind, flags, link, info, stride, contents in sections:
        if len(data) % 4:
            data.extend(bytes(4 - len(data) % 4))
        table.extend(pack(
            "<10I", names.index(name + b"\0"), kind, flags, 0, len(data),
            len(contents), link, info, 4, stride,
        ))
        data.extend(contents)
    pack_into("<I", data, 32, len(data))
    pack_into("<HHH", data, 46, 40, len(sections) + 1, len(sections))
    return bytes(data + table)


def executable(path):
    names = b"\0debug_marker\0"
    symbols = bytes(16) + pack("<IIIBBH", 1, 42, 0, 0x10, 0, 0xfff1)
    return add_sections(path.read_bytes(), [
        (b".debug_info", 1, 0, 0, 0, 0, debug),
        (b".strtab", 3, 0, 0, 0, 0, names),
        (b".symtab", 2, 0, 2, 1, 16, symbols),
    ])


def object_file():
    ident = b"\x7fELF\1\1\1" + bytes(9)
    header = ident + pack("<HHIIIIIHHHHHH", 1, 3, 1, 0, 0, 0, 0, 52, 0, 0, 0, 0, 0)
    names = b"\0debug_only\0answer\0constant\0required_debug\0"
    symbols = bytes(16) + b"".join(
        pack("<IIIBBH", name, value, size, info, 0, section)
        for name, value, size, info, section in [
            (1, 0, 0, 0, 2),
            (12, 0, 6, 0x12, 1),
            (19, 42, 0, 0x10, 0xfff1),
            (28, 0, 4, 0x11, 7),
        ]
    )
    return add_sections(header, [
        (b".text", 1, 6, 0, 0, 0, b"\xb8\0\0\0\0\xc3"),
        (b".debug_info", 1, 0, 0, 0, 0, debug),
        (b".strtab", 3, 0, 0, 0, 0, names),
        (b".symtab", 2, 0, 3, 2, 16, symbols),
        (b".rel.text", 9, 0x40, 4, 1, 8, pack("<II", 1, (3 << 8) | 1)),
        (b".rel.debug_info", 9, 0x40, 4, 2, 8, pack("<II", 0, (1 << 8) | 1)),
        (b".debug_vendor", 1, 0, 0, 0, 0, b"keep"),
    ])


def verify_link(work, stripped, library):
    object_path = work / "stripped.o"
    library_path = work / "libstrip.a"
    object_path.write_bytes(stripped)
    library_path.write_bytes(library)
    ld = which("ld")
    if ld and b"elf_i386" in subprocess.run([ld, "-V"], capture_output=True).stdout:
        for path in (object_path, library_path):
            output = work / "answer.elf"
            subprocess.run(
                [ld, "-m", "elf_i386", "-u", "answer", "-e", "answer", "-o", output, path],
                check=True, capture_output=True,
            )
            assert b"\xb8\x2a\0\0\0\xc3" in output.read_bytes()


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    work = Path(directory)
    volume = work / "strip.ustar"
    events = work / "uart.events"
    original = executable(Path(binaries) / "printf")
    object_bytes = object_file()
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "ar", "nm", "strip", "cp", "cmp", "cat", "printf"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        add(archive, "checks", script)
        add(archive, "original", original, 0o755)
        add(archive, "sample.o", object_bytes)
        add(archive, "broken", b"not ELF")
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr)
        start, separator, data = result.stdout.partition(b"PROGRAM_START\n")
        assert separator and start == before, (image, start[:2000], before)
        program, separator, data = data.partition(b"OBJECT_START\n")
        assert separator and debug not in program and b"debug_marker" not in program
        new = bytearray(program)
        pack_into("<I", new, 32, unpack_from("<I", original, 32)[0])
        phoff, phstride, phnum = unpack_from("<I10xHH", original, 28)
        for index in range(phnum):
            _, start, _, _, size = unpack_from("<5I", original, phoff + index * phstride)
            assert new[start:start + size] == original[start:start + size]
        assert len(program) < len(original)
        stripped, separator, data = data.partition(b"ARCHIVE_START\n")
        assert separator and len(stripped) < len(object_bytes) and debug not in stripped
        library, separator, end = data.partition(b"CHECK_END\n")
        assert separator and end == after, (image, end)
        verify_link(work, stripped, library)

print("POSIX strip preserved guest execution and ELF32 relocation in both profiles")
