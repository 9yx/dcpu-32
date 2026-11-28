"""Exercise paired local stream sockets on DCPU-32 in both boot profiles."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    result = subprocess.run(
        [emulator, "run", image, "30000000", "--ram-mib", "16", "--console"],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=16,
    )
    assert result.returncode == 0, result
    assert result.stdout == b"socketpair ok\nconsole: stopped\n", result
print("POSIX socketpair and shutdown passed with duplex bulk I/O, readiness, signals and descriptor sharing")
