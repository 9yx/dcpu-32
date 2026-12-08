"""Verify POSIX uniq through both DCPU-32 boot profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)
cases = [
    (b"uniq /groups", b"a\nb\na\n\nc\n", 0),
    (b"uniq -c /groups -", b"2 a\n1 b\n1 a\n2 \n2 c\n", 0),
    (b"uniq -d /groups", b"a\n\nc\n", 0),
    (b"uniq -u /groups", b"b\na\n", 0),
    (b"uniq -cf1 -s2 /keys", b"2    id ax\n2 two   ay\n2 lone\n", 0),
    (b"uniq -f 1 /blanks", b"a x\nb  x\n", 0),
    (b"LC_CTYPE=C.UTF-8 uniq -c -s 1 /utf8-keys", "2 éZ\n1 xY\n".encode(), 0),
    (b"LC_ALL=C LC_CTYPE=C.UTF-8 uniq -c -s 1 /utf8-keys", "1 éZ\n1 жZ\n1 xY\n".encode(), 0),
    (b"LC_CTYPE=C.UTF-8 uniq -c -f 1 /utf8-blanks", "1 id\u2003same\n2 other\u2003different\n".encode(), 0),
    (b"LC_CTYPE=C.UTF-8 uniq -c -f 1 -s 2 /utf8-fields", "2 alpha\u2003éZ\n1 gamma\u2003éY\n".encode(), 0),
    (b"LC_ALL=ru_RU.CP1251 uniq -c -s 1 /cp1251-keys", b"2 \xc0Z\n1 xY\n", 0),
    (b"printf 'p\\np\\nq\\n' | uniq -d -", b"p\n", 0),
    (b"uniq /long | wc -c", b"10004\n", 0),
    (b"uniq /empty | wc -c", b"0\n", 0),
    (b"printf 'old contents long enough\\n' >/tmp/out", b"", 0),
    (b"uniq -u /groups /tmp/out", b"", 0),
    (b"cat /tmp/out", b"b\na\n", 0),
    (b"ln /tmp/out /tmp/alias", b"", 0),
    (b"uniq /tmp/out /tmp/alias", b"uniq: /tmp/alias: cannot process file\n", 1),
    (b"uniq /missing /tmp/out", b"uniq: /missing: cannot process file\n", 1),
    (b"cat /tmp/out", b"b\na\n", 0),
    (b"uniq -f -1 /groups", b"uniq: usage: uniq [-c|-d|-u] [-f fields] [-s chars] [input [output]]\n", 1),
    (b"uniq -c /groups >&-", b"uniq: /groups: cannot process file\n", 1),
]


def add(archive, name, contents, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size = len(contents)
    entry.mode = mode
    archive.addfile(entry, BytesIO(contents))


with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "uniq.ustar"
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
        for name in ("uniq", "cat", "printf", "wc", "ln"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        for name, contents in (
            ("groups", b"a\na\nb\na\n\n\nc\nc"),
            ("keys", b"   id ax\nx\tbx\ntwo   ay\nthree\t  ay\nlone\n\n"),
            ("blanks", b"a x\nb  x\nc  x\n"),
            ("utf8-keys", "éZ\nжZ\nxY\n".encode()),
            ("utf8-blanks", "id\u2003same\nother\u2003different\nthird\u2003different\n".encode()),
            ("utf8-fields", "alpha\u2003éZ\nbeta\u2003жZ\ngamma\u2003éY\n".encode()),
            ("cp1251-keys", b"\xc0Z\n\xc1Z\nxY\n"),
            ("long", (b"x" * 10_001 + b"\n") * 2 + b"y\n"),
            ("empty", b""),
            ("checks", script),
        ):
            add(archive, name, contents)

    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in (direct, ninep):
        result = run([emulator, "run", image, "180000000", "--ram-mib", "32",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("uniq preserves adjacent groups, files and pipes in both boot profiles")
