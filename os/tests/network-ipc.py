"""Exercise TCP control and UDP records through the isolated network broker."""
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

from tcp import wait_for_output
from udp import prime_arp, receive_udp, udp_frame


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
    peer.settimeout(0.1)
    guest = ("127.0.0.1", guest_port)
    with subprocess.Popen(
        [emulator, "run", image, "50000000", "--ram-mib", "16", "--ethernet",
         f"127.0.0.1:{guest_port}", f"127.0.0.1:{peer.getsockname()[1]}"],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            wait_for_output(process, b"network 9P UDP ready\n")
            prime_arp(peer, guest)
            for payload in [bytes(i % 251 for i in range(1472)), b""]:
                peer.sendto(udp_frame(payload), guest)
                assert receive_udp(peer, guest) == payload
            out, errors = process.communicate(timeout=6)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and out == b"network 9P over IPC complete\n", (out, errors)
        assert b"Halted " in errors, errors
print("Network IPC passed TCP control and maximum-size and empty UDP datagrams through 9P")
