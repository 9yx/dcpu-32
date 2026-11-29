"""Exercise anonymous and named local stream sockets in both boot profiles."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    result = subprocess.run(
        [emulator, "run", image, "30000000", "--ram-mib", "16", "--console"],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=16,
    )
    assert result.returncode == 0, result
    assert result.stdout == b"socketpair and Unix sockets ok\nconsole: stopped\n", result
print("POSIX stream sockets passed with bulk I/O, pathname binding, connect deadlines and interruptible completion")
