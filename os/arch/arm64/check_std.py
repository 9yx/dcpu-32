"""Inspect the terminal transcript written by the QEMU-only std probe."""
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from check_tablet import DTS


def check(image):
    with tempfile.TemporaryDirectory() as work:
        ram = Path(work) / "ram"
        tree = Path(work) / "tablet.dtb"
        subprocess.run(["dtc", "-I", "dts", "-O", "dtb", "-o", tree],
                       input=DTS.encode(), check=True)
        command = ["qemu-system-aarch64", "-machine", "virt,memory-backend=mem",
                   "-cpu", "cortex-a53", "-object",
                   f"memory-backend-file,id=mem,size=512M,mem-path={ram},share=on",
                   "-m", "512M", "-nodefaults", "-display", "none",
                   "-kernel", image, "-dtb", tree]
        with subprocess.Popen(command) as proc:
            try:
                output = b""
                deadline = time.monotonic() + 10
                while time.monotonic() < deadline and proc.poll() is None:
                    time.sleep(0.1)
                    if ram.exists():
                        with ram.open("rb") as f:
                            f.seek(0x40780000 - 0x40000000)
                            output = f.read(4096).rstrip(b"\0")
                        if output.replace(b"\r\n", b"\n") == b"guest std ok\n":
                            print("ARM64 guest std ok")
                            return
                raise RuntimeError(f"guest terminal: {output!r}")
            finally:
                proc.terminate()


if __name__ == "__main__":
    check(sys.argv[1])
