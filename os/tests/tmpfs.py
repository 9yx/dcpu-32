"""Exercise volatile file creation and buffered writes on a real guest."""
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

emulator, *images = sys.argv[1:]
with tempfile.TemporaryDirectory() as tmp:
    volume = Path(tmp) / "archive.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        tmpdir = tarfile.TarInfo("tmp")
        tmpdir.type = tarfile.DIRTYPE
        archive.addfile(tmpdir)
        hidden = tarfile.TarInfo("tmp/hidden")
        hidden.size = 3
        archive.addfile(hidden, io.BytesIO(b"old"))
    for index, image in enumerate(images):
        limit = "27000000" if index == 0 else "160000000"
        for disk in ([], ["--disk-ro", str(volume)]):
            for cache in ([], ["--no-cache"]):
                result = subprocess.run(
                    [emulator, "run", image, limit, "--ram-mib", "16", *disk, *cache],
                    capture_output=True,
                )
                assert result.returncode == 0, result
                assert result.stdout == b"tmpfs ok\nconsole: stopped\n", result
                assert b"Halted " in result.stderr, result
print("tmpfs lifetimes, links, credentials, access checks and set-ID mutation rules passed")
