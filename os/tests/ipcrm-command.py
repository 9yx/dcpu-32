"""Run ipcrm against real guest System V IPC objects in both profiles."""
from io import BytesIO
from pathlib import Path
import re
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
usage = b"ipcrm: usage: ipcrm [-q msgid|-Q msgkey|-s semid|-S semkey|-m shmid|-M shmkey] ..."
expected = [
    b"$ ipcrm-probe",
    b"ipcrm: QUEUE_ID: permission denied",
    b"ipcrm: 055: permission denied",
    b"ipcrm: 0xfffffffe: permission denied",
    usage,
    b"ipcrm: 99999: IPC object not found",
    usage,
    b"ipcrm probe passed",
    b"$ exit",
    b"console: stopped",
]

with TemporaryDirectory() as directory:
    work = Path(directory)
    volume = work / "ipcrm.ustar"
    events = work / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "ipcrm", "ipcrm-probe"):
            data = (Path(binaries) / name).read_bytes()
            entry = tarfile.TarInfo(f"bin/{name}")
            entry.size, entry.mode = len(data), 0o755
            archive.addfile(entry, BytesIO(data))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"ipcrm-probe\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr)
        output = re.sub(rb"(?m)^ipcrm: [1-9][0-9]*: permission denied$", expected[1], result.stdout)
        # Preserve the octal key diagnostic: the substitution only matches decimal IDs.
        assert output.splitlines() == expected, (image, output, expected)

print("POSIX ipcrm passed IPC ownership and attachment checks in both guest profiles")
