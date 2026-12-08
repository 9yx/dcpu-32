#!/usr/bin/env python3
"""Run the normal shell and POSIX calls on the isolated archive profile."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, shell, probe, failed, cat = sys.argv[1:]


def file(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size = len(data)
    entry.mode = mode
    archive.addfile(entry, BytesIO(data))


def execute(image, disk, *options):
    return run(
        [emulator, "run", image, "45000000", "--ram-mib", "32", "--disk-ro", str(disk), *options],
        capture_output=True, check=True,
    )


with TemporaryDirectory() as directory:
    fixture = Path(directory)
    disk = fixture / "files.ustar"
    events = fixture / "uart.events"
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"/bin/cat /alias\nexit $?\n"))
    for data in (b"abc and the first disk\n", b"abc and the second disk\n"):
        with tarfile.open(disk, "w", format=tarfile.USTAR_FORMAT) as archive:
            for name, mode in (("bin", 0o755), ("locked", 0o700), ("tmp", 0o755), ("proc", 0o755)):
                entry = tarfile.TarInfo(name)
                entry.type = tarfile.DIRTYPE
                entry.mode = mode
                archive.addfile(entry)
            file(archive, "bin/cat", Path(cat).read_bytes(), 0o755)
            file(archive, "data", data)
            file(archive, "locked/visible", b"public file in a private directory\n")
            file(archive, "proc/shadow", b"backing file masked by the process export\n")
            alias = tarfile.TarInfo("alias")
            alias.type = tarfile.SYMTYPE
            alias.linkname = "data"
            archive.addfile(alias)
        result = execute(shell, disk, "--events", str(events))
        assert result.stdout == b"$ /bin/cat /alias\n" + data + b"$ exit $?\nconsole: stopped\n", result

    result = execute(probe, disk)
    assert result.stdout == b"POSIX over 9P ok\nconsole: stopped\n", result

    result = execute(failed, disk, "--events", str(events))
    assert result.stdout == (
        b"$ /bin/cat /alias\nsh: /bin/cat: cannot execute\n$ exit $?\nconsole: stopped\n"
    ), result

print("POSIX cat, process status and visibility, shared descriptions and archive recovery over 9P passed")
