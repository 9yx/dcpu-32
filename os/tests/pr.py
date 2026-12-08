"""Exercise guest pr through both POSIX shell profiles."""
from io import BytesIO
from pathlib import Path
import os
import pty
from select import select
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
from time import monotonic

emulator, direct, ninep, binaries = sys.argv[1:]
script = r"""pr -t -2 -l2 '-s|' /alpha
printf 'across\n'
pr -at2 -l2 '-s|' /alpha
printf 'merge\n'
pr -tm '-s|' -n:2 /alpha /short
pr -tm '-s|' /short /alpha
pr -tm '-s|' /short /short /short /short /short /short /short /short /short
printf 'skip\n'
pr +2 -tl2 -n:2 /alpha
printf 'tabs\n'
printf 'a.b\n' | pr -t -e.4
printf 'a.\tb\n' | pr -t -e.4
printf 'a\tb\n' | pr -t -n:2 -e4
printf 'a       b\n' | pr -t -i:8
printf 'single-width\n'
pr -t -w3 /long
printf 'multi-width\n'
pr -at2 '-s|' -w7 /long
printf 'localized columns\n'
LC_ALL=C.UTF-8 pr -at2 '-s|' -w7 /wide
LC_ALL=C LC_CTYPE=C.UTF-8 pr -at2 '-s|' -w7 /wide
LC_ALL=C.UTF-8 pr -at2 '-s界' '-n界1' -w11 /alpha
printf 'localized tabs\n'
LC_ALL=C.UTF-8 pr -t '-e·4' /expand
LC_ALL=C.UTF-8 pr -t '-i·4' /compress
printf 'double\n'
pr -dt /short
printf 'double on short pages\n'
pr -d -l1 /alpha
printf 'header\n'
TZ=UTC0 pr -F -l12 -h report /short
printf 'double before form feed\n'
TZ=UTC0 pr -dF -l11 -h report /short
printf 'localized headers\n'
TZ=UTC0 LC_TIME=ru_RU.UTF-8 pr -F -l12 -h report /short
localedef -i /russian-time.src -f CP1251 /tmp/timefmt >/dev/null
TZ=EST5 LOCPATH=/tmp LC_TIME=timefmt pr -F -l12 -h report /short
LOCPATH=/tmp LC_CTYPE=timefmt pr -at2 '-s|' -w7 /cyrillic
printf 'empty\n'
pr /empty
printf 'quiet\n'
pr -rt /missing /short
printf 'quiet-status:%s\n' "$?"
""".encode()
fixtures = {
    "checks": script,
    "alpha": b"a1\na2\na3\na4\na5\n",
    "short": b"b1\n",
    "empty": b"",
    "long": b"abcdef\nuvwxyz\n",
    "wide": "界a\u0301\x01b\néxyZ\n".encode(),
    "expand": "界·x\n".encode(),
    "compress": "界  x\n".encode(),
    "cyrillic": "абвг\nдежз\n".encode("cp1251"),
    "russian-time.src": b'LC_TIME\ncopy "ru_RU.UTF-8"\nEND LC_TIME\n',
}
expected = b"""$ sh /checks
a1|a3
a2|a4
a5
across
a1|a2
a3|a4
a5
merge
 1:a1|b1
 2:a2
 3:a3
 4:a4
 5:a5
b1|a1
|a2
|a3
|a4
|a5
b1|b1|b1|b1|b1|b1|b1|b1|b1
skip
 3:a3
 4:a4
 5:a5
tabs
a   b
a       b
 1:a   b
a:b
single-width
abcdef
uvwxyz
multi-width
abc|uvw
localized columns
WIDE_COLUMNS
POSIX_LOCALE_COLUMNS
NUMBER_COLUMNS
localized tabs
EXPAND_COLUMNS
COMPRESS_COLUMNS
double
b1

double on short pages
a1

a2

a3

a4

a5

header


Jan  1 00:00 1970 report Page 1


b1
\x0cdouble before form feed


Jan  1 00:00 1970 report Page 1


b1

\x0clocalized headers


MONTH_UTF8  1 00:00 1970 report Page 1


b1
\x0c

MONTH_CP1251 31 19:00 1969 report Page 1


b1
\x0cCYRILLIC_COLUMNS
empty
quiet
b1
quiet-status:1
$ exit
console: stopped
"""
for token, data in {
    b"MONTH_UTF8": "янв.".encode(),
    b"MONTH_CP1251": "дек.".encode("cp1251"),
    b"WIDE_COLUMNS": "界a\u0301\x01|éxy".encode(),
    b"POSIX_LOCALE_COLUMNS": "界a\u0301\x01b|éxyZ".encode(),
    b"NUMBER_COLUMNS": "1界a界2界a\n3界a界4界a\n5界a".encode(),
    b"EXPAND_COLUMNS": "界  x".encode(),
    b"COMPRESS_COLUMNS": "界·x".encode(),
    b"CYRILLIC_COLUMNS": "абв|деж".encode("cp1251"),
}.items():
    expected = expected.replace(token, data)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


def receive(fd, marker):
    deadline = monotonic() + 15
    output = bytearray()
    while marker not in output:
        timeout = deadline - monotonic()
        assert timeout > 0 and select([fd], [], [], timeout)[0], (marker, bytes(output))
        data = os.read(fd, 4096)
        assert data, (marker, bytes(output))
        output.extend(data)
    return bytes(output)


def check_pause(image, volume):
    master, slave = pty.openpty()
    try:
        with subprocess.Popen(
            [emulator, "run", image, "350000000", "--ram-mib", "32",
             "--disk-ro", volume, "--console"], stdin=slave, stdout=slave, stderr=subprocess.PIPE,
        ) as guest:
            try:
                receive(master, b"$ ")
                os.write(master, b"pr -p -t /short; printf 'pause-done\\n'\n")
                pending = receive(master, b"\x07")
                assert b"b1" not in pending, (image, pending)
                os.write(master, b"\n")
                completed = receive(master, b"pause-done\r\n")
                assert b"b1\r\n" in completed, (image, completed)
                os.write(master, b"pr -p -t /missing /short\n")
                pending = receive(master, b"\x07")
                assert b"cannot open input" not in pending, (image, pending)
                os.write(master, b"\x03")
                receive(master, b"pr: /missing: cannot open input")
                os.write(master, b"exit 0\n")
                _, error = guest.communicate(timeout=10)
                assert guest.returncode == 0 and b"Halted " in error, (image, error)
            finally:
                if guest.poll() is None:
                    guest.kill()
    finally:
        os.close(slave)
        os.close(master)


with TemporaryDirectory() as directory:
    volume = Path(directory) / "pr.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "pr", "printf", "localedef"):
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
        check_pause(image, volume)

print("POSIX pr passed pagination, columns, tabs, file merging, headers, terminal pause and interrupt diagnostics in both profiles")
