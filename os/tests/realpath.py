"""Verify canonical path resolution through both guest boot profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, utility, echo, ln, mkdir = sys.argv[1:]
script = b"""mkdir /tmp/dir
echo data > /tmp/dir/file
ln -s dir/file /tmp/here
ln -s dir/missing /tmp/dangling
ln -s /tmp/no/leaf /tmp/deep
ln -s loop /tmp/loop
ln -s dir /tmp/dirlink
cd /tmp
realpath -- /alias
realpath -e here
realpath -E dirlink/../dangling///
realpath -E dirlink/new/
realpath -E deep
echo $?
realpath -Ee dangling
echo $?
realpath -eE dangling
realpath dangling
echo $?
realpath -E here/
realpath -E loop
echo $?
"""
expected = b"""$ . /checks
/payload
/tmp/dir/file
/tmp/dir/missing
/tmp/dir/new
realpath: deep: no such file or directory
1
realpath: dangling: no such file or directory
1
/tmp/dir/missing
realpath: dangling: no such file or directory
1
realpath: here/: not a directory
realpath: loop: too many symbolic links
1
$ exit 0
console: stopped
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "realpath.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        for name, path in (("realpath", utility), ("echo", echo), ("ln", ln), ("mkdir", mkdir)):
            entry = archive.gettarinfo(path, arcname=f"bin/{name}")
            entry.mode = 0o755
            with Path(path).open("rb") as program:
                archive.addfile(entry, program)
        for name, contents in (("checks", script), ("payload", b"archive")):
            entry = tarfile.TarInfo(name)
            entry.size = len(contents)
            archive.addfile(entry, BytesIO(contents))
        alias = tarfile.TarInfo("alias")
        alias.type = tarfile.SYMTYPE
        alias.linkname = "payload"
        archive.addfile(alias)

    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in (direct, ninep):
        result = run(
            [emulator, "run", image, "120000000", "--ram-mib", "32",
             "--disk-ro", str(volume), "--events", str(events)],
            capture_output=True,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("realpath validates symlinks, a missing final component, and errors in both profiles")
