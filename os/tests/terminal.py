"""Supply an edited line in two bursts and observe the actual console output."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

emulator, image = sys.argv[1:]
first = b"ax\x7fb"
last = b"\rq\x04\x04z\nx"


def event_text(step, payload):
    return "".join(f"{step} rx {byte}\n" for byte in payload)


def run(mode, events, archive, *flags, check=True):
    return subprocess.run(
        [emulator, mode, image, "2500000", "--ram-mib", "16", "--disk-ro", str(archive),
         "--events", str(events), *flags],
        capture_output=True, check=check,
    )


with tempfile.TemporaryDirectory() as tmp:
    archive = Path(tmp) / "console.ustar"
    with tarfile.open(archive, "w", format=tarfile.USTAR_FORMAT) as fs:
        marker = tarfile.TarInfo("marker")
        marker.size = 1
        fs.addfile(marker, BytesIO(b"M"))
    events = Path(tmp) / "terminal.events"
    events.write_text(event_text(0, first))
    output = run("run", events, archive, check=False)
    assert output.returncode != 0 and output.stdout == b"ax\x08 \x08b", output
    trace = run("trace", events, archive).stdout.splitlines()
    assert trace and trace[-1].split()[1:4] == [b"1", b"0", b"1"], "incomplete line did not block"
    waiting_output = b"ax\x08 \x08b\nqz\nterminal ok\nx[ipc][signal][ipc][signal]"
    for step in (0, len(trace) - 8, len(trace)):
        prefix = event_text(0, first) + event_text(step, last)
        events.write_text(prefix)
        output = run("run", events, archive, check=False)
        assert output.returncode != 0 and output.stdout == waiting_output, output
        waiting = run("trace", events, archive).stdout.splitlines()
        assert waiting and waiting[-1].split()[1:4] == [b"1", b"0", b"1"]
        events.write_text(prefix + event_text(len(waiting), b"\r"))
        for flags in ([], ["--no-cache"]):
            output = run("run", events, archive, *flags, check=False)
            assert output.returncode == 0 and output.stdout == waiting_output + b"\nconsole: stopped\n", output
print("/dev/null, /dev/tty, /dev/console, canonical editing, EOF, EINTR and SA_RESTART passed")
