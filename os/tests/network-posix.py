"""IPv4 socket syscalls through the stock POSIX server and an optional 9P network service."""
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

emulator, image_builder, kernel, probe, posix, network, *archive = sys.argv[1:]
profile = ["--archive", archive[0]] if archive else []
with tempfile.TemporaryDirectory() as work, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
    peer.bind(("127.0.0.1", 0))
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as reservation:
        reservation.bind(("127.0.0.1", 0))
        guest_port = reservation.getsockname()[1]
    ethernet = ["--ethernet", f"127.0.0.1:{guest_port}", f"127.0.0.1:{peer.getsockname()[1]}"]
    for enabled in (False, True):
        image = str(Path(work) / f"posix-ipv4-{enabled}.bin")
        subprocess.run(
            [image_builder, kernel, probe, posix, image, *profile,
             *(["--network-service", network] if enabled else [])],
            check=True,
        )
        result = subprocess.run(
            [emulator, "run", image, "20000000", "--ram-mib", "32", *(ethernet if enabled else [])],
            stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=15,
        )
        expected = b"POSIX IPv4 bind and listen over 9P complete\n" if enabled else b"POSIX IPv4 unavailable\n"
        assert expected in result.stdout, (result.stdout, result.stderr)
        assert b"Halted " in result.stderr, result.stderr
print("Stock POSIX server passed IPv4 bind, listen, address ABI and shared descriptor release")
