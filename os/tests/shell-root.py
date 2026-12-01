"""Boot the standard shell image against the archive produced by Make."""
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


emulator, volume, direct, ninep = sys.argv[1:]
with tarfile.open(volume) as archive:
    for path, mode in (("etc/passwd", 0o644), ("etc/group", 0o644), ("root", 0o700)):
        entry = archive.getmember(path)
        assert (entry.uid, entry.gid, entry.mode) == (0, 0, mode), entry
        assert entry.isdir() if path == "root" else entry.isfile(), entry

commands = b"id\nid -Gn root\ncd\npwd\ncd ~root\npwd\nexit\n"
expected = (b"$ id\nuid=0(root) gid=0(root)\n$ id -Gn root\nroot\n"
            b"$ cd\n$ pwd\n/root\n$ cd ~root\n$ pwd\n/root\n$ exit\nconsole: stopped\n")
with tempfile.TemporaryDirectory() as directory:
    events = Path(directory) / "uart.events"
    events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
    for image in (direct, ninep):
        run = subprocess.run(
            [emulator, "run", image, "20000000", "--ram-mib", "16", "--events", events,
             "--disk-ro", volume], capture_output=True, timeout=20,
        )
        assert run.returncode == 0 and b"Halted " in run.stderr and run.stdout == expected, run
print("Default shell archive resolves root user, group and home in both profiles")
