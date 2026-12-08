"""Run guest sleeps on the board clock with live timer interrupts."""
from io import BytesIO
from pathlib import Path
from struct import pack
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, *images = sys.argv[1:]
# At 2020-09-13 12:26:40 UTC the standard offset falls from +01:00 to +00:00.
zone = b"TZif" + bytes(16) + pack(">6I", 0, 0, 0, 1, 2, 8)
zone += pack(">iB", 1_600_000_000, 1)
zone += pack(">iBBiBB", 3600, 0, 0, 0, 0, 4) + b"OLD\0NEW\0"
with TemporaryDirectory() as temporary:
    volume = Path(temporary) / "clock.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for path in ("usr", "usr/share", "usr/share/zoneinfo"):
            directory = tarfile.TarInfo(path)
            directory.type, directory.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(directory)
        info = tarfile.TarInfo("usr/share/zoneinfo/getdate-transition")
        info.size = len(zone)
        archive.addfile(info, BytesIO(zone))
    for image in images:
        result = subprocess.run(
            # The CPU-limit checks run busy processes for two seconds on the board clock.
            [emulator, "run", image, "1000000000", "--ram-mib", "32", "--console",
             "--rtc-us", "1700000000000123", "--disk-ro", volume],
            stdin=subprocess.DEVNULL,
            capture_output=True,
            timeout=15,
        )
        assert result.returncode == 0, result
        assert result.stdout == b"clock ok\nconsole: stopped\n", result
print("POSIX clocks, CPU accounting, CPU limits, nice values, CPU shares and idle wakeup passed")
