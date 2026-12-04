"""Serve DNS answers on the emulated Ethernet and check getaddrinfo in the guest."""
import io
from functools import partial
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tarfile
import tempfile
import time

from tcp import ACK, GUEST_IP, GUEST_MAC, HOST_IP, HOST_MAC, PSH, SYN, receive_tcp, receive_tcp_segment, tcp_frame, wait_for, wait_for_output
from tcp6 import read_segment, receive_tcp6_segment, tcp6_frame
from udp import guest_ipv6_payload, prime_arp, prime_ipv6, udp_frame, udp6_frame


DNS_PORT = 53


def receive_udp_query(peer, guest, ipv6, **ipv6_addresses):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        if sender != guest:
            continue
        if ipv6:
            segment = guest_ipv6_payload(frame, 17, **ipv6_addresses)
        elif frame[:14] == HOST_MAC + GUEST_MAC + b"\x08\x00":
            ip = frame[14:]
            segment = ip[(ip[0] & 15) * 4:] if ip[9] == 17 and ip[12:20] == GUEST_IP + HOST_IP else None
        else:
            segment = None
        if segment is None:
            continue
        source, destination, length, _ = struct.unpack_from("!HHHH", segment)
        if destination == DNS_PORT:
            assert 49152 <= source <= 65535
            return source, segment[8:length]
    raise AssertionError(f"no IPv{6 if ipv6 else 4} UDP query from guest")


def dns_question(name, kind):
    wire = b"".join(bytes([len(label)]) + label for label in name.split(b"."))
    return wire + b"\0" + struct.pack("!HH", kind, 1)


def reply(query, flags, answers=()):
    return query[:2] + struct.pack("!HHHHH", flags, 1, len(answers), 0, 0) + query[12:] + b"".join(answers)


def record(owner, kind, value):
    return owner + struct.pack("!HHIH", kind, 1, 60, len(value)) + value


def tcp_answer(peer, guest, question, ipv6, **ipv6_addresses):
    if ipv6:
        receive_syn = partial(receive_tcp6_segment, destination=DNS_PORT, **ipv6_addresses)
    else:
        receive_syn = partial(receive_tcp_segment, port=DNS_PORT)

    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        packet = receive_syn(frame) if sender == guest else None
        if packet is not None and packet[3] & (SYN | ACK) == SYN:
            break
    else:
        raise AssertionError("DNS truncation did not trigger a TCP connection")
    client_port, sequence, _, _, _ = packet
    assert 49152 <= client_port <= 65535
    client = (sequence + 1) & 0xFFFFFFFF

    def receive(frame):
        if ipv6:
            return read_segment(frame, client_port, DNS_PORT, **ipv6_addresses)
        return receive_tcp(frame, DNS_PORT, source_port=client_port)

    def response(sequence, acknowledged, flags, payload=b""):
        if ipv6:
            return tcp6_frame(DNS_PORT, client_port, sequence, acknowledged, flags, payload, **ipv6_addresses)
        return tcp_frame(DNS_PORT, sequence, acknowledged, flags, payload, destination_port=client_port)

    server = 9000
    syn_ack = response(server, client, SYN | ACK)
    server += 1

    def request(frame):
        packet = receive(frame)
        return packet if packet is not None and packet[3] else None

    sequence, acknowledgement, _, payload = wait_for(peer, guest, syn_ack, request)
    assert (sequence, acknowledgement) == (client, server)
    assert struct.unpack_from("!H", payload)[0] == len(payload) - 2
    query = payload[2:]
    assert query[12:] == question
    client = (client + len(payload)) & 0xFFFFFFFF
    answer = reply(query, 0x8180, [record(b"\xc0\x0c", 1, bytes([192, 0, 2, 9]))])
    length = struct.pack("!H", len(answer))

    def length_ack(frame):
        packet = receive(frame)
        return packet if packet is not None and packet[1] == server + len(length) and packet[2] & ACK else None

    header_frame = response(server, client, ACK | PSH, length)
    wait_for(peer, guest, header_frame, length_ack)
    payload_frame = response(server + len(length), client, ACK | PSH, answer)
    peer.sendto(payload_frame, guest)


arguments = sys.argv[1:]
link_local = arguments[0] == "--link-local"
ipv6_first = link_local or arguments[0] == "--ipv6"
if ipv6_first:
    arguments.pop(0)
emulator, image_builder, kernel, probe, posix, network, *archive = arguments
nameservers = [b"nameserver 10.77.0.1\n", b"nameserver fd77::1\n"]
ipv6_addresses = {}
udp_ipv6 = udp6_frame
if link_local:
    nameservers[1] = b"nameserver fe80::1%eth0\n"
    ipv6_addresses = {
        "guest_ip": socket.inet_pton(socket.AF_INET6, "fe80::2"),
        "host_ip": socket.inet_pton(socket.AF_INET6, "fe80::1"),
    }
    udp_ipv6 = partial(udp6_frame, guest_ip=ipv6_addresses["guest_ip"], source_ip=ipv6_addresses["host_ip"])
if ipv6_first:
    nameservers.reverse()
profile = ["--archive", archive[0]] if archive else []
with tempfile.TemporaryDirectory() as work, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
    image = str(Path(work) / "posix-dns.bin")
    disk = Path(work) / "dns.ustar"
    with tarfile.open(disk, "w", format=tarfile.USTAR_FORMAT) as filesystem:
        directory = tarfile.TarInfo("etc")
        directory.type = tarfile.DIRTYPE
        directory.mode = 0o755
        filesystem.addfile(directory)
        for name, payload in [
            ("etc/resolv.conf", b"nameserver ::\nnameserver ff02::1\n" + b"".join(nameservers)
             + b"domain obsolete.test\nsearch first.test second.test ; local suffixes\noptions ndots:2 timeout:2\n"),
            ("etc/hosts", b"10.77.0.77 files.test\n"),
        ]:
            entry = tarfile.TarInfo(name)
            entry.size = len(payload)
            filesystem.addfile(entry, io.BytesIO(payload))
    subprocess.run([image_builder, kernel, probe, posix, image, *profile, "--network-service", network], check=True)

    peer.bind(("127.0.0.1", 0))
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as reservation:
        reservation.bind(("127.0.0.1", 0))
        guest = reservation.getsockname()
    peer.settimeout(0.1)
    ethernet = ["--ethernet", f"{guest[0]}:{guest[1]}", f"127.0.0.1:{peer.getsockname()[1]}"]
    with subprocess.Popen(
        [emulator, "run", image, "50000000", "--ram-mib", "16", "--disk-ro", str(disk), *ethernet],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            wait_for_output(process, b"POSIX DNS ready\n")
            prime_v6 = partial(prime_ipv6, **ipv6_addresses)
            primer, secondary_primer = (prime_v6, prime_arp) if ipv6_first else (prime_arp, prime_v6)
            primer(peer, guest)
            receive_query = partial(receive_udp_query, peer, guest, **ipv6_addresses)

            def send_udp(packet, port, ipv6=ipv6_first):
                encode = udp_ipv6 if ipv6 else udp_frame
                peer.sendto(encode(packet, source_port=DNS_PORT, destination_port=port), guest)

            port, query = receive_query(ipv6_first)
            assert query[12:] == dns_question(b"alias.test", 1)
            secondary_primer(peer, guest)
            send_udp(reply(query, 0x8182), port)
            port, query = receive_query(not ipv6_first)
            assert query[12:] == dns_question(b"alias.test", 1)
            alias = b"\x04node\xc0\x12"
            # Different ID and different question must not terminate the active request.
            incorrect_id = bytes([query[0] ^ 1]) + query[1:]
            send_udp(reply(incorrect_id, 0x8183), port, not ipv6_first)
            send_udp(reply(query[:12] + dns_question(b"unrelated.test", 1), 0x8183), port, not ipv6_first)
            send_udp(reply(query, 0x8180, [
                record(b"\xc0\x0c", 5, alias),
                record(alias, 1, bytes([192, 0, 2, 5])),
            ]), port, not ipv6_first)

            port, query = receive_query(ipv6_first)
            assert query[12:] == dns_question(b"v6.test", 28), query[12:]
            # This answer arrives after the default attempt deadline.
            time.sleep(0.9)
            send_udp(reply(query, 0x8180, [
                record(b"\xc0\x0c", 28, socket.inet_pton(socket.AF_INET6, "2001:db8::9")),
            ]), port)

            port, query = receive_query(ipv6_first)
            assert query[12:] == dns_question(b"missing.test", 1), query[12:]
            send_udp(reply(query, 0x8183), port)

            port, query = receive_query(ipv6_first)
            assert query[12:] == dns_question(b"large.test", 1), query[12:]
            send_udp(reply(query, 0x8380), port)
            tcp_answer(peer, guest, query[12:], ipv6_first, **ipv6_addresses)

            for name, kind, value in [
                (b"short.first.test", 28, None),
                (b"short.first.test", 1, 11),
                (b"low.dots.first.test", 1, None),
                (b"low.dots.second.test", 1, 12),
                (b"high.dot.count", 1, 13),
                (b"bare.first.test", 1, None),
                (b"bare.second.test", 1, None),
                (b"bare", 1, 14),
            ]:
                port, query = receive_query(ipv6_first)
                assert query[12:] == dns_question(name, kind), (name, kind, query[12:])
                answers = [] if value is None else [record(b"\xc0\x0c", kind, bytes([192, 0, 2, value]))]
                send_udp(reply(query, 0x8180, answers), port)

            ipv6 = socket.inet_pton(socket.AF_INET6, "2001:db8::9").hex().encode()
            ipv6_owner = b".".join(bytes([digit]) for digit in reversed(ipv6)) + b".ip6.arpa"
            for owner, target in [
                (b"5.2.0.192.in-addr.arpa", b"\x04node\x04test\x00"),
                (b"6.2.0.192.in-addr.arpa", b"\x06mapped\x04test\x00"),
                (ipv6_owner, b"\x02v6\x04test\x00"),
            ]:
                port, query = receive_query(ipv6_first)
                assert query[12:] == dns_question(owner, 12)
                if owner.startswith(b"5."):
                    # Ignore a malformed PTR with trailing RDATA, and then accept a compressed owner.
                    send_udp(reply(query, 0x8180, [record(b"\xc0\x0c", 12, target + b"\x00")]), port)
                send_udp(reply(query, 0x8180, [record(b"\xc0\x0c", 12, target)]), port)

            negative = [(8, 3, ipv6_first), (8, 0, ipv6_first)]
            negative += [(10, 2, ipv6_first), (10, 2, not ipv6_first)] * 2
            for address, rcode, ipv6 in negative:
                port, query = receive_query(ipv6)
                assert query[12:] == dns_question(f"{address}.2.0.192.in-addr.arpa".encode(), 12)
                send_udp(reply(query, 0x8180 | rcode), port, ipv6)
            out, errors = process.communicate(timeout=6)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and b"POSIX DNS over 9P complete\n" in out, (out, errors)
primary = "IPv6 link-local" if link_local else "IPv6" if ipv6_first else "IPv4"
print(f"Guest DNS passed {primary} UDP/TCP, cross-family failover, hosts precedence, CNAME, AAAA, search and PTR")
