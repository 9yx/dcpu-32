"""Exercise the Curses C ABI through the guest POSIX console."""
import select
import subprocess
import sys
import time


def wait_for(process, output, marker):
    deadline = time.monotonic() + 10
    while marker not in output:
        remaining = deadline - time.monotonic()
        assert remaining > 0 and select.select([process.stdout], [], [], remaining)[0], output
        data = process.stdout.read(4096)
        assert data, (output, process.stderr.read())
        output.extend(data)


emulator, *images = sys.argv[1:]
for image in images:
    with subprocess.Popen(
        [emulator, "run", image, "35000000", "--ram-mib", "16", "--console"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            output = bytearray()
            wait_for(process, output, b"READY")
            process.stdin.write(b"\x1b")
            time.sleep(0.2)  # notimeout() keeps the first key pending across this gap.
            process.stdin.write(b"OA\x1b[34~\x1b[99~\x1b")
            wait_for(process, output, b"OK")
            tail, errors = process.communicate(b"q", timeout=5)
            output.extend(tail)
            assert process.returncode == 0, (output, errors)
            assert output.count(b"\x1b[2J") == 1 and output.count(b"DCPU-32") == 1, output
            assert b"\x1b[3;4H\x1b[0;7mPress r" in output, output
            assert b"\x1b[3;10H\x1b[0;7mq\x1b[0m" in output, output
            assert output.count(b"\x1b[3;4H") == 1, output
            assert b"\x1b[?1h\x1b=" in output and b"\x1b[?1l\x1b>" in output, output
            assert output.endswith(b"curses ok\nconsole: stopped\n"), output
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
print("Guest Curses handled windows, VT510 keypad, Escape and termios")
