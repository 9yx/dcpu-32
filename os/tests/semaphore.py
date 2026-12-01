"""Exercise unnamed and named POSIX semaphores in both boot profiles."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    result = subprocess.run(
        [emulator, "run", image, "30000000", "--ram-mib", "16", "--console"],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=16,
    )
    assert result.returncode == 0, result
    assert result.stdout == b"POSIX semaphores ok\nconsole: stopped\n", result
print("POSIX semaphore timing, shared wakeups, named lifetime and atomic creation passed")
