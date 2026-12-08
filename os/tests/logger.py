"""Verify logger records through the POSIX service and both console adapters."""
from io import BytesIO
from pathlib import Path
import re
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = br"""logger -- 'literal %m' '' tail >/tmp/logger-out 2>/tmp/logger-err
test ! -s /tmp/logger-out && test ! -s /tmp/logger-err
printf 'descriptors:%s\n' "$?"
logger -pfacility.invalid unreachable
printf 'invalid:%s\n' "$?"
logger -p user.info -t file -f /messages
logger -t long -f /long
printf 'stdin first\n\nstdin next' | logger -f - -t pipe
logger -f /missing command operands
logger -f /missing
printf 'missing:%s\n' "$?"
sh -c 'exec logger -itworker -plocal7.debug background' &
child=$!
wait "$child"
printf 'pid:%s\n' "$child"
logger -p local0.emerg tag0
logger -p local1.alert tag1
logger -p local2.crit tag2
logger -p local3.err tag3
logger -p local4.warning tag4
logger -p local5.notice tag5
logger -p local6.info tag6
"""

expected = br"""$ sh /checks
<13> UTC logger: literal %m  tail
descriptors:0
logger: facility.invalid: invalid priority
invalid:1
<14> UTC file: one\x09tab\x1b
<14> UTC file: two
LONG
<13> UTC pipe: stdin first
<13> UTC pipe: stdin next
<13> UTC logger: command operands
logger: /missing: cannot read messages
missing:1
<191> UTC worker[PID]: background
pid:PID
<128> UTC logger: tag0
<137> UTC logger: tag1
<146> UTC logger: tag2
<155> UTC logger: tag3
<164> UTC logger: tag4
<173> UTC logger: tag5
<182> UTC logger: tag6
$ exit
console: stopped
""".replace(b"LONG", b"<13> UTC long: " + b"x" * 992)

timestamp = re.compile(rb"^(<[0-9]+>)\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ ", re.M)
pid = re.compile(rb"^<191> UTC worker\[([1-9][0-9]*)\]: background\npid:\1$", re.M)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "logger.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "logger", "printf"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        add(archive, "messages", b"one\ttab\x1b\n\ntwo\n")
        add(archive, "long", b"x" * 1400 + b"\n")
        add(archive, "checks", script)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        normalized = timestamp.sub(rb"\1 UTC ", result.stdout)
        normalized, count = pid.subn(b"<191> UTC worker[PID]: background\npid:PID", normalized)
        assert count == 1 and normalized == expected, (image, result.stdout, normalized, expected)

print("POSIX logger passed record, priority, input and process ID checks in both profiles")
