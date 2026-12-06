"""Verify POSIX wc counts through both DCPU-32 boot profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)
cases = [
    (b"LC_CTYPE=C.UTF-8 wc -lwm /small /boundary",
     b"1 2 4 /small\n1 2 4099 /boundary\n2 4 4103 total\n", 0),
    (b"cat /boundary | LC_ALL=C.UTF-8 wc -wm", b"2 4099\n", 0),
    (b"LC_ALL=C LC_CTYPE=C.UTF-8 wc -wm /boundary", b"1 4104 /boundary\n", 0),
    (b"LC_ALL=ru_RU.CP1251 wc -lwm /cp1251", b"1 2 4 /cp1251\n", 0),
    (b"LC_ALL=C.UTF-8 wc -wm /truncated", b"1 4 /truncated\n", 0),
    (b"LC_ALL=C.UTF-8 wc -lwc /boundary", b"1 2 4104 /boundary\n", 0),
    (b"wc -lc /small", b"1 8 /small\n", 0),
    (b"wc -m -c /small", b"wc: -c and -m are mutually exclusive\n", 1),
]


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.mode = mode
    entry.size = len(data)
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "wc.ustar"
    events = directory / "uart.events"
    checks = b"".join(command + b"\nprintf 'status:%s\\n' \"$?\"\n" for command, _, _ in cases)
    expected = b"$ . /checks\n" + b"".join(
        output + f"status:{status}\n".encode() for _, output, status in cases
    ) + b"$ exit 0\nconsole: stopped\n"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        for name in ("wc", "cat", "printf"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        add(archive, "small", "é\u2003б\n".encode())
        add(archive, "boundary", b"x" * 4095 + "\u2003y🙂\n".encode())
        add(archive, "cp1251", b"\xc0 \xc1\n")
        add(archive, "truncated", b"ab\xe2\x82")
        add(archive, "checks", checks)

    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in (direct, ninep):
        result = run([emulator, "run", image, "180000000", "--ram-mib", "16",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("wc counts bytes, newlines and locale text across reads in both boot profiles")
