"""Exercise unnamed and named POSIX semaphores in both boot profiles."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    result = subprocess.run(
        [emulator, "run", image, "450000000", "--ram-mib", "32", "--console"],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
    )
    assert result.returncode == 0, result
    assert b"Halted " in result.stderr, result
    assert result.stdout == b"POSIX semaphores ok\nconsole: stopped\n", result
print("POSIX semaphore timing, shared wakeups, named lifetime, capacity and atomic creation passed")
