"""Exercise who with a native accounting fixture through both guest profiles."""
from io import BytesIO
from pathlib import Path
from struct import pack
from subprocess import run
from tempfile import TemporaryDirectory
import sys
import tarfile

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)


def record(user, terminal, pid, kind, bank=0):
    entry = pack("<4s32s4s32sihqi", b"UTX1", user, b"", terminal, pid, kind, 1700000000, 0)
    blank = bytes(len(entry))
    return bytes([bank]) + (blank + entry if bank else entry + blank)


records = b"".join((
    record(b"", b"", 0, 2),
    record(b"alice", b"/dev/tty", 1, 7, bank=1),
    record(b"bob", b"pts/17", 14, 7),
    record(b"", b"tty2", 16, 6),
    record(b"ended", b"pts/18", 21, 8),
    record(b"initproc", b"", 22, 5),
    record(b"", b"", 0, 4),
    record(b"", b"", 0, 3),
))
checks = br"""set -e
who -q
TZ=UTC0 who -qTam /records
TZ=UTC0 who -Ts /records
TZ=UTC0 who -b /records
TZ=UTC0 who -l /records
TZ=UTC0 who -d /records
TZ=UTC0 who -p /records
TZ=UTC0 who -t /records
umask 022
mkdir /tmp/.dcpu32-accounting
cat /records >/tmp/.dcpu32-accounting/utmpx
TZ=UTC-02 who am I </dev/null
TZ=UTC0 who -Hu
if who /missing >/dev/null 2>&1; then exit 31; fi
if who /invalid >/dev/null 2>&1; then exit 32; fi
"""
expected = (
    b"$ sh /checks\n"
    b"\n# users=0\n"
    b"alice bob\n# users=2\n"
    b"alice + tty Nov 14 22:13\n"
    b"bob ? pts/17 Nov 14 22:13\n"
    b" system boot Nov 14 22:13\n"
    b"LOGIN tty2 Nov 14 22:13 16\n"
    b"ended pts/18 Nov 14 22:13 21 term=? exit=?\n"
    b"initproc  Nov 14 22:13 22\n"
    b" old time Nov 14 22:13\n"
    b" new time Nov 14 22:13\n"
    b"alice tty Nov 15 00:13\n"
    b"NAME LINE TIME IDLE PID\n"
    b"alice tty Nov 14 22:13 ? 1\n"
    b"bob pts/17 Nov 14 22:13 ? 14\n"
    b"$ exit $?\nconsole: stopped\n"
)
with TemporaryDirectory() as temp:
    temp = Path(temp)
    volume = temp / "root.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        directory = tarfile.TarInfo("bin")
        directory.type, directory.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(directory)
        for name in ("sh", "who", "mkdir", "cat"):
            contents = (bins / name).read_bytes()
            entry = tarfile.TarInfo(f"bin/{name}")
            entry.size, entry.mode = len(contents), 0o755
            archive.addfile(entry, BytesIO(contents))
        for name, contents in (("records", records), ("checks", checks), ("invalid", bytes(181))):
            entry = tarfile.TarInfo(name)
            entry.size = len(contents)
            archive.addfile(entry, BytesIO(contents))
    events = temp / "events"
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit $?\n"))
    for image in (direct, ninep):
        result = run([emulator, "run", image, "70000000", "--ram-mib", "16",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("who passed with default and explicit accounting databases in both guest profiles")
