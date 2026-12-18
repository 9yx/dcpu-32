"""Run guest awk over POSIX files, pipes, and command-line operands."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = Path(__file__).with_suffix(".sh").read_bytes()
expected = b"$ sh /checks\nmath 4.47\n126\n16\n3\nhello\npipe\n3 \xd0\x96\nawk-ok\n$ exit\nconsole: stopped\n"


def file(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    path = Path(directory)
    volume = path / "awk.ustar"
    events = path / "events"
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("awk", "echo", "sh"):
            file(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        file(archive, "data", b"alpha:5\nbeta:7\nalpha:11\n")
        file(archive, "sum.awk", b'$1 ~ pattern { total[$1] += $2 } END { print total["alpha"] }\n')
        file(archive, "utf8", "xЖz\n".encode("utf-8"))
        file(archive, "checks", script)
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "160000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result)
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("POSIX awk passed arithmetic, patterns, arrays, UTF-8, files, pipes and exit status in both guest profiles")
