"""Drive raw terminal reads through both POSIX server boot profiles."""
import select
import subprocess
import sys


def expect(process, expected):
    ready, _, _ = select.select([process.stdout], [], [], 6)
    assert ready, expected
    actual = process.stdout.readline()
    assert actual == expected, (expected, actual)


def send(process, data):
    assert process.stdin.write(data) == len(data)
    process.stdin.flush()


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
                expect(process, b"terminal timing ok\n")
                expect(process, b"console: stopped\n")
                assert process.wait(timeout=6) == 0
            except BaseException:
                if process.poll() is None:
                    process.kill()
                _, diagnostics = process.communicate()
                print(diagnostics.decode(errors="replace"), file=sys.stderr)
                raise
print("POSIX terminal timing, queue controls, mappings, echo and flow control passed")
