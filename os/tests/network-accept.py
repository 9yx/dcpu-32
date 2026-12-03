"""Drive real IPv4 connections into the stock POSIX accept path."""
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

from tcp import SOURCE_PORT, handshake, wait_for_output

emulator, image_builder, kernel, probe, posix, network, *archive = sys.argv[1:]
profile = ["--archive", archive[0]] if archive else []
with tempfile.TemporaryDirectory() as work, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
    image = str(Path(work) / "posix-accept.bin")
    subprocess.run(
        [image_builder, kernel, probe, posix, image, *profile, "--network-service", network],
        check=True,
    )
    peer.bind(("127.0.0.1", 0))
    peer.settimeout(0.1)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as reservation:
        reservation.bind(("127.0.0.1", 0))
        guest = reservation.getsockname()
    ethernet = ["--ethernet", f"{guest[0]}:{guest[1]}", f"127.0.0.1:{peer.getsockname()[1]}"]
    with subprocess.Popen(
        [emulator, "run", image, "50000000", "--ram-mib", "16", *ethernet],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            wait_for_output(process, b"POSIX accept ready\n")
            handshake(peer, guest, SOURCE_PORT)
            wait_for_output(process, b"POSIX staged accept ready\n")
            handshake(peer, guest, SOURCE_PORT + 1)
            out, errors = process.communicate(timeout=5)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and b"POSIX accept over 9P complete\n" in out, (out, errors)
print("Stock POSIX accept passed empty queue, timeout, invalid address recovery, flags and two wire peers")
