"""Verify byte comparison through both DCPU-32 boot profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)
prefix = b"abc\n" + b"x" * 4092
left = prefix + b"\x00\xff\n"
right = prefix + b"\x01\x07\n"
cases = [
    (b"cmp -- /left /left", b"", 0),
    (b"cmp /left /right", b"/left /right differ: char 4097, line 2\n", 1),
    (b"cmp -l /left /right", b"4097 0 1\n4098 377 7\n", 1),
    (b"cmp -l /left /short", b"4097 0 1\ncmp: EOF on /short\n", 1),
    (b"cmp /prefix /left", b"cmp: EOF on /prefix\n", 1),
    (b"cmp -s /left /right", b"", 1),
    (b"cmp -s /left /prefix", b"", 1),
    (b"cmp -s /empty /empty", b"", 0),
    (b"cmp -s /left /missing", b"", 2),
    (b"cmp /missing /left", b"cmp: cannot compare inputs\n", 2),
    (b"(printf 'abc\\n'; cat /rest) | cmp - /left", b"", 0),
    (b"cat /right | cmp /left -", b"/left - differ: char 4097, line 2\n", 1),
    (b"(cmp /cmp-base -; cat) </cmp-offset",
     b"/cmp-base - differ: char 2, line 1\ntail\n", 0),
    (b"""(cmp -s - /cmp-base; printf 'cmp:%s\\n' "$?"; cat) </cmp-offset""",
     b"cmp:1\ntail\n", 0),
    (b"(cmp /cmp-prefix -; cat) </cmp-offset", b"cmp: EOF on /cmp-prefix\ntail\n", 0),
    (b"cmp /left - <&-", b"cmp: cannot compare inputs\n", 2),
    (b"cmp -s /empty - <&-", b"", 2),
    (b"cmp - /left <&-", b"cmp: cannot compare inputs\n", 2),
    (b"cmp /left /left <&-", b"", 0),
    (b"cmp -ls /left /right", b"cmp: usage: cmp [-l|-s] file1 file2\n", 2),
    (b"cmp /left /right >&-", b"cmp: cannot compare inputs\n", 2),
]


def add(archive, name, contents, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size = len(contents)
    entry.mode = mode
    archive.addfile(entry, BytesIO(contents))


with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "cmp.ustar"
    events = directory / "uart.events"
    script = b"".join(command + b"\nprintf 'status:%s\\n' \"$?\"\n"
                      for command, _, _ in cases)
    expected = b"$ . /checks\n" + b"".join(
        contents + f"status:{status}\n".encode() for _, contents, status in cases
    ) + b"$ exit 0\nconsole: stopped\n"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        for name in ("cmp", "cat", "printf"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        for name, contents in (("left", left), ("right", right), ("short", right[:4097]),
                               ("prefix", prefix), ("rest", left[4:]), ("empty", b""),
                               ("cmp-base", b"abother\n"), ("cmp-offset", b"aBtail\n"),
                               ("cmp-prefix", b"aB"), ("checks", script)):
            add(archive, name, contents)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in (direct, ninep):
        result = run([emulator, "run", image, "300000000", "--ram-mib", "32",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("cmp handles short reads, byte and line numbering, EOF and errors in both profiles")
