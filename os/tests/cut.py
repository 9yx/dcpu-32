"""Verify POSIX cut through both DCPU-32 boot profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)
cases = [
    (b"cut -b '6,2,4-7,1' /letters", b"abdefg\n", 0),
    (b"cat /letters | cut -c '8- 3 -2 2' -", b"abchi\n", 0),
    (b"cut -nb2-4 /letters /short", b"bcd\ny\n", 0),
    (b"cut -c 99 /short", b"\n", 0),
    (b"cut -d : -f4,2,2-3 /fields", b":gamma:omega\nplain\nleft:\n\n", 0),
    (b"cut -sd: -f 5 /fields", b"\n\n", 0),
    (b"printf 'a\\tb\\tc\\n' | cut -f 2", b"b\n", 0),
    (b"cut -sf2 -d: /long | wc -c", b"8192\n", 0),
    (b"cut -b 4095-4098 /long", b"x:yy\n\n", 0),
    (b"cut -b 2 /empty", b"", 0),
    (b"cut -b 1 -- /missing /short", b"cut: /missing: cannot read input\nx\n", 1),
    (b"cut -b 0,1 /short", b"cut: 0,1: cannot use selection list\n", 1),
    (b"cut -c 7-2 /short", b"cut: 7-2: cannot use selection list\n", 1),
    (b"cut -c '1,,3' /short", b"cut: 1,,3: cannot use selection list\n", 1),
    (b"cut -b1 /short >&-", b"cut: cannot write stdout\n", 1),
    (b"LC_CTYPE=C.UTF-8 cut -c '4,2-3' /utf8", "é│🙂\n".encode(), 0),
    (b"LC_ALL=C LC_CTYPE=C.UTF-8 cut -c 2 /utf8", b"\xc3\n", 0),
    (b"LC_ALL=C.UTF-8 cut -b 2 /utf8", b"\xc3\n", 0),
    ("LC_ALL=C.UTF-8 cut -b '3\u20031' /letters".encode(), b"ac\n", 0),
    ("LC_ALL=C cut -b '3\u20031' /letters".encode(), "cut: 3\u20031: cannot use selection list\n".encode(), 1),
    (b"LC_ALL=C.UTF-8 cut -b '2,5,9' -n /utf8", b"\n", 0),
    (b"LC_ALL=C.UTF-8 cut -b '10,3,2-3,5,1,7-9' -n /utf8", "aé🙂\n".encode(), 0),
    (b"LC_ALL=C.UTF-8 cut -b 5-6 -n /utf8", "│\n".encode(), 0),
    (b"LC_ALL=C.UTF-8 cut -b 8- -n /utf8", "🙂z\n".encode(), 0),
    ("LC_ALL=C.UTF-8 cut -d '│' -f 1,3-4 /utf8-fields".encode(), "│├│\nplain\n││d\n".encode(), 0),
    ("LC_ALL=C.UTF-8 cut -sd '│' -f 2 /utf8-fields".encode(), b"a\nb\n", 0),
    (b"LC_ALL=ru_RU.CP1251 cut -d '\xa7' -f 1,3 /cp1251-fields", b"\xc0\xa7\xc2\n", 0),
]


def add(archive, name, contents, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size = len(contents)
    entry.mode = mode
    archive.addfile(entry, BytesIO(contents))


with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "cut.ustar"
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
        for name in ("cut", "cat", "printf", "wc"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        for name, contents in (
            ("letters", b"abcdefghi\n"), ("short", b"xy"), ("empty", b""),
            ("fields", b"alpha::gamma:omega\nplain\n:left:\n\n"),
            ("long", b"x" * 4095 + b":" + b"y" * 8191 + b":z\nq\n"),
            ("utf8", "aé│🙂z\n".encode()),
            ("utf8-fields", "│a│├│\nplain\n│b││d\n".encode()),
            ("cp1251-fields", b"\xc0\xa7\xc1\xa7\xc2\n"),
            ("checks", script),
        ):
            add(archive, name, contents)

    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in (direct, ninep):
        result = run([emulator, "run", image, "360000000", "--ram-mib", "32",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("cut selects ranges and fields from files and pipes in both boot profiles")
