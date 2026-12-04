"""Verify POSIX inbound and outbound IPv6 TCP on the guest Ethernet."""
from pathlib import Path
from functools import partial
import socket
import subprocess
import sys
import tempfile
import time

from tcp import ACK, FIN, PSH, SYN, handshake, receive_tcp, tcp_frame, wait_for, wait_for_output
from tcp6 import read_segment, tcp6_frame
from udp import prime_ipv6

LINK_LOCAL = {
    "guest_ip": socket.inet_pton(socket.AF_INET6, "fe80::2"),
    "host_ip": socket.inet_pton(socket.AF_INET6, "fe80::1"),
}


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
    raise AssertionError("timed out waiting for TCP segment")


def inbound(peer, guest, **addresses):
    encode = partial(tcp6_frame, **addresses)
    decode = partial(read_segment, source=8080, destination=32000, **addresses)
    syn = encode(32000, 8080, 1000, 0, SYN)
    seq, ack, _, _ = wait_for(peer, guest, syn, lambda frame: decode(frame, flags=SYN | ACK))
    assert ack == 1001
    data = encode(32000, 8080, 1001, (seq + 1) & 0xFFFFFFFF, ACK | PSH | FIN, b"inbound")
    seq, ack, flags, payload = wait_for(peer, guest, data, lambda frame: decode(frame, payload=True))
    assert ack == 1009 and payload == b"echo"
    acknowledged = (seq + len(payload) + bool(flags & FIN)) & 0xFFFFFFFF
    peer.sendto(encode(32000, 8080, ack, acknowledged, ACK), guest)
    if not flags & FIN:
        seq, ack, _, _ = wait_segment(peer, guest, lambda frame: decode(frame, flags=FIN))
        peer.sendto(encode(32000, 8080, ack, (seq + 1) & 0xFFFFFFFF, ACK), guest)


def outbound(peer, guest):
    encode = partial(tcp6_frame, **LINK_LOCAL)
    decode = partial(read_segment, source=49080, destination=8081, **LINK_LOCAL)
    seq, _, _, _ = wait_segment(peer, guest, lambda frame: decode(frame, flags=SYN))
    syn_ack = encode(8081, 49080, 2000, (seq + 1) & 0xFFFFFFFF, SYN | ACK)
    seq, ack, _, payload = wait_for(peer, guest, syn_ack, lambda frame: decode(frame, payload=True))
    assert ack == 2001 and payload == b"out"
    # Let the application issue another write without acknowledging the first payload.
    trigger = encode(8081, 49080, ack, seq, ACK | PSH, b"!")
    following = (seq + len(payload)) & 0xFFFFFFFF

    def next_write(frame):
        packet = decode(frame, payload=True)
        return packet if packet is not None and packet[0] == following else None

    seq, ack, _, payload = wait_for(peer, guest, trigger, next_write)
    assert ack == 2002 and payload == b"bound"
    reply = encode(8081, 49080, ack, (seq + len(payload)) & 0xFFFFFFFF, ACK | PSH | FIN, b"reply")
    peer.sendto(reply, guest)


def inbound_ipv4(peer, guest):
    local, remote = handshake(peer, guest, 32000)

    def reply(frame):
        packet = receive_tcp(frame, 32000)
        return packet if packet is not None and packet[3] else None

    data = tcp_frame(32000, local, remote, ACK | PSH | FIN, b"!")
    seq, ack, flags, payload = wait_for(peer, guest, data, reply)
    assert (seq, ack, payload) == (remote, local + 2, b"v4")
    peer.sendto(tcp_frame(32000, ack, (seq + len(payload) + bool(flags & FIN)) & 0xFFFFFFFF, ACK), guest)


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
            prime_ipv6(peer, guest, **LINK_LOCAL)
            inbound(peer, guest, **LINK_LOCAL)
            inbound_ipv4(peer, guest)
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
print("POSIX IPv6 TCP passed wildcard on both IPv6 addresses beside IPv4, scoped link-local connect, TCP_NODELAY and EOF")
