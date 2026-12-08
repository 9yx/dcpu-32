"""Exercise TCP control and IPv4/IPv6 UDP records through the isolated network broker."""
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

from tcp import wait_for_output
from udp import exchange_udp6, prime_arp, prime_ipv6, receive_udp, receive_udp6, udp_frame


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
        [emulator, "run", image, "50000000", "--ram-mib", "32", "--ethernet",
         f"127.0.0.1:{guest_port}", f"127.0.0.1:{peer.getsockname()[1]}"],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            wait_for_output(process, b"network 9P UDP ready\n")
            prime_arp(peer, guest)
            for payload in [bytes(i % 251 for i in range(1472)), b""]:
                peer.sendto(udp_frame(payload), guest)
                assert receive_udp(peer, guest) == payload
            assert receive_udp(peer, guest, destination_ip=b"\xff" * 4, destination_mac=b"\xff" * 6) == b"broadcast"
            wait_for_output(process, b"network 9P UDP6 ready\n")
            prime_ipv6(peer, guest)
            peer.sendto(udp_frame(b"ipv4", destination_port=8081,
                                  destination_ip=socket.inet_aton("10.77.0.255"), destination_mac=b"\xff" * 6), guest)
            exchange_udp6(peer, guest, b"unrelated port", source_port=32001)
            for payload in [bytes(i % 251 for i in range(1452)), b""]:
                exchange_udp6(peer, guest, payload)
                receive_udp6(peer, guest, payload)
            out, errors = process.communicate(timeout=6)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and out == b"network 9P over IPC complete\n", (out, errors)
        assert b"Halted " in errors, errors
print("Network IPC passed TCP control, same-port UDP, IPv6 neighbor discovery and maximum-size and empty datagrams through 9P")
