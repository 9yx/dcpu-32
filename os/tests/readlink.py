"""Verify raw symbolic link targets through both guest boot profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, utility, echo, ln, mkdir = sys.argv[1:]
script = b"""mkdir /tmp/dir
ln -s ./absent /tmp/dir/link
ln -s dir /tmp/parent
ln -s loop /tmp/loop
readlink /tmp/parent/link
readlink -n /tmp/dir/link
echo ':end'
readlink /tmp/loop
readlink /raw
cd /
readlink -- -label
readlink /payload
echo $?
readlink /missing
echo $?
readlink /tmp/parent/
echo $?
readlink -f /raw
echo $?
"""
expected = b"""$ . /checks
./absent
./absent:end
loop
raw\xff target
../raw
readlink: /payload: not a symbolic link
1
readlink: /missing: no such file or directory
1
readlink: /tmp/parent/: not a symbolic link
1
readlink: usage: readlink [-n] file
2
$ exit 0
console: stopped
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "readlink.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT,
                      encoding="utf-8", errors="surrogateescape") as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        for name, path in (("readlink", utility), ("echo", echo), ("ln", ln), ("mkdir", mkdir)):
            entry = archive.gettarinfo(path, arcname=f"bin/{name}")
            entry.mode = 0o755
            with Path(path).open("rb") as program:
                archive.addfile(entry, program)
        for name, contents in (("checks", script), ("payload", b"regular file")):
            entry = tarfile.TarInfo(name)
            entry.size = len(contents)
            archive.addfile(entry, BytesIO(contents))
        for name, target in (("raw", "raw\udcff target"), ("-label", "../raw")):
            entry = tarfile.TarInfo(name)
            entry.type = tarfile.SYMTYPE
            entry.linkname = target
            archive.addfile(entry)

    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in (direct, ninep):
        result = run(
            [emulator, "run", image, "120000000", "--ram-mib", "16",
             "--disk-ro", str(volume), "--events", str(events)],
            capture_output=True,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("readlink preserves raw target bytes and checks errors in both profiles")
