"""Verify guest IPC reports, permissions, and removed shared-memory lifetimes."""
from io import BytesIO
from pathlib import Path
import re
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
expected = b"""$ ipcs-probe
empty
REPORT
Message Queue facility not in system.
Shared Memory facility not in system.
Semaphore facility not in system.
all
REPORT
T ID KEY MODE OWNER GROUP CREATOR CGROUP CBYTES QNUM QBYTES LSPID LRPID STIME RTIME CTIME
Message Queues:
q 1 0x7b -Rrw-r--r-- root root root root 3 1 16384 PID 0 TIME no-entry TIME
q 2 0x3c --rw------- root root root root 0 0 16384 0 0 no-entry no-entry TIME
T ID KEY MODE OWNER GROUP CREATOR CGROUP NATTCH SEGSZ CPID LPID ATIME DTIME CTIME
Shared Memory:
m 1 0xfffffffe --rw------- root root root root 1 4096 PID PID TIME TIME TIME
T ID KEY MODE OWNER GROUP CREATOR CGROUP NSEMS OTIME CTIME
Semaphores:
s 1 0x2d --ra------- root root root root 2 TIME TIME
unprivileged
REPORT
T ID KEY MODE OWNER GROUP
Message Queues:
q 1 0x7b -Rrw-r--r-- root root
T ID KEY MODE OWNER GROUP
Shared Memory:
T ID KEY MODE OWNER GROUP
Semaphores:
removed but attached
REPORT
T ID KEY MODE OWNER GROUP NATTCH SEGSZ
Shared Memory:
m 1 0x0 --rw------- root root 1 4096
detached
REPORT
T ID KEY MODE OWNER GROUP
Shared Memory:
ipcs: usage: ipcs [-qms] [-a|-bcopt]
ipcs probe passed
$ exit
console: stopped
"""
pattern = (
    re.escape(expected.replace(b"REPORT", b"@DATE@").replace(b" PID", b" @PID@").replace(b" TIME", b" @TIME@"))
    .replace(b"@DATE@", rb"IPC status from POSIX service as of [A-Z][a-z]{2} [A-Z][a-z]{2} +\d{1,2} \d{2}:\d{2}:\d{2} UTC \d{4}")
    .replace(b"@TIME@", rb"\d{1,2}:\d{2}:\d{2}")
    .replace(b"@PID@", rb"[1-9]\d*")
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    work = Path(directory)
    volume = work / "ipcs.ustar"
    events = work / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for directory in ("bin", "etc"):
            entry = tarfile.TarInfo(directory)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        for name in ("sh", "ipcs", "ipcs-probe", "ipcrm"):
            data = (Path(binaries) / name).read_bytes()
            add(archive, f"bin/{name}", data, 0o755)
        add(archive, "etc/passwd", b"root:x:0:0:root:/:/bin/sh\n")
        add(archive, "etc/group", b"root:x:0:\n")
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"ipcs-probe\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr)
        assert re.fullmatch(pattern, result.stdout), (image, result.stdout, expected)

print("POSIX ipcs verified live and removed System V objects, visibility and report fields in both profiles")
