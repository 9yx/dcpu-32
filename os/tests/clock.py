"""Run guest sleeps on the board clock with live timer interrupts."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    result = subprocess.run(
        [emulator, "run", image, "30000000", "--ram-mib", "16", "--console", "--rtc-us", "1700000000000123"],
        stdin=subprocess.DEVNULL,
        capture_output=True,
        timeout=15,
    )
    assert result.returncode == 0, result
    assert result.stdout == b"clock ok\nconsole: stopped\n", result
print("POSIX monotonic and realtime clocks, clock setting, alarm, idle wakeup and signal interruption passed")
