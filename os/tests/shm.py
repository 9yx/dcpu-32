"""Verify XSI shared memory through both guest boot profiles."""
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

emulator, executable, *images = sys.argv[1:]
with tempfile.TemporaryDirectory() as tmp:
    volume = Path(tmp) / "shm.ustar"
    program = Path(executable).read_bytes()
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("shm-probe")
        entry.mode = 0o755
        entry.size = len(program)
        archive.addfile(entry, io.BytesIO(program))

    for image in images:
        for cache in ([], ["--no-cache"]):
            result = subprocess.run(
                [emulator, "run", image, "12000000", "--ram-mib", "32", "--disk-ro", str(volume), *cache],
                capture_output=True,
            )
            assert result.returncode == 0, result
            assert result.stdout == b"System V shared memory ok\nconsole: stopped\n", result
            assert b"Halted " in result.stderr, result
print("System V shared memory passed with aliases, permissions, fork, exec, exit and removal")
