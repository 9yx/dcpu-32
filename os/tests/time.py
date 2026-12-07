"""Run time through guest exec, wait and both filesystem profiles."""
import io
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile

emulator, binaries, *images = sys.argv[1:]
checks = br"""command -V times
times >/tmp/cpu && /bin/cat /tmp/cpu
command times bad
/bin/printf 'invalid=%s\n' "$?"
command times >&-
/bin/printf 'closed=%s\n' "$?"
MODE=kept PATH=/tools /bin/time -p -- timed -q 'two words' >/tmp/result 2>/tmp/timing
/bin/printf 'status=%s\n' "$?"
/bin/cat /tmp/result /tmp/timing
LANG=ru_RU.UTF-8 LC_ALL=C LC_NUMERIC=ru_RU.UTF-8 /bin/time -p /bin/sh -c :
LANG=C LC_ALL= LC_NUMERIC=ru_RU.UTF-8 /bin/time -p /bin/sh -c :
LC_ALL=C /bin/localedef -i /numeric /tmp/time-locale >/tmp/localedef || exit 98
LC_ALL= LOCPATH=/tmp LC_NUMERIC=time-locale /bin/time -p /bin/sh -c :
/bin/time /missing 2>/tmp/error
/bin/printf 'status=%s\n' "$?"
/bin/cat /tmp/error
/bin/time -p /blocked 2>/tmp/error
/bin/printf 'status=%s\n' "$?"
/bin/cat /tmp/error
/bin/time -z /blocked
/bin/printf 'status=%s\n' "$?"
/bin/time /bin/sh -c 'exit 19' 2>&-
/bin/printf 'status=%s\n' "$?"
"""
timed = b"""case "$MODE:$1:$2" in
  'kept:-q:two words') /bin/cat /payload; exit 37 ;;
esac
exit 99
"""
report = rb"real [0-9]+\.[0-9]{6}\nuser [0-9]+\.[0-9]{6}\nsys [0-9]+\.[0-9]{6}\n"
expected = (
    rb"\$ sh /checks\ntimes is a special shell builtin\n"
    + (rb"[0-9]+m[0-5]?[0-9]\.[0-9]{6}s [0-9]+m[0-5]?[0-9]\.[0-9]{6}s\n" * 2)
    + rb"times: usage: times\ninvalid=2\ntimes: cannot write stdout\nclosed=1\nstatus=37\nchild output\n" + report
    + report + report.replace(rb"\.", b",") + report.replace(rb"\.", b":")
    + rb"status=127\ntime: /missing: not found\n" + report
    + rb"status=126\ntime: /blocked: cannot execute\n" + report
    + rb"time: -z: invalid option\nstatus=2\nstatus=19\n\$ exit\nconsole: stopped\n"
)

with tempfile.TemporaryDirectory() as tmp:
    volume = Path(tmp) / "time.ustar"
    events = Path(tmp) / "uart.events"
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as disk:
        for directory in ("bin", "tools"):
            entry = tarfile.TarInfo(directory)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            disk.addfile(entry)
        for name in ("sh", "time", "cat", "printf", "localedef"):
            path = Path(binaries) / name
            entry = disk.gettarinfo(path, arcname=f"bin/{name}")
            entry.mode = 0o755
            with path.open("rb") as source:
                disk.addfile(entry, source)
        for name, data, mode in (
            ("checks", checks, 0o644), ("tools/timed", timed, 0o755),
            ("payload", b"child output\n", 0o644), ("blocked", b"exit 99\n", 0o644),
            ("numeric", b'LC_NUMERIC\ndecimal_point ":"\nthousands_sep ""\ngrouping -1\nEND LC_NUMERIC\n', 0o644),
        ):
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), mode
            disk.addfile(entry, io.BytesIO(data))
    for image in images:
        result = subprocess.run(
            [emulator, "run", image, "110000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events],
            capture_output=True, timeout=25,
        )
        assert result.returncode == 0, result
        assert re.fullmatch(expected, result.stdout), result
print("POSIX time passed with PATH, locale, stderr, and command status")
