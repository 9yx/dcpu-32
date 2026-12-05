"""Exercise the Curses C ABI through the guest POSIX console."""
import select
import subprocess
import sys
import time

emulator, *images = sys.argv[1:]
for image in images:
    with subprocess.Popen(
        [emulator, "run", image, "35000000", "--ram-mib", "16", "--console"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            output = bytearray()
            deadline = time.monotonic() + 10
            while b"READY" not in output:
                remaining = deadline - time.monotonic()
                assert remaining > 0 and select.select([process.stdout], [], [], remaining)[0], output
                data = process.stdout.read(4096)
                assert data, (output, process.stderr.read())
                output.extend(data)
            tail, errors = process.communicate(b"q", timeout=5)
            output.extend(tail)
            assert process.returncode == 0, (output, errors)
            assert output.count(b"\x1b[2J") == 1 and output.count(b"DCPU-32") == 1, output
            assert b"\x1b[3;4H\x1b[0;7mPress q" in output, output
            assert b"\x1b[3;4H\x1b[0;7mT\x1b[0m" in output, output
            assert output.count(b"\x1b[3;4H") == 2, output
            assert output.endswith(b"curses ok\nconsole: stopped\n"), output
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
print("Guest Curses presented separate windows, read a key and restored termios")
