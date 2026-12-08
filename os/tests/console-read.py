"""Exercise stdin with buffered input and with an IRQ that wakes the kernel."""
from pathlib import Path
import subprocess
import sys
import tempfile

emulator, image = sys.argv[1:]


def run(mode, *args, check=True):
    return subprocess.run([emulator, mode, image, "5000000", "--ram-mib", "32", *args],
                          capture_output=True, check=check)


# Without a byte the board waits in K after retiring WFI. Its trace has one
# line per completed step, so deliver input at exactly that event boundary.
trace = run("trace").stdout.splitlines()
assert trace and trace[-1].split()[1:4] == [b"1", b"0", b"1"], "kernel did not sleep"
assert run("run", check=False).returncode != 0, "read completed without input"

with tempfile.TemporaryDirectory() as tmp:
    events = Path(tmp) / "uart.events"
    for step in (0, len(trace)):
        events.write_text(f"{step} rx 255\n{step} rx 0\n")
        for cache in ([], ["--no-cache"]):
            result = run("run", "--events", str(events), *cache)
            assert result.stdout == b"\xff\x00console: stopped\n", result
            assert b"Halted " in result.stderr, result
print("Console read passed with queued data and with a UART interrupt waking WFI")
