"""Replace one child using set-ID files on both guest filesystems."""
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

emulator, image, executable = sys.argv[1:]
with tempfile.TemporaryDirectory() as tmp:
    volume = Path(tmp) / "exec.ustar"
    program = Path(executable).read_bytes()
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        directory = tarfile.TarInfo("programs")
        directory.type = tarfile.DIRTYPE
        directory.mode = 0o755
        archive.addfile(directory)
        for name, data, mode, uid, gid in (
            ("programs/target-program", program, 0o6755, 2001, 2002),
            ("programs/normal-program", program, 0o755, 0, 0),
            ("noexec", program, 0o644, 0, 0),
            ("owner-exec", program, 0o700, 0, 0),
            ("exec-only", b"just mode bits", 0o111, 0, 0),
            ("malformed", b"not a valid binary", 0o6755, 0, 0),
            ("exec-data", b"ABCD", 0o644, 0, 0),
        ):
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            entry.mode, entry.uid, entry.gid = mode, uid, gid
            archive.addfile(entry, io.BytesIO(data))

    for cache in ([], ["--no-cache"]):
        result = subprocess.run(
            [emulator, "run", image, "12000000", "--ram-mib", "32", "--disk-ro", str(volume), *cache],
            capture_output=True,
        )
        assert result.returncode == 0, result
        assert result.stdout == (b"exec argv and envp ok\n"
                                 b"exec preserved PID and file state\n"
                                 b"console: stopped\n"), result
        assert b"Halted " in result.stderr, result
print("execve and fexecve passed with set-ID, secure_getenv, unlinked ELF, O_EXEC, saved IDs, argv/envp and rollback")
