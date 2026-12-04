"""Verify VirtIO block writes survive a guest reboot and read-only reattach."""
import argparse
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("emulator")
parser.add_argument("image_tool")
parser.add_argument("bins", type=Path)
parser.add_argument("formatter")
args = parser.parse_args()
with TemporaryDirectory() as directory:
    root = Path(directory)
    volume = root / "volume.img"
    subprocess.run([args.formatter, "new", volume, "16", "DCPU", "--cluster-size", "4096"], check=True)
    for operation, mode in [("--allocate", "--disk"), ("--allocate-verify", "--disk-ro")]:
        image = root / "boot.bin"
        subprocess.run([args.image_tool, args.bins / "microkernel", args.bins / "exfat-probe",
                        args.bins / "posix-server-9p", image, "--archive", args.bins / "exfat-server",
                        "--arg", operation], check=True)
        result = subprocess.run([args.emulator, "run", image, "120000000", "--ram-mib", "64",
                                 "--virtio-blk", mode, volume], capture_output=True, check=True)
        assert result.stdout == b"exFAT reservation ok\nconsole: stopped\n", result
        assert b"Halted steps=" in result.stderr, result
    print("VirtIO-blk exFAT data, file size and sparse tail survived read-only reattach")
