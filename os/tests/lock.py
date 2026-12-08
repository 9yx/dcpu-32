"""Run the process and OFD record-lock scenarios on the DCPU-32 guest."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    result = subprocess.run(
        [emulator, "run", image, "30000000", "--ram-mib", "32", "--console"],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=16,
    )
    assert result.returncode == 0, result
    assert result.stdout == b"record locks ok\nconsole: stopped\n", result
print("POSIX process and OFD record locks passed with close, fork, signal cancellation and deadlock")
