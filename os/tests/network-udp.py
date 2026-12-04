"""Run the POSIX UDP datagram API against real Ethernet frames."""
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

from tcp import wait_for_output
from udp import exchange_udp6, prime_arp, prime_ipv6, receive_udp, receive_udp6, udp_frame


emulator, image_builder, kernel, probe, posix, network, *archive = sys.argv[1:]
profile = ["--archive", archive[0]] if archive else []
with tempfile.TemporaryDirectory() as work, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
    image = str(Path(work) / "posix-udp.bin")
    subprocess.run(
        [image_builder, kernel, probe, posix, image, *profile, "--network-service", network],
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
            wait_for_output(process, b"POSIX UDP receive ready\n")
            prime_arp(peer, guest)
            peer.sendto(udp_frame(bytes(i % 251 for i in range(1472))), guest)
            assert receive_udp(peer, guest) == bytes(range(8))
            peer.sendto(udp_frame(b""), guest)
            assert receive_udp(peer, guest) == b""
            assert receive_udp(peer, guest) == b"C sendmsg"
            for payload in [b"send", b"write", b"long write path", b"vector", b"message", b""]:
                assert receive_udp(peer, guest) == payload
            assert receive_udp(peer, guest, destination_port=32001) == b"explicit"

            wait_for_output(process, b"POSIX UDP filter ready\n")
            peer.sendto(udp_frame(b"port", source_port=32001), guest)
            peer.sendto(udp_frame(b"address", source_ip=socket.inet_aton("10.77.0.3")), guest)
            wait_for_output(process, b"POSIX UDP filter checked\n")
            peer.sendto(udp_frame(b"first"), guest)

            wait_for_output(process, b"POSIX UDP reassociated\n")
            peer.sendto(udp_frame(b"second", source_port=32001), guest)
            wait_for_output(process, b"POSIX UDP disconnected\n")
            peer.sendto(udp_frame(b"again"), guest)
            wait_for_output(process, b"POSIX UDP6 ready\n")
            prime_ipv6(peer, guest)
            exchange_udp6(peer, guest, bytes(i % 251 for i in range(1452)))
            peer.sendto(udp_frame(b"unicast", destination_port=8081), guest)
            peer.sendto(udp_frame(b"directed", destination_port=8081,
                                  destination_ip=socket.inet_aton("10.77.0.255"), destination_mac=b"\xff" * 6), guest)
            receive_udp6(peer, guest, bytes(range(8)))
            receive_udp6(peer, guest, b"C IPv6 sendmsg")
            exchange_udp6(peer, guest, b"")
            receive_udp6(peer, guest, b"")
            wait_for_output(process, b"POSIX UDP6 scope ready\n")
            exchange_udp6(peer, guest, b"zone", source_ip=socket.inet_pton(socket.AF_INET6, "fe80::1"))
            out, errors = process.communicate(timeout=6)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and b"POSIX UDP over 9P complete\n" in out, (out, errors)
        assert b"Halted " in errors, errors
print("POSIX IPv4/IPv6 UDP passed same-port bindings, directed broadcast, C and Rust I/O, EFAULT, peek, truncation, poll, timeouts and peer filtering")
