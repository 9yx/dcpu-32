"""Verify explicit boot arguments and environment inherited through guest exec."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile


emulator, builder, binaries, volume = map(Path, sys.argv[1:])
script = r"""printf '%s\n' "$0" "$1" "$BOOT139" "${HOST_ONLY-unset}"
sh -c 'printf "%s\n" "$BOOT139"'
"""
expected = b"boot-test\none two\nvalue139\nunset\nvalue139\nconsole: stopped\n"
with tempfile.TemporaryDirectory() as directory:
    image = Path(directory) / "boot.bin"
    build = [builder, binaries / "microkernel", binaries / "sh", binaries / "posix-server-9p",
             image, "--archive", binaries / "archive-server"]
    invalid = subprocess.run([*build, "--env", "missing-equals"], capture_output=True, timeout=20)
    assert invalid.returncode != 0 and b"NAME=VALUE" in invalid.stderr and not image.exists(), invalid
    flags = ["--arg", "-c", "--arg", script, "--arg", "boot-test", "--arg", "one two"]
    for index in range(140):
        flags.extend(["--env", f"BOOT{index:03d}=value{index:03d}"])
    subprocess.run([*build, *flags], check=True, timeout=20, env={**os.environ, "HOST_ONLY": "sentinel"})
    run = subprocess.run(
        [emulator, "run", image, "20000000", "--ram-mib", "32", "--disk-ro", volume],
        capture_output=True, timeout=20,
    )
    assert run.returncode == 0 and b"Halted " in run.stderr and run.stdout == expected, run
print("Boot arguments and explicit environment survived guest exec")
