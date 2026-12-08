"""Exercise an anonymous channel between actual DCPU-32 processes."""
import subprocess
import sys

emulator, image = sys.argv[1:]
# The fork and signal round trips take up to 104M steps on the current profiles.
step_limit = "130000000"
for cache in ([], ["--no-cache"]):
    result = subprocess.run(
        [emulator, "run", image, step_limit, "--ram-mib", "32", *cache],
        capture_output=True,
    )
    assert result.returncode == 0, result
    assert result.stdout == (
        b"pipe read, backpressure and atomic writes ok\nconsole: stopped\n"
    ), result
    assert b"Halted " in result.stderr, result
print("pipe passed with blocking I/O, EAGAIN, EINTR, SA_RESTART, partial writes, EOF and SIGPIPE/SIGKILL")
