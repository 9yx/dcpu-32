"""Load a shared object from a ustar volume via the isolated 9P server."""
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, image, library, provider, needed, cycle, broken, program, symbolic = sys.argv[1:]
with TemporaryDirectory() as work:
    disk = Path(work) / "shared.ustar"
    with tarfile.open(disk, "w", format=tarfile.USTAR_FORMAT) as archive:
        archive.add(library, arcname="libfixture.so")
        archive.add(provider, arcname="libprovider.so")
        archive.add(needed, arcname="libneeded.so")
        archive.add(broken, arcname="libbroken.so")
        archive.add(program, arcname="libprogram.so")
        archive.add(symbolic, arcname="libprogram-symbolic.so")
        library_dir = tarfile.TarInfo("lib")
        library_dir.type = tarfile.DIRTYPE
        library_dir.mode = 0o755
        archive.addfile(library_dir)
        archive.add(cycle, arcname="lib/libcycle.so")
        alias = tarfile.TarInfo("libalias.so")
        alias.type = tarfile.SYMTYPE
        alias.linkname = "libprovider.so"
        archive.addfile(alias)
    result = subprocess.run(
        [emulator, "run", image, "50000000", "--ram-mib", "16", "--disk-ro", str(disk)],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
    )
    assert result.returncode == 0, result
    assert result.stdout == b"9P shared object loaded and executed\nconsole: stopped\n", result
    assert b"Halted " in result.stderr, result
print("9P shared object mapping, C handles, cyclic dependencies, rollback and symbol binding passed")
