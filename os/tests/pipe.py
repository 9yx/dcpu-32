"""Exercise an anonymous channel between actual DCPU-32 processes."""
import subprocess
import sys

emulator, image = sys.argv[1:]
# This probe includes multiple fork and signal round trips. Both kernel
# receive ABIs can complete successfully after the former 40M-step limit.
step_limit = "64000000"
for cache in ([], ["--no-cache"]):
    result = subprocess.run(
        [emulator, "run", image, step_limit, "--ram-mib", "16", *cache],
        capture_output=True,
    )
    assert result.returncode == 0, result
    assert result.stdout == (
        b"pipe read, backpressure and atomic writes ok\nconsole: stopped\n"
    ), result
    assert b"Halted " in result.stderr, result
print("pipe passed with blocking I/O, EAGAIN, EINTR, SA_RESTART, partial writes, EOF and SIGPIPE/SIGKILL")
