"""Boot the TCP service separately from its POSIX broker and caller."""
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

emulator, image_builder, kernel, broker, network = sys.argv[1:]
with tempfile.TemporaryDirectory() as work, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
    image = str(Path(work) / "network-ipc.bin")
    subprocess.run(
        [image_builder, kernel, broker, broker, image, "--network-service", network],
        check=True,
    )
    peer.bind(("127.0.0.1", 0))
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as reservation:
        reservation.bind(("127.0.0.1", 0))
        guest_port = reservation.getsockname()[1]
    result = subprocess.run(
        [emulator, "run", image, "5000000", "--ram-mib", "16", "--ethernet",
         f"127.0.0.1:{guest_port}", f"127.0.0.1:{peer.getsockname()[1]}"],
        stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=15,
    )
    assert result.stdout == b"network 9P over IPC complete\n", (result.stdout, result.stderr)
    assert b"Halted " in result.stderr, result.stderr
print("Guest IPC passed through the POSIX broker into the isolated 9P TCP service")
