"""Verify post-order chmod and descriptor limits in both boot profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, binaries, *images = sys.argv[1:]
bins = Path(binaries)
checks = br"""probe --chmod-fixture
chmod -R g+r /tmp/tree
probe --file-mode /tmp/tree/nested/plain
probe --file-mode /tmp/outside
chmod 0640 /tmp/tree/external
probe --file-mode /tmp/outside
chmod -R 0600 /tmp/tree/external
probe --file-mode /tmp/outside
chmod 0777 /tmp/outside
(umask 0010; chmod -x /tmp/outside)
probe --file-mode /tmp/outside
chmod -- -x /tmp/outside
probe --file-mode /tmp/outside
chmod -Z /tmp/outside
printf 'invalid-option=%s\n' "$?"
probe --file-mode /tmp/outside
probe --unprivileged-chmod
printf 'post-order=%s\n' "$?"
probe --file-mode /tmp/tree/nested
probe --file-mode /tmp/tree/nested/plain
probe --unprivileged-chmod u+rwx
printf 'unreadable=%s\n' "$?"
probe --file-mode /tmp/tree/nested
probe --file-mode /tmp/tree/nested/plain
probe --deep-ownership create
(ulimit -n 6 && chmod -R 0750 /tmp/deep-owner)
printf 'limited-descriptors=%s\n' "$?"
probe --deep-ownership check-mode
printf 'deep-modes=%s\n' "$?"
chmod -R -x /tmp/tree
probe --file-mode /tmp/tree
"""
expected = b"""$ . /checks
640
600
640
600
676
666
chmod: -Z: invalid option
invalid-option=2
666
post-order=0
000
000
chmod: /tmp/tree/nested: cannot change mode or traverse directory
unreadable=1
700
000
limited-descriptors=0
deep-modes=0
640
$ exit 0
console: stopped
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "chmod.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        for name in ("chmod", "printf", "programs-probe"):
            path = bins / name
            installed = "probe" if name == "programs-probe" else name
            entry = archive.gettarinfo(path, arcname=f"bin/{installed}")
            entry.mode = 0o755
            with path.open("rb") as program:
                archive.addfile(entry, program)
        entry = tarfile.TarInfo("checks")
        entry.size = len(checks)
        archive.addfile(entry, BytesIO(checks))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in images:
        result = run([emulator, "run", image, "180000000", "--ram-mib", "16",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("chmod passed symbolic permissions and recursive traversal in both guest profiles")
