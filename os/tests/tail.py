"""Verify suffixes and descriptor following in both DCPU-32 boot profiles."""
from io import BytesIO
import os
from pathlib import Path
import pty
import select
from subprocess import Popen, PIPE, run
import sys
import tarfile
from tempfile import TemporaryDirectory
from time import monotonic

emulator, direct, ninep, utility, fixture_bins = sys.argv[1:]
bins = Path(fixture_bins)
lines = b"".join(f"{line}\n".encode() for line in range(1, 13))
data = b"\x00\xffA\x80\nQ"
long_line = b"x" * 8300
long_text = b"start\n" + long_line + b"\nend"
reverse_text = b"first\n\n" + long_line + b"\nlast\n"
usage = b"tail: usage: tail [-f] [-c number|-n number] [file] or tail -r [-n number] [file]\n"
cases = [
    (b"tail /lines", b"".join(lines.splitlines(keepends=True)[-10:]), 0),
    (b"tail -n1 /long", b"end", 0),
    (b"tail -n -2 /long", long_line + b"\nend", 0),
    (b"tail -c4 /bytes", data[-4:], 0),
    (b"tail -c+2 /bytes", data[1:], 0),
    (b"tail -n +3 /lines", b"".join(lines.splitlines(keepends=True)[2:]), 0),
    (b"cat /long | tail -n 2", long_line + b"\nend", 0),
    (b"cat /lines | tail -n 2", b"11\n12\n", 0),
    (b"cat /bytes | tail -c -4", data[-4:], 0),
    (b"cat /bytes | tail -c 0", b"", 0),
    (b"cat /lines | tail -f -n 1", b"12\n", 0),
    (b"(head -c 4; tail -c 100) </bytes", data, 0),
    (b"tail -n 1 /empty", b"", 0),
    (b"tail -r /lines", b"".join(reversed(lines.splitlines(keepends=True))), 0),
    (b"tail -n2 -r /lines", b"12\n11\n", 0),
    (b"tail -rn4 /reverse", b"last\n" + long_line + b"\n\nfirst\n", 0),
    (b"cat /reverse | tail -rn3", b"last\n" + long_line + b"\n\n", 0),
    (b"cat /lines | tail -r", b"".join(reversed(lines.splitlines(keepends=True))), 0),
    (b"(head -n 10; tail -r) </lines", b"".join(lines.splitlines(keepends=True)[:10]) + b"12\n11\n", 0),
    (b"tail -r /empty", b"", 0),
    (b"tail -rn0 /lines", b"", 0),
    (b"tail -r -n +2 /lines", usage, 2),
    (b"tail -n -2 -r /lines", usage, 2),
    (b"tail -rf /lines", usage, 2),
    (b"tail -rc1 /lines", usage, 2),
    (b"tail -c +0 /bytes", usage, 2),
    (b"tail /missing", b"tail: /missing: cannot read input\n", 1),
]


def add(archive, name, contents, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size = len(contents)
    entry.mode = mode
    archive.addfile(entry, BytesIO(contents))


def receive(master, *markers):
    output = b""
    deadline = monotonic() + 10
    while not all(marker in output for marker in markers):
        remaining = deadline - monotonic()
        assert remaining > 0 and select.select([master], [], [], remaining)[0], output
        output += os.read(master, 4096)
    return output


def check_follow(image, volume):
    master, slave = pty.openpty()
    arguments = [emulator, "run", image, "350000000", "--ram-mib", "32",
                 "--console", "--disk-ro", volume]
    try:
        with Popen(arguments, stdin=slave, stdout=slave, stderr=PIPE) as guest:
            try:
                receive(master, b"$ ")
                os.write(master, b"echo first >/tmp/log; tail -n1 -f /tmp/log &\n")
                receive(master, b"$ ", b"first\r\n")
                os.write(master, b"echo more >>/tmp/log\n")
                receive(master, b"$ ", b"more\r\n")
                os.write(master, b"job-probe kill $!\n")
                receive(master, b"$ ")

                os.write(master, b"mkfifo /tmp/f; tail -n1 -f /tmp/f &\n")
                receive(master, b"$ ")
                os.write(master, b"echo first-fifo >/tmp/f\n")
                receive(master, b"$ ", b"first-fifo\r\n")
                os.write(master, b"echo more-fifo >/tmp/f\n")
                receive(master, b"$ ", b"more-fifo\r\n")
                os.write(master, b"job-probe kill $!\n")
                receive(master, b"$ ")
                os.write(master, b"exit 0\n")
                _, error = guest.communicate(timeout=10)
                assert guest.returncode == 0 and b"Halted " in error, error
            finally:
                if guest.poll() is None:
                    guest.kill()
    finally:
        os.close(slave)
        os.close(master)


with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "tail.ustar"
    events = directory / "uart.events"
    script = b"".join(command + b"\nprintf '\\nstatus:%s\\n' \"$?\"\n"
                      for command, _, _ in cases)
    expected = b"$ . /checks\n" + b"".join(
        contents + f"\nstatus:{status}\n".encode() for _, contents, status in cases
    ) + b"$ exit 0\nconsole: stopped\n"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        add(archive, "bin/tail", Path(utility).read_bytes(), 0o755)
        for name in ("cat", "echo", "head", "job-probe", "mkfifo", "printf"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        for name, contents in (("lines", lines), ("long", long_text), ("reverse", reverse_text), ("bytes", data),
                               ("empty", b""), ("checks", script)):
            add(archive, name, contents)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in (direct, ninep):
        result = run([emulator, "run", image, "450000000", "--ram-mib", "32",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, (
            image, result.stdout[-800:], result.stderr,
        )
        assert result.stdout == expected, (image, result.stdout[-800:], result.stderr)
        check_follow(image, volume)

print("tail handles suffixes and follows regular files and named FIFOs in both profiles")
