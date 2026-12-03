"""Load a shared object from a ustar volume via the isolated 9P server."""
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, image, library = sys.argv[1:]
with TemporaryDirectory() as work:
    disk = Path(work) / "shared.ustar"
    with tarfile.open(disk, "w", format=tarfile.USTAR_FORMAT) as archive:
        archive.add(library, arcname="libfixture.so")
    result = subprocess.run(
        [emulator, "run", image, "50000000", "--ram-mib", "16", "--disk-ro", str(disk)],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
    )
    assert result.returncode == 0, result
    assert result.stdout == b"9P shared object loaded and executed\nconsole: stopped\n", result
    assert b"Halted " in result.stderr, result
print("9P shared object mapping, relocation, call and rollback passed")
