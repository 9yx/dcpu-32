"""IPv6 TCP frame encoding and validation for the guest Ethernet probes."""
import struct

from tcp import GUEST_MAC
from udp import GUEST_IPV6, HOST_IPV6, guest_ipv6_payload, ipv6_checksum, ipv6_frame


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
