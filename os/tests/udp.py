"""Ethernet and UDP fixtures for guest networking probes."""
import socket
import struct
import time

from tcp import DESTINATION_PORT, GUEST_IP, GUEST_MAC, HOST_IP, HOST_MAC, SOURCE_PORT, checksum, wait_for


def udp_frame(payload, *, source_port=SOURCE_PORT, source_ip=HOST_IP, destination_port=DESTINATION_PORT,
              destination_ip=GUEST_IP, destination_mac=GUEST_MAC):
    length = 8 + len(payload)
    segment = struct.pack("!HHHH", source_port, destination_port, length, 0) + payload
    pseudo = source_ip + destination_ip + struct.pack("!BBH", 0, 17, length)
    segment = segment[:6] + struct.pack("!H", checksum(pseudo + segment) or 0xffff) + segment[8:]
    ip = struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20 + length, 0, 0x4000, 64, 17, 0, source_ip, destination_ip)
    ip = ip[:10] + struct.pack("!H", checksum(ip)) + ip[12:]
    return destination_mac + HOST_MAC + b"\x08\x00" + ip + segment


def udp_response(frame, destination_port, *, source_port=DESTINATION_PORT,
                 destination_ip=HOST_IP, destination_mac=HOST_MAC):
    if frame[:14] != destination_mac + GUEST_MAC + b"\x08\x00":
        return None
    ip = frame[14:]
    header_end = (ip[0] & 15) * 4
    if ip[9] != 17 or ip[12:20] != GUEST_IP + destination_ip:
        return None
    assert checksum(ip[:header_end]) == 0
    source, destination, length, _ = struct.unpack_from("!HHHH", ip, header_end)
    if (source, destination) != (source_port, destination_port):
        return None
    segment = ip[header_end:header_end + length]
    assert len(segment) == length
    assert checksum(GUEST_IP + destination_ip + struct.pack("!BBH", 0, 17, length) + segment) == 0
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


def receive_udp(peer, guest, *, destination_port=SOURCE_PORT, **address):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        response = udp_response(frame, destination_port, **address) if sender == guest else None
        if response is not None:
            return response
    raise AssertionError("no guest UDP reply")


HOST_IPV6 = socket.inet_pton(socket.AF_INET6, "fd77::1")
GUEST_IPV6 = socket.inet_pton(socket.AF_INET6, "fd77::2")


def ipv6_frame(target_mac, destination, protocol, hops, payload, *, source_ip=HOST_IPV6):
    header = struct.pack("!IHBB", 6 << 28, len(payload), protocol, hops)
    return target_mac + HOST_MAC + b"\x86\xdd" + header + source_ip + destination + payload


def ipv6_checksum(source, target, protocol, payload):
    return checksum(source + target + struct.pack("!I3xB", len(payload), protocol) + payload)


def guest_ipv6_payload(frame, protocol, *, guest_ip=GUEST_IPV6, host_ip=HOST_IPV6):
    if (frame[:14] != HOST_MAC + GUEST_MAC + b"\x86\xdd" or len(frame) < 54
            or frame[20] != protocol or frame[22:54] != guest_ip + host_ip):
        return None
    length = struct.unpack_from("!H", frame, 18)[0]
    payload = frame[54:54 + length]
    assert len(payload) == length
    assert ipv6_checksum(guest_ip, host_ip, protocol, payload) == 0
    return payload


def prime_ipv6(peer, guest, *, guest_ip=GUEST_IPV6, host_ip=HOST_IPV6):
    destination = socket.inet_pton(socket.AF_INET6, "ff02::1:ff00:0")[:-3] + guest_ip[-3:]
    solicitation = b"\x87\x00\x00\x00" + bytes(4) + guest_ip + b"\x01\x01" + HOST_MAC
    check = ipv6_checksum(host_ip, destination, 58, solicitation)
    solicitation = solicitation[:2] + struct.pack("!H", check) + solicitation[4:]
    request = ipv6_frame(b"\x33\x33\xff" + guest_ip[-3:], destination, 58, 255, solicitation, source_ip=host_ip)

    def advertisement(frame):
        packet = guest_ipv6_payload(frame, 58, guest_ip=guest_ip, host_ip=host_ip)
        if packet and packet[0] == 136:
            assert frame[21] == 255 and packet[8:24] == guest_ip
            return True
        return None

    wait_for(peer, guest, request, advertisement)


def udp6_frame(payload, *, source_port, destination_port, source_ip=HOST_IPV6, guest_ip=GUEST_IPV6, destination_mac=GUEST_MAC):
    udp = struct.pack("!HHHH", source_port, destination_port, len(payload) + 8, 0) + payload
    check = ipv6_checksum(source_ip, guest_ip, 17, udp) or 0xffff
    udp = udp[:6] + struct.pack("!H", check) + payload
    return ipv6_frame(destination_mac, guest_ip, 17, 64, udp, source_ip=source_ip)


def exchange_udp6(peer, guest, payload, source_port=32000, *, source_ip=HOST_IPV6):
    peer.sendto(udp6_frame(payload, source_port=source_port, destination_port=8081, source_ip=source_ip), guest)


def receive_udp6(peer, guest, payload, *, source_port=8081, guest_ip=GUEST_IPV6, host_ip=HOST_IPV6):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        packet = guest_ipv6_payload(frame, 17, guest_ip=guest_ip, host_ip=host_ip) if sender == guest else None
        if packet is not None:
            assert struct.unpack_from("!HHH", packet) == (source_port, 32000, len(payload) + 8)
            assert packet[8:] == payload
            return
    raise AssertionError("no guest IPv6 UDP reply")
