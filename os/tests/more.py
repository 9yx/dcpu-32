"""Exercise the POSIX pager over the guest terminal and file services."""
import errno
from io import BytesIO
import os
from pathlib import Path
import pty
import select
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
import time

emulator, direct, ninep, binaries = sys.argv[1:]


def receive(master, marker):
    data = bytearray()
    end = time.monotonic() + 10
    while marker not in data:
        remaining = end - time.monotonic()
        if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
            raise AssertionError((marker, bytes(data)))
        try:
            block = os.read(master, 4096)
        except OSError as error:
            if error.errno == errno.EIO:
                raise AssertionError((marker, bytes(data))) from error
            raise
        assert block, (marker, bytes(data))
        data.extend(block)
    return bytes(data)


def send(master, command, marker):
    os.write(master, command)
    return receive(master, marker)


def verify(image, volume):
    master, slave = pty.openpty()
    guest = subprocess.Popen(
        [emulator, "run", image, "260000000", "--ram-mib", "16",
         "--console", "--disk-ro", volume], stdin=slave, stdout=slave, stderr=subprocess.PIPE,
    )
    os.close(slave)
    try:
        receive(master, b"$ ")
        filtered = send(master, b"sh /filter\n", b"$ ")
        assert b"more filter passed\r\n" in filtered, filtered

        first = send(master, b"more -n3 /pages /other\n", b"/pages: ")
        assert b"alpha\r\nbeta\r\n" in first, first
        after_page = send(master, b" ", b"/pages: ")
        assert b"gamma\r\ndelta\r\n" in after_page, after_page
        after_search = send(master, b"/^last\n", b"/pages (END) (next: /other): ")
        assert b"last\r\nomega\r\n" in after_search, after_search
        other = send(master, b" ", b"/other (END): ")
        assert b"other\r\n" in other, other
        previous = send(master, b":p", b"/pages: ")
        assert b"alpha\r\nbeta\r\n" in previous, previous
        send(master, b"q", b"$ ")

        positioned = send(master, b'MORE=-n3 more -i -p "/^GAMMA" /pages\n', b"/pages: ")
        assert b"gamma\r\ndelta\r\n" in positioned and b"alpha\r\n" not in positioned, positioned
        send(master, b"q", b"$ ")

        # The producer holds its pipe open while waiting for a writer on another FIFO.
        send(master, b"mkfifo /tmp/more-release\n", b"$ ")
        streamed = send(master, b"(printf 'pipe-one\\npipe-two\\n'; read x </tmp/more-release) | more -n3\n", b"-: ")
        assert b"pipe-one\r\npipe-two\r\n" in streamed, streamed
        send(master, b"\x03", b"$ ")
        os.write(master, b"exit 0\n")
        _, errors = guest.communicate(timeout=10)
        assert guest.returncode == 0 and b"Halted " in errors, (guest.returncode, errors)
    finally:
        if guest.poll() is None:
            guest.kill()
            guest.communicate(timeout=5)
        os.close(master)


with TemporaryDirectory() as temporary:
    volume = str(Path(temporary) / "more.ustar")
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        files = [(f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
                 for name in ("sh", "more", "cat", "cmp", "printf", "mkfifo")]
        files += [
            ("filter", br"""set -e
more /plain - </suffix >/tmp/unchanged
cmp /tmp/unchanged /all
more -sn2 -p invalid /plain - </suffix >/tmp/squeezed
cmp /tmp/squeezed /expected
printf 'more filter passed\n'
""", 0o644),
            ("plain", b"first\n\n\nmiddle\r\n", 0o644),
            ("suffix", b"\n\nlast", 0o644),
            ("all", b"first\n\n\nmiddle\r\n\n\nlast", 0o644),
            ("expected", b"first\n\nmiddle\r\n\nlast", 0o644),
            ("pages", b"alpha\nbeta\ngamma\ndelta\nlast\nomega\n", 0o644),
            ("other", b"other\n", 0o644),
        ]
        for name, data, mode in files:
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), mode
            archive.addfile(entry, BytesIO(data))
    for image in direct, ninep:
        verify(image, volume)
print("Guest more passed for files, non-terminal stdout, and a live pipe in both filesystem profiles")
