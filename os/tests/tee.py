#!/usr/bin/env python3
"""Exercise the POSIX tee command with both DCPU-32 filesystem profiles."""
from io import BytesIO
import os
from pathlib import Path
import select
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
from time import monotonic


COPY = b"""
tee </line || exit 1
test "$(cat /payload | tee /tmp/a /tmp/b | wc -c)" -eq 12800 || exit 2
test "$(wc -c </tmp/a)" -eq 12800 && test "$(wc -c </tmp/b)" -eq 12800 || exit 3
tee /tmp/a </line >/tmp/output || exit 4
tee -ai /tmp/a </line >>/tmp/output || exit 5
test "$(wc -l </tmp/a)" -eq 2 && test "$(wc -l </tmp/output)" -eq 2 || exit 6
(cd /tmp && tee -- - </line >/tmp/output) || exit 7
test "$(cat /tmp/-)" = line || exit 8
tee /missing/file /tmp/b </line >/tmp/output
test "$?" -eq 1 && test "$(cat /tmp/b)" = line && test "$(cat /tmp/output)" = line || exit 9
cat /full >/tmp/full || exit 10
test "$(wc -c </tmp/full)" -eq 65536 || exit 11
tee -a /tmp/full /tmp/b </line >/tmp/output
test "$?" -eq 1 && test "$(wc -c </tmp/full)" -eq 65536 || exit 12
test "$(wc -l </tmp/b)" -eq 2 && test "$(cat /tmp/output)" = line || exit 13
tee /tmp/closed </line 1>&-
test "$?" -eq 1 && test "$(cat /tmp/closed)" = line || exit 14
tee -x </line
test "$?" -eq 1
"""

MANY = b"""
tee /tmp/a /tmp/b /tmp/c /tmp/d /tmp/e /tmp/f /tmp/g /tmp/h /tmp/i /tmp/j /tmp/k /tmp/l /tmp/m </line || exit 1
for name in a b c d e f g h i j k l m; do
    test "$(cat /tmp/$name)" = line || exit 2
done
"""

BROKEN_FIFO = br"""
mkfifo /tmp/sink /tmp/input || exit 1
# Release the only reader before tee gets its first input.
( : </tmp/sink; printf 'fifo line\n' ) >/tmp/input &
reader=$!
tee /tmp/sink /tmp/copy </tmp/input
status=$?
wait "$reader" || exit 2
test "$status" -eq 1 && test "$(cat /tmp/copy)" = 'fifo line' || exit 3
( : </tmp/sink; printf 'stdout line\n' ) >/tmp/input &
reader=$!
tee /tmp/copy </tmp/input >/tmp/sink
status=$?
wait "$reader" || exit 4
test "$status" -eq 141 || exit 5
( : </tmp/sink; printf 'ignored line\n' ) >/tmp/input &
reader=$!
(trap '' PIPE; tee /tmp/copy </tmp/input >/tmp/sink)
status=$?
wait "$reader" || exit 6
test "$status" -eq 1 && test "$(cat /tmp/copy)" = 'ignored line' || exit 7
printf 'fifo recovered\n'
"""


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size = len(data)
    entry.mode = mode
    archive.addfile(entry, BytesIO(data))


def run(emulator, image, volume, events, commands):
    events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
    result = subprocess.run(
        [emulator, "run", image, "220000000", "--ram-mib", "16",
         "--disk-ro", volume, "--events", events],
        capture_output=True, timeout=30,
    )
    assert result.returncode == 0 and b"Halted " in result.stderr, result
    assert result.stdout.endswith(b"console: stopped\n"), result
    return result.stdout


def check_interrupt(emulator, image, volume):
    command = [emulator, "run", image, "220000000", "--ram-mib", "16",
               "--disk-ro", volume, "--console"]
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE) as guest:
        def send(data):
            guest.stdin.write(data)
            guest.stdin.flush()

        def receive(needle):
            data = b""
            deadline = monotonic() + 10
            while needle not in data:
                ready, _, _ = select.select([guest.stdout], [], [], max(deadline - monotonic(), 0))
                assert ready, (needle, data)
                chunk = os.read(guest.stdout.fileno(), 4096)
                assert chunk, (needle, data)
                data += chunk

        try:
            receive(b"$ ")
            send(b"tee /tmp/default\n")
            receive(b"tee /tmp/default\n")
            send(b"start\n")
            receive(b"start\nstart\n")
            send(b"\x03")
            receive(b"$ ")
            send(b"printf 'signal:%s\\n' \"$?\"\n")
            receive(b"signal:130\n$ ")

            send(b"tee -i /tmp/ignored\n")
            receive(b"tee -i /tmp/ignored\n")
            send(b"before\n")
            # The first line is echoed and forwarded while input is still open.
            receive(b"before\nbefore\n")
            send(b"\x03after\n")
            receive(b"after\nafter\n")
            send(b"\x04")
            receive(b"$ ")
            send(b"cat /tmp/ignored\n")
            receive(b"before\nafter\n$ ")
            send(b"exit\n")
            assert guest.wait(timeout=10) == 0
            assert b"console: stopped\n" in guest.stdout.read()
            assert b"Halted " in guest.stderr.read()
        finally:
            if guest.poll() is None:
                guest.kill()


def main():
    emulator, direct, ninep, binaries = sys.argv[1:]
    bins = Path(binaries)
    with TemporaryDirectory() as directory:
        volume = Path(directory) / "tee.ustar"
        events = Path(directory) / "uart.events"
        with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
            entry = tarfile.TarInfo("bin")
            entry.type = tarfile.DIRTYPE
            entry.mode = 0o755
            archive.addfile(entry)
            for name in ("tee", "sh", "cat", "wc", "test", "printf", "mkfifo"):
                add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
            add(archive, "line", b"line\n")
            add(archive, "payload", bytes(range(256)) * 50)
            add(archive, "full", b"x" * 65536)
            add(archive, "copy", COPY)
            add(archive, "many", MANY)
            add(archive, "broken-fifo", BROKEN_FIFO)

        for image in direct, ninep:
            for script in b"copy", b"many":
                commands = b"sh /" + script + b"\nprintf 'result:%s\\n' \"$?\"\nexit\n"
                output = run(emulator, image, volume, events, commands)
                assert b"\nline\n" in output and b"\nresult:0\n" in output, output
                if script == b"copy":
                    for problem in (
                        b"tee: /missing/file: cannot open output\n",
                        b"tee: /tmp/full: cannot write output\n",
                        b"tee: cannot write stdout\n",
                        b"tee: -x: unknown option\n",
                    ):
                        assert problem in output, output

            output = run(emulator, image, volume, events,
                         b"sh /broken-fifo\nprintf 'result:%s\\n' \"$?\"\nexit\n")
            for expected in (b"\nfifo line\n", b"tee: /tmp/sink: cannot write output\n",
                             b"tee: cannot write stdout\n", b"\nfifo recovered\n", b"\nresult:0\n"):
                assert expected in output, output

            check_interrupt(emulator, image, volume)

    print("POSIX tee passed with direct and 9P filesystem services")


if __name__ == "__main__":
    main()
