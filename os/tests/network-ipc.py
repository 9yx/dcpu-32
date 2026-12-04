"""Exercise TCP control and UDP records through the isolated network broker."""
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time

from tcp import DESTINATION_PORT, GUEST_IP, GUEST_MAC, HOST_IP, HOST_MAC, SOURCE_PORT, checksum, wait_for, wait_for_output


def udp_frame(payload):
    length = 8 + len(payload)
    segment = struct.pack("!HHHH", SOURCE_PORT, DESTINATION_PORT, length, 0) + payload
    pseudo = HOST_IP + GUEST_IP + struct.pack("!BBH", 0, 17, length)
    segment = segment[:6] + struct.pack("!H", checksum(pseudo + segment) or 0xffff) + segment[8:]
    ip = struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + length, 0, 0x4000, 64, 17, 0, HOST_IP, GUEST_IP)
    ip = ip[:10] + struct.pack("!H", checksum(ip)) + ip[12:]
    return GUEST_MAC + HOST_MAC + b"\x08\x00" + ip + segment


def udp_response(frame):
    if frame[:14] != HOST_MAC + GUEST_MAC + b"\x08\x00":
        return None
    ip = frame[14:]
    header_end = (ip[0] & 15) * 4
    if ip[9] != 17 or ip[12:20] != GUEST_IP + HOST_IP:
        return None
    assert checksum(ip[:header_end]) == 0
    source, destination, length, _ = struct.unpack_from("!HHHH", ip, header_end)
    if (source, destination) != (DESTINATION_PORT, SOURCE_PORT):
        return None
    segment = ip[header_end:header_end + length]
    assert len(segment) == length
    assert checksum(GUEST_IP + HOST_IP + struct.pack("!BBH", 0, 17, length) + segment) == 0
    return segment[8:]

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
    request = (
        b"\xff" * 6 + HOST_MAC + b"\x08\x06" + struct.pack("!HHBBH", 1, 0x800, 6, 4, 1)
        + HOST_MAC + HOST_IP + b"\0" * 6 + GUEST_IP
    )
    reply = (
        HOST_MAC + GUEST_MAC + b"\x08\x06" + struct.pack("!HHBBH", 1, 0x800, 6, 4, 2)
        + GUEST_MAC + GUEST_IP + HOST_MAC + HOST_IP
    )
    with subprocess.Popen(
        [emulator, "run", image, "50000000", "--ram-mib", "16", "--ethernet",
         f"127.0.0.1:{guest_port}", f"127.0.0.1:{peer.getsockname()[1]}"],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            wait_for_output(process, b"network 9P UDP ready\n")
            wait_for(peer, guest, request, lambda frame: True if frame == reply else None)
            for payload in [bytes(i % 251 for i in range(1472)), b""]:
                peer.sendto(udp_frame(payload), guest)
                deadline = time.monotonic() + 5
                while time.monotonic() < deadline:
                    try:
                        frame, sender = peer.recvfrom(1514)
                    except TimeoutError:
                        continue
                    response = udp_response(frame) if sender == guest else None
                    if response is not None:
                        assert response == payload
                        break
                else:
                    if process.poll() is None:
                        process.kill()
                    out, errors = process.communicate(timeout=6)
                    raise AssertionError(("no guest UDP reply", len(payload), out, errors))
            out, errors = process.communicate(timeout=6)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and out == b"network 9P over IPC complete\n", (out, errors)
        assert b"Halted " in errors, errors
print("Network IPC passed TCP control and maximum-size and empty UDP datagrams through 9P")
