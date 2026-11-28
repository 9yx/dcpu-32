"""Exercise the interactive shell's foreground pipeline through a live terminal."""
import os
from pathlib import Path
import pty
import re
import select
import subprocess
import sys
import tarfile
import tempfile
import time


emulator, direct, ninep, binaries = sys.argv[1:]
group_report = re.compile(rb"G=([1-9][0-9]*)\r?\n")


def receive(master, predicate):
    captured = b""
    expires = time.monotonic() + 8
    while not predicate(captured):
        remaining = expires - time.monotonic()
        assert remaining > 0, captured
        readable, _, _ = select.select([master], [], [], remaining)
        assert readable, captured
        captured += os.read(master, 1024)
    return captured


def prompt(master):
    return receive(master, lambda data: b"$ " in data)


def run(image, archive, check_fork_failure):
    master, slave = pty.openpty()
    command = [
        emulator, "run", image, "150000000", "--ram-mib", "16",
        "--console", "--disk-ro", str(archive),
    ]
    try:
        with subprocess.Popen(command, stdin=slave, stdout=slave, stderr=subprocess.PIPE) as guest:
            try:
                prompt(master)
                if check_fork_failure:
                    os.write(master, b"pwd >/tmp/guard\n")
                    prompt(master)
                    # The archive server occupies a task slot in the 9P image.
                    os.write(master, b": | : | : | : | : | : >/tmp/guard\n")
                    failure = prompt(master)
                    assert b"cannot create process" in failure, failure
                    os.write(master, b"cat /tmp/guard\n")
                    preserved = prompt(master)
                    assert b"\r\n/\r\n$ " in preserved, preserved

                os.write(master, b"job-probe | job-probe\n")
                ready = receive(master, lambda data: len(group_report.findall(data)) >= 2)
                groups = group_report.findall(ready)
                assert len(groups) == 2 and groups[0] == groups[1], ready
                os.write(master, b"\x03")
                prompt(master)
                os.write(master, b"job-probe $?\n")
                status = prompt(master)
                assert b"status=130" in status, status
                os.write(master, b"exit 0\n")
                assert guest.wait(timeout=5) == 0, guest.stderr.read()
            finally:
                if guest.poll() is None:
                    guest.kill()
                    guest.wait()
    finally:
        os.close(slave)
        os.close(master)


def uart_bytes(step, data):
    return "".join(f"{step} rx {byte}\n" for byte in data)


def interrupt_during_launch(image, archive, events):
    command = b"job-probe started | job-probe started\n"
    initial = uart_bytes(0, command)
    events.write_text(initial)
    args = [
        image, "3000000", "--ram-mib", "16",
        "--disk-ro", str(archive), "--events", str(events),
    ]
    handoff = None
    release = None
    previous = None
    with subprocess.Popen([emulator, "trace", *args], stdout=subprocess.PIPE) as trace:
        for step, line in enumerate(trace.stdout):
            current = line.split(maxsplit=16)
            if current[1] == b"1" and previous and previous[1] == b"0":
                # A/B/EX in the last user frame hold endpoint, message, trap.
                # The shell sends TCSETPGRP to POSIX, then asks SIGPENDING.
                if previous[15] == b"1" and previous[4:6] == [b"2", b"68"] and handoff is None:
                    handoff = step
                if previous[15] == b"21" and handoff is not None and release is None:
                    release = step
            previous = current
        assert trace.wait() == 0
    assert handoff is not None and release is not None and handoff < release
    for step in (handoff, release):
        events.write_text(initial + uart_bytes(step, b"\x03"))
        result = subprocess.run([emulator, "run", *args], capture_output=True)
        assert b"Waiting " in result.stderr, result
        assert result.stdout == b"$ " + command + b"$ ", result


with tempfile.TemporaryDirectory() as tmp:
    archive = Path(tmp) / "job-tools.ustar"
    with tarfile.open(archive, "w", format=tarfile.USTAR_FORMAT) as disk:
        directory = tarfile.TarInfo("bin")
        directory.type = tarfile.DIRTYPE
        directory.mode = 0o755
        disk.addfile(directory)
        for name in ("cat", "job-probe"):
            binary = Path(binaries) / name
            entry = disk.gettarinfo(binary, arcname=f"bin/{name}")
            entry.mode = 0o755
            with binary.open("rb") as source:
                disk.addfile(entry, source)
    interrupt_during_launch(direct, archive, Path(tmp) / "uart.events")
    run(direct, archive, False)
    run(ninep, archive, True)
print("Foreground pipeline, Ctrl+C handoff races, status 130 and partial-fork rollback passed")
