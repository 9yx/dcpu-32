"""Drive real IPv4 connections into the stock POSIX accept path."""
from pathlib import Path
import select
import socket
import subprocess
import sys
import tempfile
import time

from tcp import SOURCE_PORT, handshake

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
            prefix = bytearray()
            deadline = time.monotonic() + 8
            while b"POSIX accept ready\n" not in prefix:
                remaining = deadline - time.monotonic()
                assert remaining > 0 and select.select([process.stdout], [], [], remaining)[0], bytes(prefix)
                chunk = process.stdout.read(1)
                assert chunk, (bytes(prefix), process.stderr.read())
                prefix.extend(chunk)
            for port in [SOURCE_PORT, SOURCE_PORT + 1]:
                handshake(peer, guest, port)
            out, errors = process.communicate(timeout=5)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and b"POSIX accept over 9P complete\n" in out, (out, errors)
print("Stock POSIX accept passed empty queue, timeout, invalid address recovery, flags and two wire peers")
