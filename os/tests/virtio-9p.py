"""Change the exported directory on the host while the guest waits in epoll."""
from pathlib import Path
import select
import subprocess
import sys
import tempfile

emulator, image, archive = sys.argv[1:]
with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    source = root / "hello.txt"
    source.write_bytes(b"hello from host\n")
    with subprocess.Popen(
        [emulator, "run", image, "50000000", "--ram-mib", "64", "--disk-ro",
         archive, "--virtio-9p", root, "--console"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0,
    ) as process:
        try:
            assert select.select([process.stdout], [], [], 90)[0], "waiting for guest watch"
            line = process.stdout.readline()
            if line != b"host watches ready\n":
                rest, _ = process.communicate(timeout=10)
                raise AssertionError((line + rest).decode(errors="replace"))
            with source.open("ab") as out:
                out.write(b"changed externally\n")
            first, second = root / "first", root / "second"
            first.touch()
            first.rename(second)
            second.unlink()
            log, _ = process.communicate(timeout=90)
            assert process.returncode == 0 and b"POSIX over VirtIO-9p ok\n" in log, log
            print(log.decode(), end="")
        finally:
            if process.poll() is None:
                process.kill()
