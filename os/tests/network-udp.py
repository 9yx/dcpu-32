"""Run the POSIX UDP datagram API against real Ethernet frames."""
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time

from tcp import GUEST_IP, checksum, wait_for_output
from udp import exchange_udp6, ipv6_checksum, prime_arp, prime_ipv6, receive_udp, receive_udp6, udp_frame, udp6_frame


def expect_mld(peer, guest, group, expected):
    router = socket.inet_pton(socket.AF_INET6, "ff02::16")
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        if (sender != guest or len(frame) != 90 or frame[12:14] != b"\x86\xdd"
                or frame[20:22] != b"\x00\x01" or frame[38:54] != router or frame[54:56] != b"\x3a\x00"):
            continue
        report = frame[62:]
        if report[0] == 143 and report[12:] == group:
            assert report[4:8] == b"\x00\x00\x00\x01" and report[9:12] == b"\x00\x00\x00"
            assert ipv6_checksum(frame[22:38], router, 58, report) == 0
            assert report[8] == expected, (report[8], expected)
            return
    raise AssertionError("no MLDv2 report for guest multicast group")


def expect_igmp(peer, guest, group, expected, destination):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        if sender != guest or len(frame) < 42 or frame[12:14] != b"\x08\x00":
            continue
        ip = frame[14:]
        header_len = (ip[0] & 15) * 4
        report = ip[header_len:int.from_bytes(ip[2:4], "big")]
        if ip[9] != 2 or len(report) != 8 or report[0] != expected or report[4:] != group:
            continue
        assert ip[8] == 1 and ip[12:20] == GUEST_IP + destination
        assert checksum(ip[:header_len]) == 0 and checksum(report) == 0
        assert ip[20:header_len] == b"\x94\x04\x00\x00", "missing IPv4 Router Alert"
        return
    raise AssertionError(f"no IGMPv2 message type {expected:#x} for guest multicast group")


virtio = "--virtio-net" in sys.argv
emulator, image_builder, kernel, probe, posix, network, *archive = [arg for arg in sys.argv[1:] if arg != "--virtio-net"]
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
        [emulator, "run", image, "50000000", "--ram-mib", "64" if virtio else "32", *(["--virtio-net"] if virtio else []), "--ethernet",
         f"127.0.0.1:{guest_port}", f"127.0.0.1:{peer.getsockname()[1]}"],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            wait_for_output(process, b"POSIX UDP send queue full\n")
            prime_arp(peer, guest)
            for byte in b"12345":
                assert receive_udp(peer, guest) == bytes([byte])
            wait_for_output(process, b"POSIX UDP receive ready\n")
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
            wait_for_output(process, b"POSIX dual UDP ready\n")
            full = bytes(i % 251 for i in range(1472))
            peer.sendto(udp_frame(full, destination_port=8081), guest)
            assert receive_udp(peer, guest, source_port=8081) == full
            exchange_udp6(peer, guest, b"native")
            receive_udp6(peer, guest, b"native")
            assert receive_udp(peer, guest, source_port=8081) == b"Z" * 1472
            exchange_udp6(peer, guest, b"wrong-family")
            peer.sendto(udp_frame(b"reply", destination_port=8081), guest)
            wait_for_output(process, b"POSIX UDP broadcast ready\n")
            for address, payload in [("10.77.0.255", b"directed"), ("255.255.255.255", b"limited"),
                                     ("255.255.255.255", b"mapped")]:
                assert receive_udp(peer, guest, source_port=8083,
                                   destination_ip=socket.inet_aton(address), destination_mac=b"\xff" * 6) == payload
            for data in [b"exact", b"connected", b"broadcast", b"latest"]:
                wait_for_output(process, b"POSIX UDP reuse " + data + b"\n")
                address = {"destination_ip": socket.inet_aton("10.77.0.255"),
                           "destination_mac": b"\xff" * 6} if data == b"broadcast" else {}
                peer.sendto(udp_frame(data, destination_port=8084, **address), guest)
            group = socket.inet_pton(socket.AF_INET6, "ff02::1234")
            host_local = socket.inet_pton(socket.AF_INET6, "fe80::1")
            guest_local = socket.inet_pton(socket.AF_INET6, "fe80::2")
            for data in [b"both", b"second", b"closed"]:
                wait_for_output(process, b"POSIX multicast " + data + b"\n")
                if data == b"both":
                    expect_mld(peer, guest, group, 4)
                    prime_ipv6(peer, guest, guest_ip=guest_local, host_ip=host_local)
                elif data == b"closed":
                    expect_mld(peer, guest, group, 3)
                peer.sendto(udp6_frame(data, source_port=32000, destination_port=8085,
                                       source_ip=host_local,
                                       guest_ip=group, destination_mac=b"\x33\x33" + group[-4:]), guest)
                if data == b"both":
                    receive_udp6(peer, guest, b"reply", source_port=8085, guest_ip=guest_local, host_ip=host_local)
            peer.sendto(udp6_frame(b"unicast", source_port=32000, destination_port=8085), guest)
            group4 = socket.inet_aton("239.77.0.3")
            mac4 = b"\x01\x00\x5e" + bytes([group4[1] & 0x7f]) + group4[2:]
            for data in [b"first", b"second", b"closed"]:
                wait_for_output(process, b"POSIX multicast4 " + data + b"\n")
                if data == b"first":
                    expect_igmp(peer, guest, group4, 0x16, group4)
                elif data == b"closed":
                    expect_igmp(peer, guest, group4, 0x17, socket.inet_aton("224.0.0.2"))
                peer.sendto(udp_frame(data, destination_port=8086,
                                      destination_ip=group4, destination_mac=mac4), guest)
                if data == b"second":
                    assert receive_udp(peer, guest, source_port=8086) == b"reply"
            peer.sendto(udp_frame(b"unicast", destination_port=8086), guest)
            wait_for_output(process, b"POSIX UDP shutdown ready\n")
            peer.sendto(udp_frame(b"queued", destination_port=8087), guest)
            wait_for_output(process, b"POSIX UDP shutdown closed\n")
            peer.sendto(udp_frame(b"late", destination_port=8087), guest)
            peer.sendto(udp_frame(b"witness", destination_port=8088), guest)
            out, errors = process.communicate(timeout=6)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and b"POSIX UDP over 9P complete\n" in out, (out, errors)
        assert b"Halted " in errors, errors
print("POSIX UDP passed dual-stack I/O, multicast reports, broadcast, address reuse and connected shutdown")
