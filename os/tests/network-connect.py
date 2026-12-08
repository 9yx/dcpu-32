"""Receive and answer real outbound TCP packets from the stock POSIX server."""
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time

from tcp import ACK, GUEST_IP, GUEST_MAC, HOST_IP, HOST_MAC, FIN, PSH, RST, SYN, receive_tcp, receive_tcp_segment, tcp_frame, wait_for, wait_for_output


def receive_syn(peer, guest, remote):
    deadline = time.monotonic() + 5
    request = (
        b"\xff" * 6 + GUEST_MAC + b"\x08\x06"
        + struct.pack("!HHBBH", 1, 0x800, 6, 4, 1)
        + GUEST_MAC + GUEST_IP
    )
    reply = (
        GUEST_MAC + HOST_MAC + b"\x08\x06"
        + struct.pack("!HHBBH", 1, 0x800, 6, 4, 2)
        + HOST_MAC + HOST_IP + GUEST_MAC + GUEST_IP
    )
    while time.monotonic() < deadline:
        try:
            frame, sender = peer.recvfrom(1514)
        except TimeoutError:
            continue
        if sender != guest:
            continue
        if frame.startswith(request) and frame[38:42] == HOST_IP:
            peer.sendto(reply, guest)
            continue
        syn = receive_tcp_segment(frame, remote)
        if syn is not None and (syn[3] & (SYN | ACK)) == SYN:
            local, sequence, _, _, _ = syn
            assert 49152 <= local <= 65535
            return local, (sequence + 1) & 0xFFFFFFFF
    raise AssertionError(f"TCP SYN to port {remote} did not arrive")


emulator, image_builder, kernel, probe, posix, network, *archive = sys.argv[1:]
profile = ["--archive", archive[0]] if archive else []
with tempfile.TemporaryDirectory() as work, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
    image = str(Path(work) / "posix-connect.bin")
    subprocess.run(
        [image_builder, kernel, probe, posix, image, *profile, "--network-service", network],
        check=True,
    )
    peer.bind(("127.0.0.1", 0))
    peer.settimeout(0.1)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as reservation:
        reservation.bind(("127.0.0.1", 0))
        guest = reservation.getsockname()
    ethernet = ["--ethernet", f"{guest[0]}:{guest[1]}", f"127.0.0.1:{peer.getsockname()[1]}"]
    with subprocess.Popen(
        [emulator, "run", image, "50000000", "--ram-mib", "32", *ethernet],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            wait_for_output(process, b"POSIX connect blocking ready\n")
            first_port, acknowledged = receive_syn(peer, guest, 8080)
            syn_ack = tcp_frame(8080, 2000, acknowledged, SYN | ACK, destination_port=first_port)

            def read_ack(frame):
                packet = receive_tcp(frame, 8080, source_port=first_port)
                return packet if packet is not None and packet[1] == 2001 and packet[2] == ACK else None

            wait_for(peer, guest, syn_ack, read_ack)
            wait_for_output(process, b"POSIX shutdown receive ready\n")

            def read_after_shutdown(frame):
                packet = receive_tcp(frame, 8080, source_port=first_port)
                return packet if packet is not None and packet[3] else None

            discard = tcp_frame(8080, 2001, acknowledged, ACK | PSH, b"discard", destination_port=first_port)
            seq, ack, flags, payload = wait_for(peer, guest, discard, read_after_shutdown)
            assert (seq, ack, payload) == (acknowledged, 2008, b"after RD")
            assert not flags & (FIN | RST)
            peer.sendto(tcp_frame(8080, ack, (seq + len(payload)) & 0xFFFFFFFF,
                                  ACK, destination_port=first_port), guest)
            wait_for_output(process, b"POSIX connect refusal ready\n")
            second_port, acknowledged = receive_syn(peer, guest, 8081)
            assert second_port != first_port
            reset = tcp_frame(8081, 0, acknowledged, RST | ACK, destination_port=second_port)
            peer.sendto(reset, guest)
            for server_port, ready in [(8082, b"read"), (8083, b"option"), (8084, b"send")]:
                local, sequence = receive_syn(peer, guest, server_port)
                syn_ack = tcp_frame(server_port, 3000, sequence, SYN | ACK, destination_port=local)

                def established(frame):
                    response = receive_tcp(frame, server_port, source_port=local)
                    return response if response is not None and response[1:3] == (3001, ACK) else None

                wait_for(peer, guest, syn_ack, established)
                wait_for_output(process, b"POSIX reset " + ready + b" ready\n")
                remote_sequence = 3001
                if server_port == 8082:
                    payload = b"tail"
                    peer.sendto(tcp_frame(server_port, remote_sequence, sequence, ACK | PSH, payload,
                                          destination_port=local), guest)
                    wait_for_output(process, b"POSIX reset data queued\n")
                    remote_sequence += len(payload)
                peer.sendto(tcp_frame(server_port, remote_sequence, sequence, RST | ACK,
                                      destination_port=local), guest)
            out, errors = process.communicate(timeout=6)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and b"POSIX connect over 9P complete\n" in out, (out, errors)
print("POSIX TCP passed outbound connect, half-shutdown and one-shot connection refusal and reset errors")
