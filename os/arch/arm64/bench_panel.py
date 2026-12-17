"""Time USB commands through the console prompt on a running tablet."""
import contextlib
import io
import statistics
import time

import usb_debug as usb


def command(fd, name, expected):
    with contextlib.redirect_stdout(io.StringIO()) as output:
        usb.run_line(fd, name)
    if output.getvalue().strip() != expected:
        raise SystemExit(f"Expected {expected!r} from {name!r}, got {output.getvalue()!r}")


def main():
    actions = [("open", 3), ("back", 3), ("down", 2), ("up", 1), ("echo", 0), ("files", 0)]
    samples = {name: [] for name, _ in actions}
    with usb.connect() as fd:
        usb.describe(fd)
        command(fd, "ls", "tap.txt")
        command(fd, "cat tap.txt", "HELLO")
        command(fd, "files", "Files /tmp")
        for iteration in range(6):
            for name, key in actions:
                if key:
                    cursor = int.from_bytes(usb.receive(fd, 0x59, 4), "little")
                start = time.perf_counter()
                if key:
                    usb.send(fd, 0x52, key)
                    reply = bytearray()
                    usb.drain(fd, cursor, reply)
                    if not reply.endswith(b"\r> files ") or b"error" in reply:
                        raise SystemExit(f"{name} failed: {reply!r}")
                else:
                    command(fd, name, "Files /tmp" if name == "files" else "")
                elapsed = 1000 * (time.perf_counter() - start)
                if iteration:
                    samples[name].append(round(elapsed, 1))
        for name, times in samples.items():
            print(f"{name}: {statistics.median(times)} ms {times}")
        usb.describe(fd)


if __name__ == "__main__":
    main()
