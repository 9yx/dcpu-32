"""Verify the guest sleep command on the live board timer."""
from io import BytesIO
import os
from pathlib import Path
import pty
import re
import select
from subprocess import PIPE, Popen
import sys
import tarfile
from tempfile import TemporaryDirectory
from time import monotonic

emulator, binaries, *images = sys.argv[1:]
bins = Path(binaries)
checks = br"""sleep -- 0
printf 'zero=%s\n' "$?"
sleep -1
printf 'negative=%s\n' "$?"
sleep 1 2
printf 'extra=%s\n' "$?"
sleep 9223372036854775807
printf 'overflow=%s\n' "$?"
sleep 0.1.2
printf 'bad-fraction=%s\n' "$?"
time -p sleep .1250000001
printf 'fraction=%s\n' "$?"
time -p sleep 1
printf 'timed=%s\n' "$?"
sleep 2147483647 &
sleeper=$!
sleep 1
job-probe alarm "$sleeper"
printf 'signal=%s\n' "$?"
wait "$sleeper"
printf 'alarm=%s\n' "$?"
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
    volume = Path(temporary) / "sleep.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        directory = tarfile.TarInfo("bin")
        directory.type = tarfile.DIRTYPE
        directory.mode = 0o755
        archive.addfile(directory)
        for name in ("sleep", "time", "printf", "job-probe"):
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
                    for line in (b"zero=0", b"negative=2", b"extra=2",
                                 b"overflow=1", b"bad-fraction=2", b"fraction=0", b"timed=0", b"signal=0", b"alarm=0"):
                        assert line in output.splitlines(), (image, line, output)
                    timings = re.findall(rb"real ([\d.]+)\nuser ([\d.]+)\nsys ([\d.]+)\n", output)
                    assert len(timings) == 2, (image, output)
                    for values, minimum in zip(timings, (0.125000001, 1.0)):
                        real, user, system = map(float, values)
                        assert real >= minimum and user + system < 0.1, (image, values)
                    os.write(master, b"exit 0\n")
                    _, error = guest.communicate(timeout=10)
                    assert guest.returncode == 0 and b"Halted " in error, error
                finally:
                    if guest.poll() is None:
                        guest.kill()
        finally:
            os.close(slave)
            os.close(master)

print("sleep blocks on the guest timer and handles SIGALRM in both profiles")
