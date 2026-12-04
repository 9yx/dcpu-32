"""Verify terminal tab programming from both guest shell profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
import sys
import tarfile

emulator, direct, ninep, binaries = sys.argv[1:]


def controls(*positions):
    return b"\x1b[3g\x1b7\x1b[?6l" + b"".join(
        f"\x1b[{position + 1}G\x1bH".encode() for position in positions
    ) + b"\x1b8"


script = br"""set -e
unset TERM
tabs
tabs -0
TERM=dumb tabs -T vt510 '1,10 +10 +10'
TERM=xterm-256color tabs -c2
if TERM=dumb tabs; then exit 90; fi
if tabs '+2 7'; then exit 91; fi
if tabs '2,5,4'; then exit 92; fi
if tabs '5,80'; then exit 93; fi
if tabs -8 >/tmp/tabs; then exit 94; fi
printf 'tabs passed\n'
"""
expected = (
    b"$ sh /checks\n"
    + controls(*range(8, 80, 8))
    + b"\x1b[3g"
    + controls(1, 10, 20, 30)
    + controls(1, 6, 10, 14, 49)
    + b"tabs: dumb: unsupported terminal type\n"
    b"tabs: +2 7: invalid tab positions for terminal width\n"
    b"tabs: 2,5,4: invalid tab positions for terminal width\n"
    b"tabs: 5,80: invalid tab positions for terminal width\n"
    b"tabs: standard output is not a terminal\n"
    b"tabs passed\n$ exit $?\nconsole: stopped\n"
)

with TemporaryDirectory() as directory:
    volume = Path(directory) / "tabs.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        files = [(f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
                 for name in ("sh", "tabs", "printf")]
        files.append(("checks", script, 0o644))
        for name, data, mode in files:
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), mode
            archive.addfile(entry, BytesIO(data))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit $?\n"))
    for image in direct, ninep:
        result = run([emulator, "run", image, "70000000", "--ram-mib", "16",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected)

print("POSIX tabs programmed terminal controls in both guest profiles")
