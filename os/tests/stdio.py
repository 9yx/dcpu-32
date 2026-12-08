"""Check guest C stdio with the shell and file utilities on the root volume."""
import subprocess
import sys

emulator, volume, *images = sys.argv[1:]
for image in images:
    # The full stdio probe, including thread cancellation, can exceed
    # 160 million guest steps with the 9P archive server.
    result = subprocess.run(
        [emulator, "run", image, "200000000", "--ram-mib", "32", "--disk-ro", volume],
        capture_output=True, timeout=30,
    )
    assert result.returncode == 0, (image, result)
    assert result.stdout == b"stdio ok\nconsole: stopped\n", (image, result)
    assert b"Halted " in result.stderr, (image, result)
print("POSIX stdio passed in both boot profiles")
