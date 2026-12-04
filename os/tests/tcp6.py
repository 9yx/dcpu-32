"""IPv6 TCP frame encoding and validation for the guest Ethernet probes."""
import struct

from tcp import GUEST_MAC
from udp import GUEST_IPV6, HOST_IPV6, guest_ipv6_payload, ipv6_checksum, ipv6_frame


def tcp6_frame(source, destination, sequence, ack, flags, data=b"", *, guest_ip=GUEST_IPV6, host_ip=HOST_IPV6):
    segment = struct.pack("!HHIIBBHHH", source, destination, sequence, ack, 0x50, flags, 8192, 0, 0) + data
    checksum = ipv6_checksum(host_ip, guest_ip, 6, segment)
    segment = segment[:16] + struct.pack("!H", checksum) + segment[18:]
    return ipv6_frame(GUEST_MAC, guest_ip, 6, 64, segment, source_ip=host_ip)


def read_segment(frame, source, destination, *, flags=0, payload=False, guest_ip=GUEST_IPV6, host_ip=HOST_IPV6):
    packet = receive_tcp6_segment(frame, destination, guest_ip=guest_ip, host_ip=host_ip)
    if packet is not None and packet[0] == source and packet[3] & flags == flags and (not payload or packet[4]):
        return packet[1:]
    return None


def receive_tcp6_segment(frame, destination, *, guest_ip=GUEST_IPV6, host_ip=HOST_IPV6):
    segment = guest_ipv6_payload(frame, 6, guest_ip=guest_ip, host_ip=host_ip)
    if segment is None:
        return None
    local, remote, seq, ack, offset, observed = struct.unpack_from("!HHIIBB", segment)
    data = segment[(offset >> 4) * 4:]
    if remote != destination:
        return None
    return local, seq, ack, observed, data
