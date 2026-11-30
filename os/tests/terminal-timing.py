"""Drive raw terminal reads through both POSIX server boot profiles."""
import select
import subprocess
import sys
import time


def expect(process, expected):
    ready, _, _ = select.select([process.stdout], [], [], 6)
    assert ready, expected
    actual = process.stdout.readline()
    assert actual == expected, (expected, actual)


def send(process, data):
    assert process.stdin.write(data) == len(data)
    process.stdin.flush()


def burst_input(process, byte, chunks):
    # Give the UART service time to drain each burst before filling its FIFO.
    for _ in range(chunks):
        send(process, byte * 64)
        time.sleep(0.01)


emulator, *images = sys.argv[1:]
for image in images:
    for mode in ([], ["--no-cache"]):
        with subprocess.Popen(
            [emulator, "run", image, "160000000", "--ram-mib", "16", "--console", *mode],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
        ) as process:
            try:
                expect(process, b"minimum\n")
                send(process, b"abcdef")
                assert not select.select([process.stdout], [], [], 0.03)[0]
                send(process, b"ghijkl")
                expect(process, b"vector\n")
                send(process, b"mnopqrstuvwx")
                expect(process, b"interbyte\n")
                assert not select.select([process.stdout], [], [], 0.15)[0]
                send(process, b"xy")
                expect(process, b"nonblocking\n")
                send(process, b"e")
                for marker, data in (
                    (b"output queue\n", b"keep"),
                    (b"input queue\n", b"drop"),
                    (b"both queues\n", b"drop"),
                ):
                    expect(process, marker)
                    send(process, data)
                expect(process, b"input modes\n")
                send(process, b"\r\na\xff")
                expect(process, b"output modes\n")
                for line in (b"\r\n", b"\n", b"vector\r\n", b"\n"):
                    expect(process, line)
                send(process, b"ok\r")
                expect(process, b"ok\r\n")
                expect(process, b"newline echo\r\n")
                send(process, b"silent\r")
                expect(process, b"\r\n")
                expect(process, b"kill echo\r\n")
                send(process, b"bad/good\r")
                expect(process, b"bad/\r\n")
                expect(process, b"good\r\n")
                expect(process, b"extended editing\n")
                send(process, b"a throw \t#b\\\x7f\\\x15\\\x04!\n")
                expect(process, b"plain editing\n")
                send(process, b"ab#\\\x7f!\n")
                expect(process, b"literal next\n")
                send(process, b"a~\x03~\x13~\x04~\r~\n")
                assert not select.select([process.stdout], [], [], 0.03)[0]
                send(process, b"b\n")
                expect(process, b"visible control echo\n")
                send(process, b"a\x16\x1b\x7fb\x16\n\x16\x7f\n")
                expect(process, b"a^[\x08 \x08\x08 \x08b^J^?\n")
                expect(process, b"raw control echo\n")
                send(process, b"q\x16\x1b\n")
                expect(process, b"q\x1b\n")
                expect(process, b"<>flow input\n")
                send(process, b"<a")
                assert select.select([process.stdout], [], [], 6)[0]
                assert process.stdout.read(1) == b">"
                assert not select.select([process.stdout], [], [], 0.03)[0]
                send(process, b">")
                expect(process, b"vector resumed\n")
                expect(process, b"ixany\n")
                send(process, b"<b")
                expect(process, b"ixany resumed\n")
                expect(process, b"held echo\n")
                send(process, b"echo\n")
                expect(process, b"ixoff raw\n")
                burst_input(process, b"x", 12)
                assert select.select([process.stdout], [], [], 0.25)[0], "missing STOP at high watermark"
                assert process.stdout.read(1) == b"<"
                expect(process, b">input drained\n")
                expect(process, b"ixoff canonical\n")
                burst_input(process, b"y", 13)
                assert not select.select([process.stdout], [], [], 0.03)[0], "stopped before a delimiter"
                send(process, b"\n")
                expect(process, b"canonical records\n")
                send(process, b"vector terminal line\nabcdefghijklmno\n\x04ok\n")
                expect(process, b"terminal timing ok\n")
                expect(process, b"console: stopped\n")
                assert process.wait(timeout=6) == 0
            except BaseException:
                if process.poll() is None:
                    process.kill()
                _, diagnostics = process.communicate()
                print(diagnostics.decode(errors="replace"), file=sys.stderr)
                raise
print("POSIX terminal buffered reads, timing, queues, mappings, echo and software flow passed")
