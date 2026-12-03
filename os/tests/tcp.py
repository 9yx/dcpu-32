"""Talk TCP to the userspace driver through its Ethernet PIO page."""
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time


HOST_MAC = bytes.fromhex("020000000001")
GUEST_MAC = bytes.fromhex("020000000002")
HOST_IP = socket.inet_aton("10.77.0.1")
GUEST_IP = socket.inet_aton("10.77.0.2")
SOURCE_PORT, DESTINATION_PORT = 32000, 8080
SYN, ACK, FIN, PSH = 2, 16, 1, 8


def checksum(data):
    if len(data) % 2:
        data += b"\x00"
    total = sum(word for word, in struct.iter_unpack("!H", data))
    while total >> 16:
        total = (total & 0xFFFF) + (total >> 16)
    return (~total) & 0xFFFF


def tcp_frame(sequence, acknowledged, flags, payload=b""):
    tcp = struct.pack("!HHIIBBHHH", SOURCE_PORT, DESTINATION_PORT, sequence,
                      acknowledged, 0x50, flags, 8192, 0, 0) + payload
    pseudo = HOST_IP + GUEST_IP + struct.pack("!BBH", 0, 6, len(tcp))
    tcp = tcp[:16] + struct.pack("!H", checksum(pseudo + tcp)) + tcp[18:]
    ip = struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + len(tcp), 0, 0x4000,
                     64, 6, 0, HOST_IP, GUEST_IP)
    ip = ip[:10] + struct.pack("!H", checksum(ip)) + ip[12:]
    return GUEST_MAC + HOST_MAC + b"\x08\x00" + ip + tcp


def receive_tcp(frame):
    if frame[:14] != HOST_MAC + GUEST_MAC + b"\x08\x00":
        return None
    ip = frame[14:]
    header_end = (ip[0] & 15) * 4
    if ip[9] != 6 or ip[12:20] != GUEST_IP + HOST_IP:
        return None
    assert checksum(ip[:header_end]) == 0
    tcp = ip[header_end:struct.unpack_from("!H", ip, 2)[0]]
    pseudo = GUEST_IP + HOST_IP + struct.pack("!BBH", 0, 6, len(tcp))
    assert checksum(pseudo + tcp) == 0
    source, destination, sequence, acknowledged, offset, flags = struct.unpack_from("!HHIIBB", tcp)
    assert (source, destination) == (DESTINATION_PORT, SOURCE_PORT)
    return sequence, acknowledged, flags, tcp[(offset >> 4) * 4:]


def wait_for(peer, guest, packet, decode):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        peer.sendto(packet, guest)
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        if sender == guest:
            reply = decode(frame)
            if reply is not None:
                return reply
    raise AssertionError("timed out waiting for guest Ethernet response")


def handshake(peer, guest):
    arp = (
        b"\xff" * 6 + HOST_MAC + b"\x08\x06"
        + struct.pack("!HHBBH", 1, 0x800, 6, 4, 1)
        + HOST_MAC + HOST_IP + b"\x00" * 6 + GUEST_IP
    )
    expected_arp = (
        HOST_MAC + GUEST_MAC + b"\x08\x06"
        + struct.pack("!HHBBH", 1, 0x800, 6, 4, 2)
        + GUEST_MAC + GUEST_IP + HOST_MAC + HOST_IP
    )
    wait_for(peer, guest, arp, lambda frame: True if frame == expected_arp else None)
    sequence = 1000

    def read_syn(frame):
        packet = receive_tcp(frame)
        # ARP may respond while the guest is still opening its 9P listener.
        if packet is not None and (packet[1], packet[2] & (SYN | ACK)) == (sequence + 1, SYN | ACK):
            return packet
        return None

    remote, _, _, _ = wait_for(peer, guest, tcp_frame(sequence, 0, SYN), read_syn)
    return sequence + 1, (remote + 1) & 0xFFFFFFFF


def exchange(peer, guest):
    local, remote = handshake(peer, guest)
    payload = b"TCP echo across DCPU-32 Ethernet PIO"

    def read_payload(frame):
        state = receive_tcp(frame)
        return state if state is not None and state[3] else None

    echoed, acknowledged, flags, data = wait_for(
        peer, guest, tcp_frame(local, remote, ACK | PSH, payload), read_payload
    )
    assert (echoed, acknowledged, data) == (remote, local + len(payload), payload)
    assert flags & ACK
    local += len(payload)
    remote = (remote + len(payload)) & 0xFFFFFFFF

    def read_fin(frame):
        state = receive_tcp(frame)
        return state if state is not None and state[2] & FIN else None

    fin, acknowledged, _, _ = wait_for(peer, guest, tcp_frame(local, remote, ACK | FIN), read_fin)
    assert (fin, acknowledged) == (remote, local + 1)
    peer.sendto(tcp_frame(local + 1, (fin + 1) & 0xFFFFFFFF, ACK), guest)


emulator, image_builder, kernel, init, server, driver = sys.argv[1:]
with tempfile.TemporaryDirectory() as work, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
    image = str(Path(work) / "network.bin")
    subprocess.run([image_builder, kernel, init, server, image, "--network", driver], check=True)
    peer.bind(("127.0.0.1", 0))
    peer.settimeout(0.1)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as reservation:
        reservation.bind(("127.0.0.1", 0))
        guest = reservation.getsockname()
    local = f"{guest[0]}:{guest[1]}"
    host = f"127.0.0.1:{peer.getsockname()[1]}"
    with subprocess.Popen(
        [emulator, "run", image, "50000000", "--ram-mib", "16", "--ethernet", local, host],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    ) as process:
        try:
            exchange(peer, guest)
            out, errors = process.communicate(timeout=5)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and b"guest TCP echo through 9P complete\n" in out, (out, errors)
print("9P TCP session ownership, ARP, TCP handshake, payload echo and FIN passed")
