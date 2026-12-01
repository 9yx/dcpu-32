"""Verify POSIX kill and shell job selection on the live guest."""
from io import BytesIO
import os
from pathlib import Path
import pty
import select
from subprocess import PIPE, Popen
import sys
import tarfile
from tempfile import TemporaryDirectory
from time import monotonic

emulator, binaries, *images = sys.argv[1:]
bins = Path(binaries)
checks = br"""kill -l 143
/bin/kill -l -- 2
kill -l >/tmp/signals
cat /tmp/signals
sleep 2147483647 | sleep 2147483647 &
kill -0 %+
printf 'job=%s\n' "$?"
/bin/kill -0 %1
printf 'external-job=%s\n' "$?"
kill -TeRm %1
printf 'group=%s\n' "$?"
wait %1
printf 'pipeline=%s\n' "$?"
sleep 2147483647 &
child=$!
/bin/kill -s 0 -- "-$child"
printf 'numeric-group=%s\n' "$?"
/bin/kill 2147483647 "$child"
printf 'partial=%s\n' "$?"
wait "$child"
printf 'child=%s\n' "$?"
kill -s INVALID "$child"
printf 'invalid=%s\n' "$?"
printf 'checks-complete\n'
"""


def receive(master, marker):
    output = b""
    deadline = monotonic() + 10
    while marker not in output:
        remaining = deadline - monotonic()
        assert remaining > 0 and select.select([master], [], [], remaining)[0], output
        output += os.read(master, 2048)
    return output.replace(b"\r\n", b"\n")


with TemporaryDirectory() as temporary:
    volume = Path(temporary) / "kill.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        directory = tarfile.TarInfo("bin")
        directory.type = tarfile.DIRTYPE
        directory.mode = 0o755
        archive.addfile(directory)
        for name in ("kill", "sleep", "printf", "cat"):
            path = bins / name
            entry = archive.gettarinfo(path, arcname=f"bin/{name}")
            entry.mode = 0o755
            with path.open("rb") as program:
                archive.addfile(entry, program)
        entry = tarfile.TarInfo("checks")
        entry.size = len(checks)
        archive.addfile(entry, BytesIO(checks))

    for image in images:
        master, slave = pty.openpty()
        command = [emulator, "run", image, "350000000", "--ram-mib", "16",
                   "--console", "--disk-ro", volume]
        try:
            with Popen(command, stdin=slave, stdout=slave, stderr=PIPE) as guest:
                try:
                    receive(master, b"$ ")
                    os.write(master, b". /checks\n")
                    output = receive(master, b"checks-complete\r\n")
                    assert b"\nTERM\nINT\nHUP\n" in output, (image, output)
                    for line in (b"RTMIN", b"RTMAX", b"job=0", b"external-job=1", b"group=0",
                                 b"pipeline=143", b"numeric-group=0", b"partial=1",
                                 b"child=143", b"invalid=2"):
                        assert line in output.splitlines(), (image, line, output)
                    os.write(master, b"exit 0\n")
                    _, error = guest.communicate(timeout=10)
                    assert guest.returncode == 0 and b"Halted " in error, error
                finally:
                    if guest.poll() is None:
                        guest.kill()
        finally:
            os.close(slave)
            os.close(master)

print("kill lists signals and delivers them to PIDs and shell job groups in both profiles")
