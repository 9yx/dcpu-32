"""Talk TCP to the userspace driver through its Ethernet PIO page."""
from pathlib import Path
import select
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
SYN, ACK, FIN, PSH, RST = 2, 16, 1, 8, 4


def checksum(data):
    if len(data) % 2:
        data += b"\x00"
    total = sum(word for word, in struct.iter_unpack("!H", data))
    while total >> 16:
        total = (total & 0xFFFF) + (total >> 16)
    return (~total) & 0xFFFF


def tcp_frame(port, sequence, acknowledged, flags, payload=b"", *, destination_port=DESTINATION_PORT,
              destination_ip=GUEST_IP, destination_mac=GUEST_MAC):
    tcp = struct.pack("!HHIIBBHHH", port, destination_port, sequence,
                      acknowledged, 0x50, flags, 8192, 0, 0) + payload
    pseudo = HOST_IP + destination_ip + struct.pack("!BBH", 0, 6, len(tcp))
    tcp = tcp[:16] + struct.pack("!H", checksum(pseudo + tcp)) + tcp[18:]
    ip = struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + len(tcp), 0, 0x4000,
                     64, 6, 0, HOST_IP, destination_ip)
    ip = ip[:10] + struct.pack("!H", checksum(ip)) + ip[12:]
    return destination_mac + HOST_MAC + b"\x08\x00" + ip + tcp


def receive_tcp(frame, port, *, source_port=DESTINATION_PORT):
    segment = receive_tcp_segment(frame, port)
    if segment is not None and segment[0] == source_port:
        return segment[1:]
    return None


def receive_tcp_segment(frame, port):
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
    if destination != port:
        return None
    return source, sequence, acknowledged, flags, tcp[(offset >> 4) * 4:]


def wait_for_output(process, marker):
    prefix = bytearray()
    deadline = time.monotonic() + 8
    while marker not in prefix:
        remaining = deadline - time.monotonic()
        assert remaining > 0 and select.select([process.stdout], [], [], remaining)[0], bytes(prefix)
        chunk = process.stdout.read(1)
        assert chunk, (bytes(prefix), process.stderr.read())
        prefix.extend(chunk)


def wait_for(peer, guest, packet, decode):
    deadline = time.monotonic() + 5
    next_send = 0.0
    while (now := time.monotonic()) < deadline:
        # Retry on a timer independent of incoming frames.
        if now >= next_send:
            peer.sendto(packet, guest)
            next_send = now + 0.1
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        if sender == guest:
            reply = decode(frame)
            if reply is not None:
                return reply
    raise AssertionError("timed out waiting for guest Ethernet response")


def handshake(peer, guest, port, *, destination_port=DESTINATION_PORT):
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
        packet = receive_tcp(frame, port, source_port=destination_port)
        # ARP may respond while the guest is still opening its 9P listener.
        if packet is not None and (packet[1], packet[2] & (SYN | ACK)) == (sequence + 1, SYN | ACK):
            return packet
        return None

    remote, _, _, _ = wait_for(peer, guest, tcp_frame(port, sequence, 0, SYN, destination_port=destination_port), read_syn)
    local, remote = sequence + 1, (remote + 1) & 0xFFFFFFFF
    # Confirm that the guest consumed the final ACK before trying the next connection.
    # An ACK-only segment has no reply, so piggyback one byte and require its ACK.
    def read_complete_ack(frame):
        packet = receive_tcp(frame, port, source_port=destination_port)
        return packet if packet is not None and packet[1] == local + 1 and packet[2] & ACK else None

    wait_for(peer, guest, tcp_frame(port, local, remote, ACK | PSH, b"\0", destination_port=destination_port), read_complete_ack)
    return local + 1, remote


def echo(peer, guest, port, local, remote, payload):
    def read_payload(frame):
        state = receive_tcp(frame, port)
        return state if state is not None and state[3] else None

    echoed, acknowledged, flags, data = wait_for(
        peer, guest, tcp_frame(port, local, remote, ACK | PSH, payload), read_payload
    )
    assert (echoed, acknowledged, data) == (remote, local + len(payload), payload)
    assert flags & ACK
    return local + len(payload), (remote + len(payload)) & 0xFFFFFFFF


def finish(peer, guest, port, local, remote):
    def read_fin(frame):
        state = receive_tcp(frame, port)
        return state if state is not None and state[2] & FIN else None

    fin, acknowledged, _, _ = wait_for(peer, guest, tcp_frame(port, local, remote, ACK | FIN), read_fin)
    assert (fin, acknowledged) == (remote, local + 1)
    peer.sendto(tcp_frame(port, local + 1, (fin + 1) & 0xFFFFFFFF, ACK), guest)


def exchange(peer, guest, port, local, remote):
    payload = f"TCP echo across DCPU-32 Ethernet PIO from {port}".encode()
    local, remote = echo(peer, guest, port, local, remote, payload)
    finish(peer, guest, port, local, remote)


if __name__ == "__main__":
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
                ports = [SOURCE_PORT, SOURCE_PORT + 1]
                connections = [handshake(peer, guest, port) for port in ports]
                for port, (local, remote) in zip(ports, connections):
                    exchange(peer, guest, port, local, remote)
                out, errors = process.communicate(timeout=5)
            finally:
                if process.poll() is None:
                    process.kill()
            assert process.returncode == 0 and b"guest TCP echo through 9P complete\n" in out, (out, errors)
    print("9P TCP ownership and FIFO accept, ARP, and two TCP exchanges passed")
