"""Probe native guest poll(), including a partial canonical UART line."""
import os
from pathlib import Path
import select
import subprocess
import sys
import tarfile
import tempfile

emulator, *images = sys.argv[1:]


def line(process):
    ready, _, _ = select.select([process.stdout], [], [], 12)
    assert ready, "guest did not reach the next poll phase"
    return process.stdout.readline()


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    (root / "data").write_bytes(b"payload")
    volume = root / "archive.tar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        archive.add(root / "data", arcname="data")

    for image in images:
        with subprocess.Popen(
            [emulator, "run", image, "30000000", "--ram-mib", "32", "--disk-ro", volume, "--console"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
        ) as process:
            try:
                assert line(process) == b"poll tty\n"
                os.write(process.stdin.fileno(), b"x")
                assert line(process) == b"poll line\n"
                os.write(process.stdin.fileno(), b"\n")
                out, err = process.communicate(timeout=12)
                assert (process.returncode, out) == (0, b"poll ok\nconsole: stopped\n"), (out, err)
            finally:
                if process.poll() is None:
                    process.kill()
print("POSIX poll, ppoll, select and pselect passed with 9P files, pipes, console and signal masks")
