"""One physical port, one verified TB128FU build, only boot_b."""
import hashlib
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time

from usb_debug import OUT, connect, control, describe, status

SYS = Path("/sys/bus/usb/devices")
BOOT = OUT / "tablet/boot-test.img"
SEAL = OUT / "tablet/tested.sha256"
SLOT_SIZE = 0x6000000


def require(ok, message):
    if not ok:
        raise ValueError(message)


def validate(data, image, tree, build, key):
    require(4096 < len(data) <= SLOT_SIZE and data[:8] == b"ANDROID!", "Invalid boot image")
    require(struct.unpack_from("<9I", data, 8)[:3] == (len(image), 0x40080000, 0)
            and struct.unpack_from("<I", data, 24)[0] == 0
            and struct.unpack_from("<II", data, 36) == (4096, 2), "Unexpected boot layout")
    require(struct.unpack_from("<IQ", data, 1648) == (len(tree), 0x41f00000)
            and tree.startswith(b"\xd0\x0d\xfe\xed"), "Invalid board tree")
    off = 4096 + ((len(image) + 4095) & ~4095)
    require(image[56:60] == b"ARM\x64" and data[4096:4096+len(image)] == image
            and data[off:off+len(tree)] == tree and len(data) == (off+len(tree)+4095) & ~4095,
            "Payload mismatch")
    require(len(build) == 8 and build in image and len(key) == 32 and key in image,
            "Wrong monitor build or key")


def payload(seal=False):
    data = BOOT.read_bytes()
    build = (OUT / "build.id").read_bytes()
    tree = OUT.parents[1] / "local-hardware/ZUI-15-reference/from-boot/base.dtb"
    validate(data, BOOT.with_name("Image").read_bytes(), tree.read_bytes(),
             build, (OUT / "monitor.key").read_bytes())
    digest = hashlib.sha256(data).hexdigest()
    if seal:
        SEAL.write_text(digest + "\n")
    require(SEAL.read_text().strip() == digest, "Run make monitor before updating")
    print(f"build={build.hex()} sha256={digest}", flush=True)
    return data, build


def usb_id(path):
    try:
        return ":".join((path / name).read_text().strip() for name in ("idVendor", "idProduct"))
    except FileNotFoundError:
        return None


def one_port(ids):
    found = [p for p in SYS.iterdir() if usb_id(p) in ids]
    require(len(found) == 1, "Expected exactly one matching USB port")
    return found[0]


def wait(path, expected, timeout=60):
    deadline = time.monotonic() + timeout
    detached = False
    while time.monotonic() < deadline:
        current = usb_id(path)
        if current == expected:
            time.sleep(0.7)
            return
        if current is None:
            detached = True
        if detached and expected == "18d1:d00d" and current == "1209:0001":
            raise ValueError("Monitor returned instead of Fastboot. Check the build before retrying.")
        time.sleep(0.25)
    raise TimeoutError(f"{path.name}: expected {expected}, found {usb_id(path)}")


def flash(port, image, fastboot):
    def run(*args, timeout=60):
        proc = subprocess.run([fastboot, "-s", "usb:" + port.name, *args], timeout=timeout,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        require(proc.returncode == 0 and "FAILED" not in proc.stdout, proc.stdout.strip())
        return proc.stdout

    def check(name, expected):
        value = run("getvar", name, timeout=8)
        require(f"{name}: {expected}" in value.splitlines(), f"Unexpected {name}: {value.strip()}")

    def verify(userspace):
        check("product", "TB128FU" if userspace else "P89990GA1")
        check("is-userspace", "yes" if userspace else "no")
        for name, value in (("current-slot","b"), ("unlocked","yes"),
                            ("slot-successful:a","yes"), ("slot-unbootable:a","no")):
            check(name, value)
        if userspace:
            check("snapshot-update-status", "none")
            check("partition-size:boot_b", hex(SLOT_SIZE))
        else:
            check("slot-unbootable:b","no")
            count = run("getvar", "slot-retry-count:b", timeout=8)
            require(re.search(r"^slot-retry-count:b: [1-7]$", count, re.M), "B has no retries")

    if usb_id(port) == "18d1:d00d":
        verify(False)
        print("Entering fastbootd", flush=True)
        run("reboot", "fastboot")
        wait(port, "18d1:4ee0")
    require(usb_id(port) == "18d1:4ee0", "Expected fastbootd")
    verify(True)
    print("Writing boot_b", flush=True)
    print(run("flash", "boot_b", str(image)), flush=True)
    run("--set-active=b")
    run("reboot", "bootloader")
    wait(port, "18d1:d00d")
    verify(False)
    run("reboot")


def update(bootstrap=False):
    data, build = payload()
    fastboot = os.getenv("FASTBOOT") or shutil.which("fastboot") or OUT / "tools/platform-tools/fastboot"
    require(os.access(fastboot, os.X_OK), "Set FASTBOOT to Android platform-tools fastboot")
    with tempfile.TemporaryDirectory(dir=OUT) as directory:
        image = Path(directory) / "boot.img"
        image.write_bytes(data)
        if bootstrap:
            port = one_port({"18d1:d00d", "18d1:4ee0"})
        else:
            port = one_port({"1209:0001"})
            with connect() as fd:
                describe(fd)
                control(fd, "bootloader")
            wait(port, "18d1:d00d")
        flash(port, image, fastboot)
    wait(port, "1209:0001")
    with connect() as fd:
        describe(fd)
        state, _, actual, _ = status(fd)
        require(actual == build and state == 0, "New build did not return healthy")
        print("Verified new USB monitor")


if __name__ == "__main__":
    if sys.argv[1:] == ["seal"]:
        payload(seal=True)
    elif sys.argv[1:] == ["bootstrap"]:
        update(bootstrap=True)
    else:
        raise SystemExit("Use usb_debug.py update or tablet_update.py bootstrap")
