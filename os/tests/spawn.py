"""Exercise spawn with an executable and a malformed candidate on the root filesystem."""
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

emulator, program, *images = sys.argv[1:]
with tempfile.TemporaryDirectory() as tmp:
    volume = Path(tmp) / "spawn.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for name in ("bin", "invalid"):
            entry = tarfile.TarInfo(name)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        for name, data in (
            ("bin/spawn-probe", Path(program).read_bytes()),
            ("invalid/spawn-probe", b"not an ELF file"),
        ):
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), 0o755
            archive.addfile(entry, io.BytesIO(data))

    for image in images:
        result = subprocess.run(
            [emulator, "run", image, "30000000", "--ram-mib", "16", "--disk-ro", str(volume)],
            capture_output=True, timeout=20,
        )
        assert result.returncode == 0, result
        assert result.stdout == b"spawn ok\nconsole: stopped\n", result
        assert b"Halted " in result.stderr, result
print("POSIX spawn passed with ordered actions, PATH, scheduling, child errors and a full descriptor table")
