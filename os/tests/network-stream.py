"""Echo real TCP payloads through stock POSIX descriptors and the 9P service."""
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

from tcp import ACK, FIN, PSH, SOURCE_PORT, echo, handshake, receive_tcp, tcp_frame, wait_for, wait_for_output


emulator, image_builder, kernel, probe, posix, network, *archive = sys.argv[1:]
profile = ["--archive", archive[0]] if archive else []
with tempfile.TemporaryDirectory() as work, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
    image = str(Path(work) / "posix-stream.bin")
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
        [emulator, "run", image, "50000000", "--ram-mib", "16", *ethernet],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            wait_for_output(process, b"POSIX stream listen ready\n")
            local, remote = handshake(peer, guest, SOURCE_PORT)
            wait_for_output(process, b"POSIX stream receive ready\n")
            for payload in [bytes(i % 251 for i in range(400)), b"short", b"scalar send and recv"]:
                local, remote = echo(peer, guest, SOURCE_PORT, local, remote, payload)
            def receive_fin(frame):
                packet = receive_tcp(frame, SOURCE_PORT)
                return packet if packet is not None and packet[2] & FIN else None

            fin, acknowledged, _, data = wait_for(
                peer, guest, tcp_frame(SOURCE_PORT, local, remote, ACK | PSH, b"!"), receive_fin
            )
            local += 1
            assert (fin, acknowledged, data) == (remote, local, b"")
            remote = (remote + 1) & 0xFFFFFFFF
            def acknowledge_reverse(frame):
                packet = receive_tcp(frame, SOURCE_PORT)
                return packet if packet is not None and packet[1] == local + 7 and packet[2] & ACK else None

            wait_for(peer, guest, tcp_frame(SOURCE_PORT, local, remote, ACK | PSH, b"reverse"), acknowledge_reverse)
            peer.sendto(tcp_frame(SOURCE_PORT, local + 7, remote, ACK | FIN), guest)
            out, errors = process.communicate(timeout=6)
        finally:
            if process.poll() is None:
                process.kill()
        assert process.returncode == 0 and b"POSIX stream over 9P complete\n" in out, (out, errors)
print("Stock POSIX TCP stream passed poll/select, EFAULT recovery, peek, scalar and vector I/O, duplicate descriptors, SHUT_WR, SIGPIPE and EOF")
