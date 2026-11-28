"""Run guest sleeps on the board clock with live timer interrupts."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    result = subprocess.run(
        [emulator, "run", image, "30000000", "--ram-mib", "16", "--console"],
        stdin=subprocess.DEVNULL,
        capture_output=True,
        timeout=15,
    )
    assert result.returncode == 0, result
    assert result.stdout == b"clock ok\nconsole: stopped\n", result
print("POSIX monotonic clocks, idle wakeup and signal interruption passed")
