"""Exercise anonymous memory through both guest profiles and cache modes."""
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

emulator, elf, *images = sys.argv[1:]
with tempfile.TemporaryDirectory() as temporary:
    disk = Path(temporary) / "vm.ustar"
    with tarfile.open(disk, "w", format=tarfile.USTAR_FORMAT) as archive:
        directory = tarfile.TarInfo("bin")
        directory.type = tarfile.DIRTYPE
        directory.mode = 0o755
        archive.addfile(directory)
        entry = archive.gettarinfo(elf, "bin/vm-probe")
        entry.mode = 0o755
        with open(elf, "rb") as program:
            archive.addfile(entry, program)
    for image in images:
        for cache in ([], ["--no-cache"]):
            result = subprocess.run(
                [emulator, "run", image, "30000000", "--ram-mib", "16", "--disk-ro", disk, *cache],
                capture_output=True,
            )
            assert result.returncode == 0, result
            assert result.stdout == b"vm ok\nconsole: stopped\n", result
            assert b"Halted " in result.stderr, result
print("anonymous mappings passed with page protections, IPC, fork and exec")
