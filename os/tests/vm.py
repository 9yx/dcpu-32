"""Exercise anonymous, private and shared file mappings in both profiles and cache modes."""
import io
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
        data = b"A" * 4096 + b"B" * 4096 + b"T" * 13
        entry = tarfile.TarInfo("map-source")
        entry.size = len(data)
        entry.mode = 0o644
        archive.addfile(entry, io.BytesIO(data))
    for image in images:
        for cache in ([], ["--no-cache"]):
            result = subprocess.run(
                # The archive profile boots with 32 MiB and adds 9P round trips.
                [emulator, "run", image, "200000000", "--ram-mib", "32",
                 "--disk-ro", disk, "--console", *cache],
                stdin=subprocess.DEVNULL, capture_output=True, timeout=15,
            )
            assert result.returncode == 0, result
            assert result.stdout == b"vm ok\nconsole: stopped\n", result
            assert b"Halted " in result.stderr, result
print("anonymous, private file, shared archive, shared tmpfs and POSIX named shared memory passed in each profile and cache mode")
