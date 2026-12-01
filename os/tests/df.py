"""Verify the guest df utility through both boot profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, utility, echo, recovery, device = sys.argv[1:]
portable = b"Filesystem 512-blocks Used Available Capacity Mounted on\n"
device_row = b"/dev 0 0 0 0% /dev\n"
with TemporaryDirectory() as directory:
    directory = Path(directory)
    volume = directory / "df.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        for name, path in (("df", utility), ("echo", echo)):
            program = Path(path).read_bytes()
            entry = tarfile.TarInfo(f"bin/{name}")
            entry.size = len(program)
            entry.mode = 0o755
            archive.addfile(entry, BytesIO(program))
        alias = tarfile.TarInfo("alias")
        alias.type = tarfile.SYMTYPE
        alias.linkname = "/tmp/occupied"
        archive.addfile(alias)

    commands = (
        b"df\n"
        b"df -t /tmp\n"
        b"echo x > /tmp/occupied\n"
        b"df -kP -- /bin/df /alias /dev/null\n"
        b"df -P /missing /tmp\n"
        b"echo $?\n"
        b"df -Pt\n"
        b"echo $?\n"
        b"exit 0\n"
    )
    events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
    blocks = (volume.stat().st_size + 1023) // 1024
    for image, proc in ((direct, b""), (ninep, b"/proc 0 0 /proc\n")):
        expected = (
            b"$ df\nFilesystem Available(512-blocks) Free-inodes Mounted on\n"
            b"/ 0 0 /\n/tmp 2048 32 /tmp\n/dev 0 0 /dev\n" + proc
            + b"$ df -t /tmp\nFilesystem 512-blocks Available Free-inodes Mounted on\n"
            b"/tmp 2048 2048 32 /tmp\n"
            b"$ echo x > /tmp/occupied\n"
            b"$ df -kP -- /bin/df /alias /dev/null\n"
            b"Filesystem 1024-blocks Used Available Capacity Mounted on\n"
            + f"/ {blocks} {blocks} 0 100% /\n".encode()
            + b"/tmp 1024 64 960 7% /tmp\n/dev 0 0 0 0% /dev\n"
            b"$ df -P /missing /tmp\n" + portable
            + b"df: /missing: no such file or directory\n/tmp 2048 128 1920 7% /tmp\n"
            b"$ echo $?\n1\n"
            b"$ df -Pt\ndf: usage: df [-k] [-P|-t] [file...]\n"
            b"$ echo $?\n2\n"
            b"$ exit 0\nconsole: stopped\n"
        )
        result = run(
            [emulator, "run", image, "70000000", "--ram-mib", "16",
             "--disk-ro", str(volume), "--events", str(events)],
            capture_output=True,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (result.stdout, expected, result.stderr)

print("df reports mount lists, path operands, live allocation and diagnostics in both profiles")

for image, diagnostics in (
    (recovery, b"df: /: cannot read filesystem statistics\n"
               b"df: /tmp: cannot read filesystem statistics\n"),
    (device, b""),
):
    result = run([emulator, "run", image, "20000000", "--ram-mib", "16"], capture_output=True)
    assert result.returncode == 0 and b"Halted " in result.stderr, result
    assert result.stdout == portable + diagnostics + device_row + b"console: stopped\n", result

print("df reports the local device filesystem after the archive service exits")
