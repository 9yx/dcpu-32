"""Ethernet and UDP fixtures for guest networking probes."""
import struct
import time

from tcp import DESTINATION_PORT, GUEST_IP, GUEST_MAC, HOST_IP, HOST_MAC, SOURCE_PORT, checksum, wait_for


def udp_frame(payload, *, source_port=SOURCE_PORT, source_ip=HOST_IP, destination_port=DESTINATION_PORT):
    length = 8 + len(payload)
    segment = struct.pack("!HHHH", source_port, destination_port, length, 0) + payload
    pseudo = source_ip + GUEST_IP + struct.pack("!BBH", 0, 17, length)
    segment = segment[:6] + struct.pack("!H", checksum(pseudo + segment) or 0xffff) + segment[8:]
    ip = struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + length, 0, 0x4000, 64, 17, 0, source_ip, GUEST_IP)
    ip = ip[:10] + struct.pack("!H", checksum(ip)) + ip[12:]
    return GUEST_MAC + HOST_MAC + b"\x08\x00" + ip + segment


def udp_response(frame, destination_port):
    if frame[:14] != HOST_MAC + GUEST_MAC + b"\x08\x00":
        return None
    ip = frame[14:]
    header_end = (ip[0] & 15) * 4
    if ip[9] != 17 or ip[12:20] != GUEST_IP + HOST_IP:
        return None
    assert checksum(ip[:header_end]) == 0
    source, destination, length, _ = struct.unpack_from("!HHHH", ip, header_end)
    if (source, destination) != (DESTINATION_PORT, destination_port):
        return None
    segment = ip[header_end:header_end + length]
    assert len(segment) == length
    assert checksum(GUEST_IP + HOST_IP + struct.pack("!BBH", 0, 17, length) + segment) == 0
    return segment[8:]


def prime_arp(peer, guest):
    request = (
        b"\xff" * 6 + HOST_MAC + b"\x08\x06" + struct.pack("!HHBBH", 1, 0x800, 6, 4, 1)
        + HOST_MAC + HOST_IP + b"\0" * 6 + GUEST_IP
    )
    reply = (
        HOST_MAC + GUEST_MAC + b"\x08\x06" + struct.pack("!HHBBH", 1, 0x800, 6, 4, 2)
        + GUEST_MAC + GUEST_IP + HOST_MAC + HOST_IP
    )
    wait_for(peer, guest, request, lambda frame: True if frame == reply else None)


def receive_udp(peer, guest, *, destination_port=SOURCE_PORT):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        response = udp_response(frame, destination_port) if sender == guest else None
        if response is not None:
            return response
    raise AssertionError("no guest UDP reply")
