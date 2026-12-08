"""Run the guest signal-wait probe with timer ticks for the child sender."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    result = subprocess.run(
        [emulator, "run", image, "30000000", "--ram-mib", "32", "--console"],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=15,
    )
    assert result.returncode == 0, result
    assert result.stdout == b"signal wait ok\nconsole: stopped\n", result
print("POSIX sigsuspend, pause and sigwait passed with synchronous acceptance and asynchronous delivery")
