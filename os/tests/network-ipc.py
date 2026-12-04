"""Exercise TCP control and IPv4/IPv6 UDP records through the isolated network broker."""
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time

from tcp import GUEST_MAC, HOST_MAC, checksum, wait_for, wait_for_output
from udp import prime_arp, receive_udp, udp_frame


HOST_IPV6 = socket.inet_pton(socket.AF_INET6, "fd77::1")
GUEST_IPV6 = socket.inet_pton(socket.AF_INET6, "fd77::2")


def ipv6_frame(target_mac, destination, protocol, hops, payload):
    header = struct.pack("!IHBB", 6 << 28, len(payload), protocol, hops)
    return target_mac + HOST_MAC + b"\x86\xdd" + header + HOST_IPV6 + destination + payload


def ipv6_checksum(source, target, protocol, payload):
    return checksum(source + target + struct.pack("!I3xB", len(payload), protocol) + payload)


def guest_ipv6_payload(frame, protocol):
    if (frame[:14] != HOST_MAC + GUEST_MAC + b"\x86\xdd" or len(frame) < 54
            or frame[20] != protocol or frame[22:54] != GUEST_IPV6 + HOST_IPV6):
        return None
    length = struct.unpack_from("!H", frame, 18)[0]
    payload = frame[54:54 + length]
    assert len(payload) == length
    assert ipv6_checksum(GUEST_IPV6, HOST_IPV6, protocol, payload) == 0
    return payload


def prime_ipv6(peer, guest):
    destination = socket.inet_pton(socket.AF_INET6, "ff02::1:ff00:2")
    solicitation = b"\x87\x00\x00\x00" + bytes(4) + GUEST_IPV6 + b"\x01\x01" + HOST_MAC
    check = ipv6_checksum(HOST_IPV6, destination, 58, solicitation)
    solicitation = solicitation[:2] + struct.pack("!H", check) + solicitation[4:]
    request = ipv6_frame(b"\x33\x33\xff\x00\x00\x02", destination, 58, 255, solicitation)

    def advertisement(frame):
        packet = guest_ipv6_payload(frame, 58)
        if packet and packet[0] == 136:
            assert frame[21] == 255 and packet[8:24] == GUEST_IPV6
            return True
        return None

    wait_for(peer, guest, request, advertisement)


def exchange_udp6(peer, guest, payload, source_port=32000):
    udp = struct.pack("!HHHH", source_port, 8081, len(payload) + 8, 0) + payload
    check = ipv6_checksum(HOST_IPV6, GUEST_IPV6, 17, udp) or 0xffff
    udp = udp[:6] + struct.pack("!H", check) + payload
    peer.sendto(ipv6_frame(GUEST_MAC, GUEST_IPV6, 17, 64, udp), guest)


def receive_udp6(peer, guest, payload):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        packet = guest_ipv6_payload(frame, 17) if sender == guest else None
        if packet is not None:
            assert struct.unpack_from("!HHH", packet) == (8081, 32000, len(payload) + 8)
            assert packet[8:] == payload
            return
    raise AssertionError("no guest IPv6 UDP reply")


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
            wait_for_output(process, b"network 9P UDP6 ready\n")
            prime_ipv6(peer, guest)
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
print("Network IPC passed TCP control, IPv6 neighbor discovery and maximum-size and empty IPv4/IPv6 UDP datagrams through 9P")
