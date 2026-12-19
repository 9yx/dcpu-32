"""Linux usbfs client for the DCPU-32 tablet console."""
import argparse

import hmac
import re
import struct
import subprocess
from contextlib import contextmanager
import ctypes
import fcntl
import os
from pathlib import Path
import sys
import time

# Match both descriptors, since a local test VID/PID is not unique.
DESCRIPTORS = bytes.fromhex("12 01 00 02 00 00 00 40 09 12 01 00 02 01 00 00 00 01 "
                            "09 02 12 00 01 01 00 80 32 09 04 00 00 00 ff 00 00 00")
OUT = Path(__file__).resolve().parents[3] / "target/arm64"
KEYS = ("up", "down", "power")
# console_main redraws these six-byte menu entries without a newline.
MENU = rb"\r> (?:uname |uptime|gpi   |files |data  |help  |usb   )"


class Control(ctypes.Structure):
    _fields_ = [("type", ctypes.c_uint8), ("request", ctypes.c_uint8),
                ("value", ctypes.c_uint16), ("index", ctypes.c_uint16),
                ("length", ctypes.c_uint16), ("timeout", ctypes.c_uint32),
                ("data", ctypes.c_void_p)]


def device():
    matches = []
    for path in Path("/sys/bus/usb/devices").glob("*/descriptors"):
        try:
            if path.read_bytes() == DESCRIPTORS:
                bus, dev = [int((path.parent / name).read_text()) for name in ("busnum", "devnum")]
                matches.append(f"/dev/bus/usb/{bus:03d}/{dev:03d}")
        except FileNotFoundError:
            continue
    if len(matches) != 1:
        raise SystemExit(f"Expected one DCPU-32 console, found {len(matches)}")
    return matches[0]


def transfer(fd, request):
    # USBDEVFS_CONTROL from linux/usbdevice_fs.h on Linux x86_64 / arm64.
    return fcntl.ioctl(fd, 0xc0005500 | ctypes.sizeof(Control) << 16, request, True)


def drain(fd, cursor, capture=None, timeout=10000):
    buf = ctypes.create_string_buffer(64)
    for _ in range(32):
        # A command or a physical button can repaint the screen before EP0 resumes polling.
        req = Control(0xc0, 0x51, cursor & 65535, cursor >> 16, 64, timeout, ctypes.addressof(buf))
        n = transfer(fd, req)
        if n == 8 and buf.raw[:4] == b"DCHF" and buf.raw[7] == 0:
            cpu, stage, affinity = buf.raw[4:7]
            raise RuntimeError(f"CPU {cpu} handoff stopped at stage {stage}, affinity {affinity}, resetting")
        if not 8 <= n <= 60 or buf.raw[:4] != b"DC32":
            raise SystemExit("Invalid DCPU-32 reply")
        start = int.from_bytes(buf.raw[4:8], "little")
        if start != cursor:
            print(f"[console cursor moved to {start}]", file=sys.stderr)
        cursor = (start + n - 8) & 0xffffffff
        # Do not interpret escape sequences from the device in the host terminal.
        data = bytes(b for b in buf.raw[8:n] if b in (10, 13) or 32 <= b < 127 or (capture is not None and (b == 9 or b >= 128)))
        if capture is None:
            os.write(sys.stdout.fileno(), data)
        else:
            capture.extend(data)
        if n < 60:
            break
    return cursor


def receive(fd, code, size, page=0, timeout=1500):
    data = ctypes.create_string_buffer(size)
    n = transfer(fd, Control(0xc0, code, page, 0, size, timeout, ctypes.addressof(data)))
    if n != size:
        raise ValueError(f"Short monitor response ({n}/{size})")
    return data.raw


def send(fd, code, value, index=0):
    if transfer(fd, Control(0x40, code, value, index, 0, 1500, None)) != 0:
        raise ValueError("Invalid acknowledgement")


def status(fd):
    frame = receive(fd, 0x55, 24)
    if frame[:5] != b"DCM2\x01" or frame[5] > 2:
        raise ValueError("Monitor authentication failed")
    return struct.unpack("<5xBBx8sQ", frame)


def pair(fd, key):
    challenge = receive(fd, 0x53, 20)
    if challenge[:4] != b"DCM2" or len(key) != 32:
        raise ValueError("Invalid monitor challenge or key")
    response = hmac.digest(key, b"DC32-USB-v2" + challenge[4:], "sha256")[:16]
    for i, word in enumerate(struct.unpack("<8H", response)):
        send(fd, 0x54, word, i)
    if status(fd)[2] != challenge[4:12]:
        raise ValueError("Monitor changed during pairing")


@contextmanager
def connect():
    with open(device(), "r+b", buffering=0) as port:
        fd = port.fileno()
        if os.read(fd, len(DESCRIPTORS)) != DESCRIPTORS:
            raise ValueError("Device changed")
        pair(fd, (OUT / "monitor.key").read_bytes())
        yield fd


def describe(fd):
    state, reset, build, calls = status(fd)
    print(f"build={build.hex()} client={('running','stopped','fault')[state]} "
          f"ipc={calls} bootloader={bool(reset)}", flush=True)


def inspect_client(fd):
    describe(fd)
    values = struct.unpack("<48Q", b"".join(receive(fd, 0x56, 48, i) for i in range(8)))
    names = [f"x{i}" for i in range(31)] + ["sp", "pc", "pstate", "esr", "far"]
    for i, (name, value) in enumerate(zip(names, values)):
        print(f"{name:6}={value:016x}", end="\n" if i % 3 == 2 else "  ")
    print("IPC (op, size, arg1)", [(v >> 32 & 65535, v >> 48, v & 0xffffffff)
                                   for v in values[36:] if v])
    elf = OUT / "user/aarch64-unknown-none-softfloat/release/console"
    if elf.exists() and status(fd)[2] == (OUT / "build.id").read_bytes():
        subprocess.run(["addr2line", "-Cfpe", elf, hex(values[32]), hex(values[30])], check=True)


def control(fd, command):
    state, reset, _, _ = status(fd)
    if command == "bootloader":
        if not reset:
            raise ValueError("Firmware restart mapping unavailable")
    elif state != (0 if command == "break" else 1):
        raise ValueError(f"Invalid client state for {command}")
    send(fd, 0x57, ("bootloader", "break", "step", "continue").index(command) + 1)


def run_line(fd, text):
    encoded = text.encode("utf-8")
    if not (1 <= len(encoded) <= 96 and text.isprintable()):
        raise ValueError("Expected printable text in 1 to 96 UTF-8 bytes")
    if status(fd)[0]:
        raise ValueError("Client stopped")
    cursor = int.from_bytes(receive(fd, 0x59, 4), "little")
    for offset, byte in enumerate(encoded + b"\n"):
        send(fd, 0x58, byte, offset)
    # EP0 resumes polling only once the client is waiting for input again.
    output = bytearray()
    if text == "install-app":
        drain(fd, cursor, output, timeout=120000)
    else:
        drain(fd, cursor, output)
    # Omit the tablet's command echo and its separate button menu prompt.
    echo, _, reply = output.partition(b"\n")
    body, prompt, tail = reply.partition(b"\n\r> ")
    expected = b"\r> " + encoded.ljust(6)
    if (not echo.endswith(expected) or not re.fullmatch(rb"(?:" + MENU + rb")*", echo[:-len(expected)])
            or not prompt or not re.fullmatch(rb"(?:" + MENU + rb")+", b"\r> " + tail)):
        raise ValueError("Incomplete or interleaved console reply")
    message = "".join(c for c in body.decode("utf-8", "replace") if c.isprintable() or c in "\r\n\t")
    print(message, flush=True)
    return message


def screen_rgb(fd):
    header = receive(fd, 0x5a, 16, timeout=15000)
    magic, width, height, generation, reserved, runs = struct.unpack("<4sHHHHI", header)
    if (magic, width, height, reserved) != (b"DCS1", 1200, 2000, 0):
        raise ValueError("Invalid screenshot header")
    if not 0 < runs <= 128 * 1024:
        raise ValueError("Screenshot exceeds the monitor capture buffer")
    data = bytearray()
    for page in range((runs + 13) // 14):
        packet = receive(fd, 0x5b, 60, page)
        if struct.unpack_from("<HH", packet) != (generation, page):
            raise ValueError("Screenshot changed during transfer")
        for i in range(min(14, runs - page * 14)):
            b, g, r, count = struct.unpack_from("4B", packet, 4 + 4 * i)
            if not count or len(data) + count * 3 > width * height * 3:
                raise ValueError("Invalid screenshot run")
            data.extend(bytes((r, g, b)) * count)
    if len(data) != width * height * 3:
        raise ValueError("Incomplete screenshot")
    return (width, height), bytes(data)


def screenshot(fd, filename):
    from PIL import Image
    path = Path(filename) if filename else OUT / f"screen-{time.time_ns()}.png"
    size, rgb = screen_rgb(fd)
    image = Image.frombytes("RGB", size, rgb)
    with os.fdopen(os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "wb") as stream:
        image.save(stream, format="PNG")
    print(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", nargs="?", default="log",
                        choices=("log", "status", "regs", "break", "step", "continue", "bootloader", "update", "run", "shell", "screenshot"))
    parser.add_argument("line", nargs="?")
    parser.add_argument("--key", action="append", choices=KEYS, default=[])
    parser.add_argument("--follow", action="store_true")
    args = parser.parse_args()
    if args.command != "screenshot" and (args.command == "run") != (args.line is not None):
        parser.error('use run "command" or screenshot [file.png]')
    if (args.key or args.follow) and args.command != "log":
        parser.error("--key and --follow require log mode")
    if args.command == "update":
        from tablet_update import update
        return update()
    with connect() as fd:
        if args.command == "screenshot":
            return screenshot(fd, args.line)
        if args.command == "run":
            return run_line(fd, args.line)
        if args.command == "shell":
            while True:
                try:
                    line = input("tablet> ")
                except (EOFError, KeyboardInterrupt):
                    return
                if line == "exit":
                    return
                if line:
                    try:
                        run_line(fd, line)
                    except ValueError as error:
                        print(error, file=sys.stderr)
        if args.command == "status":
            return describe(fd)
        if args.command == "regs":
            return inspect_client(fd)
        if args.command != "log":
            control(fd, args.command)
            if args.command != "bootloader":
                time.sleep(0.1)
                inspect_client(fd)
                expected = 0 if args.command == "continue" else 1
                if status(fd)[0] != expected:
                    raise ValueError(f"{args.command} did not reach the expected client state")
            return
        cursor = drain(fd, 0)
        for key in args.key:
            if status(fd)[0]:
                raise ValueError("Client stopped")
            send(fd, 0x52, KEYS.index(key) + 1)
            time.sleep(0.15)
            cursor = drain(fd, cursor)
        while args.follow:
            time.sleep(0.1)
            cursor = drain(fd, cursor)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error)) from None
