"""Check POSIX vector I/O through the real kernel and both filesystem profiles."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    result = subprocess.run(
        [emulator, "run", image, "30000000", "--ram-mib", "16", "--console"],
        input=b"abc\n", capture_output=True, timeout=16,
    )
    assert result.returncode == 0, result
    assert result.stdout == b"uio ok\nconsole: stopped\n", result
print("POSIX readv and writev passed with multi-window shared offsets, PIPE_BUF and grant failures")
