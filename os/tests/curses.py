"""Exercise the Curses C ABI through the guest POSIX console."""
from io import BytesIO
from pathlib import Path
import select
import struct
import subprocess
import sys
import tarfile
import time


def wait_for(process, output, marker):
    deadline = time.monotonic() + 10
    while marker not in output:
        remaining = deadline - time.monotonic()
        assert remaining > 0 and select.select([process.stdout], [], [], remaining)[0], output
        data = process.stdout.read(4096)
        assert data, (output, process.stderr.read())
        output.extend(data)


def create_archive(path):
    directory = "usr/share/terminfo"
    names = b"vt510-test|Curses test entry\0"
    clear = b"fixture clear\0"
    strings = clear + b"\x1b[%i%p1%02d;%p2%dH$<1/>\0"
    header = struct.pack("<6h", 0o432, len(names), 2, 1, 11, len(strings))
    prefix = header + names + b"\0\x01"
    prefix += bytes(len(prefix) % 2)
    offsets = [-1] * 11
    offsets[5], offsets[10] = 0, len(clear)
    legacy = prefix + struct.pack("<12h", 93, *offsets) + strings
    offsets[5] = len(strings)
    invalid = prefix + struct.pack("<12h", 93, *offsets) + strings
    names = b"term-wide|Wide number entry\0"
    wide = struct.pack("<6h", 0o1036, len(names), 0, 14, 0, 0) + names
    wide += bytes(len(wide) % 2)
    wide += struct.pack("<14i", *([-1] * 13), 65536)
    with tarfile.open(path, "w", format=tarfile.USTAR_FORMAT) as archive:
        for folder in ("usr", "usr/share", directory, f"{directory}/v", f"{directory}/74"):
            entry = tarfile.TarInfo(folder)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        for file, data in [("v/vt510-test", legacy), ("v/v-invalid", invalid), ("74/term-wide", wide)]:
            entry = tarfile.TarInfo(f"{directory}/{file}")
            entry.size, entry.mode = len(data), 0o644
            archive.addfile(entry, BytesIO(data))


emulator, *images = sys.argv[1:]
for image in images:
    archive = Path(image).with_suffix(".ustar")
    create_archive(archive)
    with subprocess.Popen(
        [emulator, "run", image, "35000000", "--ram-mib", "16", "--console", "--disk-ro", archive],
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
            assert b"\x1b[05;18H" in output and b"$<1/>" not in output, output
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
print("Guest Curses loaded terminfo over 9P and handled windows, VT510 keypad, Escape and termios")
