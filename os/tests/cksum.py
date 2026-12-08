"""Compare guest checksums with the host POSIX utility in both boot profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import check_output, run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, utility, cat, echo = sys.argv[1:]
payload = bytes(range(256)) * 40 + b"x"
checksum = check_output(["cksum"], input=payload).rstrip()
empty = check_output(["cksum"], input=b"").rstrip()
script = b"""cksum -- /payload /empty
cat /payload > /tmp/copy
cksum /tmp/copy
cat /payload | cksum
cksum - < /payload
cksum /missing /payload
echo $?
"""
expected = b"\n".join([
    b"$ . /checks",
    checksum + b" /payload",
    empty + b" /empty",
    checksum + b" /tmp/copy",
    checksum,
    checksum,
    b"cksum: /missing: cannot read input",
    checksum + b" /payload",
    b"1",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "cksum.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        for name, path in (("cksum", utility), ("cat", cat), ("echo", echo)):
            entry = archive.gettarinfo(path, arcname=f"bin/{name}")
            entry.mode = 0o755
            with Path(path).open("rb") as program:
                archive.addfile(entry, program)
        for name, contents in (("checks", script), ("payload", payload), ("empty", b"")):
            entry = tarfile.TarInfo(name)
            entry.size = len(contents)
            archive.addfile(entry, BytesIO(contents))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in (direct, ninep):
        result = run(
            [emulator, "run", image, "120000000", "--ram-mib", "32",
             "--disk-ro", str(volume), "--events", str(events)],
            capture_output=True,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("cksum matches the host for archive, tmpfs, empty files and stdin in both profiles")
