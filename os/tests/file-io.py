"""Build a ustar volume and use the regular file ABI on the virtual board."""
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

emulator, image = sys.argv[1:]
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
        bulk = bytes(range(256)) * 32 + bytes(range(9))
        info = tarfile.TarInfo("bulk.bin")
        info.size = len(bulk)
        archive.addfile(info, io.BytesIO(bulk))
    broken = Path(tmp) / "broken.ustar"
    contents = bytearray(volume.read_bytes())
    contents[0] ^= 1
    broken.write_bytes(contents)
    for flags in ([], ["--no-cache"]):
        for disk, expected in ((None, b"no volume"), (volume, b"file I/O ok"), (broken, b"volume error")):
            command = [emulator, "run", image, "3000000", "--ram-mib", "16", *flags]
            if disk is not None:
                command.extend(("--disk-ro", str(disk)))
            result = subprocess.run(command, capture_output=True)
            assert result.returncode == 0, result
            assert result.stdout == expected + b"\nconsole: stopped\n", result
            assert b"Halted " in result.stderr, result
print("ustar file I/O and stat/fstat passed, including a full descriptor table and 64-bit timestamps")
