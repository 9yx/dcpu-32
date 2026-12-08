"""Exercise file and directory descriptors on a ustar volume."""
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

emulator, image, *budget = sys.argv[1:]
steps = budget[0] if budget else "140000000"
with tempfile.TemporaryDirectory() as tmp:
    volume = Path(tmp) / "volume.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        info = tarfile.TarInfo("docs")
        info.type = tarfile.DIRTYPE
        info.mode = 0o750
        archive.addfile(info)
        payload = b"ABCDEFGH" + b"-" * 502 + b"xyz12345Z!"
        info = tarfile.TarInfo("docs/first-note.txt")
        info.size = len(payload)
        info.mode, info.uid, info.gid, info.mtime = 0o640, 123, 456, 4_400_000_123
        archive.addfile(info, io.BytesIO(payload))
        # The child precedes its directory and needs a ustar prefix field.
        archive.addfile(tarfile.TarInfo("docs/child/" + "x" * 100))
        info = tarfile.TarInfo("docs/child")
        info.type = tarfile.DIRTYPE
        archive.addfile(info)
        bulk = bytes(range(256)) * 32 + bytes(range(9))
        info = tarfile.TarInfo("bulk.bin")
        info.size = len(bulk)
        archive.addfile(info, io.BytesIO(bulk))
        for path, target in (("shortcut", "docs"), ("tmp-link", "/tmp"),
                             ("docs/child/note", "../first-note.txt")):
            info = tarfile.TarInfo(path)
            info.type = tarfile.SYMTYPE
            info.linkname = target
            archive.addfile(info)
        for name, target in (
            ("docs/child/hard", "./docs/first-note.txt"),
            ("docs/child/chain", "docs/child/hard"),
            ("docs/child/hardsym", "docs/child/note"),
            ("docs/child/forward", "docs/child/later"),
        ):
            info = tarfile.TarInfo(name)
            info.type, info.linkname = tarfile.LNKTYPE, target
            # Metadata comes from the inode, not this directory entry.
            info.mode, info.uid, info.gid = 0o777, 5, 6
            archive.addfile(info)
        archive.addfile(tarfile.TarInfo("docs/child/later"))
        info = tarfile.TarInfo("etc")
        info.type = tarfile.DIRTYPE
        info.mode = 0o755
        archive.addfile(info)
        login = b"console-alias\n"
        info = tarfile.TarInfo("etc/console-login")
        info.size = len(login)
        archive.addfile(info, io.BytesIO(login))
    broken = Path(tmp) / "broken.ustar"
    contents = bytearray(volume.read_bytes())
    contents[0] ^= 1
    broken.write_bytes(contents)
    for flags in ([], ["--no-cache"]):
        for disk, expected in ((None, b"no volume"), (volume, b"file I/O ok"), (broken, b"volume error")):
            command = [emulator, "run", image, steps, "--ram-mib", "32", "--console", *flags]
            if disk is not None:
                command.extend(("--disk-ro", str(disk)))
            result = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True, timeout=15)
            assert result.returncode == 0, result
            assert result.stdout == expected + b"\nconsole: stopped\n", result
            assert b"Halted " in result.stderr, result
print("ustar file I/O, descriptor limits and console login identity passed in both cache modes")
