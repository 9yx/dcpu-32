"""Verify POSIX inbound and outbound IPv6 TCP on the guest Ethernet."""
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time

from tcp import ACK, FIN, GUEST_MAC, PSH, SYN, wait_for, wait_for_output
from udp import GUEST_IPV6, HOST_IPV6, guest_ipv6_payload, ipv6_checksum, ipv6_frame, prime_ipv6


def tcp6_frame(source, destination, sequence, ack, flags, data=b""):
    segment = struct.pack("!HHIIBBHHH", source, destination, sequence, ack, 0x50, flags, 8192, 0, 0) + data
    checksum = ipv6_checksum(HOST_IPV6, GUEST_IPV6, 6, segment)
    segment = segment[:16] + struct.pack("!H", checksum) + segment[18:]
    return ipv6_frame(GUEST_MAC, GUEST_IPV6, 6, 64, segment)


def read_segment(frame, source, destination, *, flags=0, payload=False):
    segment = guest_ipv6_payload(frame, 6)
    if segment is None:
        return None
    local, remote, seq, ack, offset, observed = struct.unpack_from("!HHIIBB", segment)
    data = segment[(offset >> 4) * 4:]
    if (local, remote) != (source, destination) or observed & flags != flags or payload and not data:
        return None
    return seq, ack, observed, data


def wait_segment(peer, guest, decode):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        decoded = decode(frame) if sender == guest else None
        if decoded is not None:
            return decoded
    raise AssertionError("timed out waiting for IPv6 TCP segment")


def inbound(peer, guest):
    syn = tcp6_frame(32000, 8080, 1000, 0, SYN)
    seq, ack, _, _ = wait_for(peer, guest, syn, lambda frame: read_segment(frame, 8080, 32000, flags=SYN | ACK))
    assert ack == 1001
    data = tcp6_frame(32000, 8080, 1001, (seq + 1) & 0xFFFFFFFF, ACK | PSH | FIN, b"inbound")
    seq, ack, flags, payload = wait_for(peer, guest, data, lambda frame: read_segment(frame, 8080, 32000, payload=True))
    assert ack == 1009 and payload == b"echo"
    acknowledged = (seq + len(payload) + bool(flags & FIN)) & 0xFFFFFFFF
    peer.sendto(tcp6_frame(32000, 8080, ack, acknowledged, ACK), guest)
    if not flags & FIN:
        seq, ack, _, _ = wait_segment(peer, guest, lambda frame: read_segment(frame, 8080, 32000, flags=FIN))
        peer.sendto(tcp6_frame(32000, 8080, ack, (seq + 1) & 0xFFFFFFFF, ACK), guest)


def outbound(peer, guest):
    seq, _, _, _ = wait_segment(peer, guest, lambda frame: read_segment(frame, 49080, 8081, flags=SYN))
    syn_ack = tcp6_frame(8081, 49080, 2000, (seq + 1) & 0xFFFFFFFF, SYN | ACK)
    seq, ack, _, payload = wait_for(peer, guest, syn_ack, lambda frame: read_segment(frame, 49080, 8081, payload=True))
    assert ack == 2001 and payload == b"out"
    # Let the application issue another write without acknowledging the first payload.
    trigger = tcp6_frame(8081, 49080, ack, seq, ACK | PSH, b"!")
    following = (seq + len(payload)) & 0xFFFFFFFF

    def next_write(frame):
        packet = read_segment(frame, 49080, 8081, payload=True)
        return packet if packet is not None and packet[0] == following else None

    seq, ack, _, payload = wait_for(peer, guest, trigger, next_write)
    assert ack == 2002 and payload == b"bound"
    reply = tcp6_frame(8081, 49080, ack, (seq + len(payload)) & 0xFFFFFFFF, ACK | PSH | FIN, b"reply")
    peer.sendto(reply, guest)


emulator, image_builder, kernel, probe, posix, network, *archive = sys.argv[1:]
profile = ["--archive", archive[0]] if archive else []
with tempfile.TemporaryDirectory() as work, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
    image = str(Path(work) / "posix-tcp6.bin")
    subprocess.run([image_builder, kernel, probe, posix, image, *profile, "--network-service", network], check=True)
    peer.bind(("127.0.0.1", 0))
    peer.settimeout(0.1)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as reservation:
        reservation.bind(("127.0.0.1", 0))
        guest = reservation.getsockname()
    with subprocess.Popen(
        [emulator, "run", image, "50000000", "--ram-mib", "16", "--ethernet",
         f"{guest[0]}:{guest[1]}", f"127.0.0.1:{peer.getsockname()[1]}"],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            wait_for_output(process, b"POSIX TCP6 listen ready\n")
            prime_ipv6(peer, guest)
            inbound(peer, guest)
            wait_for_output(process, b"POSIX TCP6 connect pending\n")
            outbound(peer, guest)
            out, errors = process.communicate(timeout=6)
        except (AssertionError, subprocess.TimeoutExpired) as error:
            if process.poll() is None:
                process.kill()
            out, errors = process.communicate()
            raise AssertionError((out, errors)) from error
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and b"POSIX TCP6 over 9P complete\n" in out, (out, errors)
        assert b"Halted " in errors, errors
print("POSIX IPv6 TCP passed same-port listeners, accept EFAULT recovery, truncated address, connect, stream I/O, TCP_NODELAY and EOF")
