"""Exercise named pipe streams through both POSIX filesystem profiles."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    for cache in ([], ["--no-cache"]):
        result = subprocess.run(
            [emulator, "run", image, "50000000", "--ram-mib", "32", *cache],
            capture_output=True,
        )
        assert result.returncode == 0, result
        assert result.stdout == b"FIFO ok\nconsole: stopped\n", result
        assert b"Halted " in result.stderr, result
print("named FIFO passed with rendezvous, independent status flags, signal handling and EOF")
