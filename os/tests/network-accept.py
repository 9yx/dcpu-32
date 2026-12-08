"""Drive real IPv4 connections into the stock POSIX accept path."""
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

from tcp import ACK, FIN, PSH, SOURCE_PORT, handshake, receive_tcp, tcp_frame, wait_for, wait_for_output


def finish_guest_close(peer, guest, port, local, remote):
    def closing(frame):
        packet = receive_tcp(frame, port)
        return packet if packet is not None and packet[2] & FIN else None

    sequence, ack, _, _ = wait_for(peer, guest, tcp_frame(port, local, remote, ACK | PSH, b"!"), closing)
    assert ack == ((local + 1) & 0xFFFFFFFF)

    def received(frame):
        packet = receive_tcp(frame, port)
        return packet if packet is not None and packet[1] == ((ack + 1) & 0xFFFFFFFF) and packet[2] & ACK else None

    wait_for(peer, guest, tcp_frame(port, ack, (sequence + 1) & 0xFFFFFFFF, ACK | FIN), received)

emulator, image_builder, kernel, probe, posix, network, *archive = sys.argv[1:]
profile = ["--archive", archive[0]] if archive else []
with tempfile.TemporaryDirectory() as work, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
    image = str(Path(work) / "posix-accept.bin")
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
            wait_for_output(process, b"POSIX accept ready\n")
            handshake(peer, guest, SOURCE_PORT)
            wait_for_output(process, b"POSIX staged accept ready\n")
            local, remote = handshake(peer, guest, SOURCE_PORT + 1)
            wait_for_output(process, b"POSIX reuse TCP closing\n")
            finish_guest_close(peer, guest, SOURCE_PORT + 1, local, remote)
            wait_for_output(process, b"POSIX reuse accept ready\n")
            handshake(peer, guest, SOURCE_PORT + 2)
            out, errors = process.communicate(timeout=5)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and b"POSIX accept over 9P complete\n" in out, (out, errors)
print("Stock POSIX accept passed queue handling, SO_REUSEADDR restart, a live prior peer and peer shutdown")
