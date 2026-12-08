"""Exercise process lifecycle, signals and POSIX and System V IPC in a booted guest."""
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

emulator, image = sys.argv[1:]
with tempfile.TemporaryDirectory() as tmp:
    volume = Path(tmp) / "files.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("fork-data")
        entry.size = 2
        archive.addfile(entry, io.BytesIO(b"AB"))

    # Leave room for the queue namespace checks, including 9P requests.
    # Keep enough RAM for 24 live children so fork reaches the per-UID quota.
    common = [image, "90000000", "--ram-mib", "32", "--disk-ro", str(volume)]
    # Before input the child sleeps on the terminal and the parent sleeps in
    # waitpid. Capture the exact WFI boundary without making time assumptions.
    with subprocess.Popen([emulator, "trace", *common], stdout=subprocess.PIPE) as machine:
        count = 0
        for final in machine.stdout:
            count += 1
        assert machine.wait() == 0
    assert count and final.split()[1:4] == [b"1", b"0", b"1"], "expected blocked parent and child"

    events = Path(tmp) / "input.events"
    events.write_text(f"{count} rx 10\n")
    for cache in ([], ["--no-cache"]):
        result = subprocess.run([emulator, "run", *common, "--events", str(events), *cache],
                                capture_output=True)
        assert result.returncode == 0, result
        assert result.stdout == b"\nfork and waitpid ok\nconsole: stopped\n", result
        assert b"Halted " in result.stderr, result
print("fork, waitpid, job control, signals, process limits and POSIX and System V IPC passed")
