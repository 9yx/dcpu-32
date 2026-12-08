"""Verify ownership changes, symlink policies and descriptor-relative walking."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, binaries, *images = sys.argv[1:]
bins = Path(binaries)
checks = br"""mkdir /tmp/tree /tmp/tree/nested /tmp/outside
: >/tmp/tree/nested/file
: >/tmp/outside/file
ln -s /tmp/outside /tmp/tree/link
ln -s /tmp/tree /tmp/rootlink
ln -s nowhere /tmp/dead
chown builder:staff /tmp/tree/nested/file
probe --file-owner /tmp/tree/nested/file
chown 1700 /tmp/tree/nested/file
probe --file-owner /tmp/tree/nested/file
chown -h 42:51 /tmp/dead
probe --file-owner /tmp/dead
chown -R -- 1200:1300 /tmp/tree
probe --file-owner /tmp/tree/nested/file
probe --file-owner /tmp/tree/link
probe --file-owner /tmp/outside/file
chgrp -RH staff /tmp/rootlink
probe --file-owner /tmp/tree
probe --file-owner /tmp/tree/link
probe --file-owner /tmp/rootlink
chown -RPL 2000:2100 /tmp/tree
probe --file-owner /tmp/outside/file
probe --file-owner /tmp/tree/link
ln -s .. /tmp/tree/nested/back
chgrp -RL 2200 /tmp/tree
printf 'cycle=%s\n' "$?"
chgrp staff /missing /tmp/tree/nested/file
printf 'missing=%s\n' "$?"
probe --file-owner /tmp/tree/nested/file
chgrp -h staff /tmp/rootlink
probe --file-owner /tmp/rootlink
probe --deep-ownership create
chown -R 3000:3100 /tmp/deep-owner
printf 'deep-change=%s\n' "$?"
probe --deep-ownership check
printf 'deep-check=%s\n' "$?"
"""
expected = b"""$ . /checks
1000:100
1700:100
164:317
1200:1300
1200:1300
0:0
1200:100
1200:100
0:0
2000:2100
1200:100
chgrp: /tmp/tree/nested/back: directory cycle
cycle=1
chgrp: /missing: no such file or directory
missing=1
2000:100
0:100
deep-change=0
deep-check=0
$ exit 0
console: stopped
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "ownership.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for name in ("bin", "etc"):
            entry = tarfile.TarInfo(name)
            entry.type = tarfile.DIRTYPE
            entry.mode = 0o755
            archive.addfile(entry)
        for name in ("chown", "chgrp", "ln", "mkdir", "printf", "programs-probe"):
            path = bins / name
            installed = "probe" if name == "programs-probe" else name
            entry = archive.gettarinfo(path, arcname=f"bin/{installed}")
            entry.mode = 0o755
            with path.open("rb") as program:
                archive.addfile(entry, program)
        for name, contents in (
            ("checks", checks),
            ("etc/passwd", b"builder:x:1000:100:Builder:/tmp:/bin/sh\n42:x:164:317:numeric:/tmp:/bin/sh\n"),
            ("etc/group", b"staff:x:100:builder\n51:x:317:42\n"),
        ):
            entry = tarfile.TarInfo(name)
            entry.size = len(contents)
            archive.addfile(entry, BytesIO(contents))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in images:
        result = run([emulator, "run", image, "280000000", "--ram-mib", "32",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("chown and chgrp update names, links and deep trees in both profiles")
