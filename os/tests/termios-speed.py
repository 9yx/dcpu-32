"""Verify virtual-console rates, legacy wire compatibility and B0 I/O."""
import select
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    with subprocess.Popen(
        [emulator, "run", image, "30000000", "--ram-mib", "16", "--console"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            for expected in (b"termios baseline ok\n", b"termios B0 ready\n"):
                assert select.select([process.stdout], [], [], 6)[0], image
                marker = process.stdout.readline()
                assert marker == expected, (image, marker)
            output, error = process.communicate(b"q", timeout=8)
            assert process.returncode == 0, error
            assert output == b"termios speeds ok\nconsole: stopped\n", (image, output, error)
        finally:
            if process.poll() is None:
                process.kill()
print("Termios speed staging, legacy traffic and modemless B0 passed")
