"""Check guest synchronization and open-file status flags across both profiles."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    result = subprocess.run(
        [emulator, "run", image, "30000000", "--ram-mib", "32", "--console"],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=16,
    )
    assert result.returncode == 0, result
    assert result.stdout == b"sync ok\nconsole: stopped\n", result
print("POSIX fsync, fdatasync and synchronized reads and writes passed")
