"""Supply an edited line in two bursts and observe the actual console output."""
from pathlib import Path
import subprocess
import sys
import tempfile

emulator, image = sys.argv[1:]
first = b"ax\x7fb"
last = b"\rq\x04\x04z\n"


def event_text(step, payload):
    return "".join(f"{step} rx {byte}\n" for byte in payload)


def run(mode, events, *flags, check=True):
    return subprocess.run(
        [emulator, mode, image, "500000", "--ram-mib", "16", "--events", str(events), *flags],
        capture_output=True, check=check,
    )


with tempfile.TemporaryDirectory() as tmp:
    events = Path(tmp) / "terminal.events"
    events.write_text(event_text(0, first))
    output = run("run", events, check=False)
    assert output.returncode != 0 and output.stdout == b"ax\x08 \x08b", output
    trace = run("trace", events).stdout.splitlines()
    assert trace and trace[-1].split()[1:4] == [b"1", b"0", b"1"], "incomplete line did not block"
    for step in (0, len(trace)):
        events.write_text(event_text(0, first) + event_text(step, last))
        for flags in ([], ["--no-cache"]):
            output = run("run", events, *flags)
            assert output.stdout == b"ax\x08 \x08b\nqz\nterminal ok\nconsole: stopped\n", output
print("Canonical input, editing, split reads, and EOF passed on DCPU-32")
