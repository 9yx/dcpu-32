"""Verify the guest du utility through both boot profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, utility, echo, ln, mkdir = sys.argv[1:]
programs = {"du": utility, "echo": echo, "ln": ln, "mkdir": mkdir}
archive_blocks = (Path(utility).stat().st_size + 511) // 512
cases = [
    ("mkdir /tmp/tree /tmp/tree/left /tmp/tree/right", []),
    ("echo x > /tmp/tree/left/x", []),
    ("ln /tmp/tree/left/x /tmp/tree/left/link", []),
    ("echo y > /tmp/tree/right/y", []),
    ("du /tmp/tree", ["1 /tmp/tree/left", "1 /tmp/tree/right", "2 /tmp/tree"]),
    ("du -a /tmp/tree/left", ["1 /tmp/tree/left/x", "1 /tmp/tree/left"]),
    ("du -k -- /tmp/tree/left/x /tmp/tree/left/link", ["1 /tmp/tree/left/x"]),
    ("du /tmp/tree/right/y /tmp/tree/right/y", ["1 /tmp/tree/right/y"]),
    ("du -s /tmp/tree/left/x /tmp/tree", ["1 /tmp/tree/left/x", "1 /tmp/tree"]),
    ("du -s /tmp/tree /tmp/tree/left", ["2 /tmp/tree"]),
    ("du -Hs /alias /tmp/tree", ["2 /alias"]),
    ("du -s /bin/du /bin/du-alias", [f"{archive_blocks} /bin/du"]),
    ("cd /tmp/tree", []),
    ("du -s", ["2 ."]),
    ("du -s /alias", ["0 /alias"]),
    ("du -Hs /alias", ["2 /alias"]),
    ("ln -s /bin/du /tmp/tree/cross", []),
    ("du -Lxs /tmp/tree", ["2 /tmp/tree"]),
    ("du -Ls /tmp/tree", [f"{2 + archive_blocks} /tmp/tree"]),
    ("du -LHs /alias", ["3 /alias"]),
    ("ln -s /bin/du /tmp/tree/cross-again", []),
    ("ln -s /tmp/tree /tmp/tree/cycle", []),
    ("du -Ls /tmp/tree", ["du: /tmp/tree/cycle: directory cycle",
                         f"{2 + archive_blocks} /tmp/tree"]),
    ("echo $?", ["1"]),
    ("du -s /missing /tmp/tree/right",
     ["du: /missing: no such file or directory", "1 /tmp/tree/right"]),
    ("echo $?", ["1"]),
    ("du -as", ["du: usage: du [-a|-s] [-kx] [-H|-L] [file...]"]),
    ("echo $?", ["2"]),
]

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "du.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        for name, path in programs.items():
            contents = Path(path).read_bytes()
            entry = tarfile.TarInfo(f"bin/{name}")
            entry.size = len(contents)
            entry.mode = 0o755
            archive.addfile(entry, BytesIO(contents))
        hardlink = tarfile.TarInfo("bin/du-alias")
        hardlink.type = tarfile.LNKTYPE
        hardlink.linkname = "bin/du"
        archive.addfile(hardlink)
        alias = tarfile.TarInfo("alias")
        alias.type = tarfile.SYMTYPE
        alias.linkname = "/tmp/tree"
        archive.addfile(alias)
        script = "".join(
            f"echo DU-CHECK-{index}\n"
            + ('echo "$status"' if command == "echo $?" else command)
            + "\nstatus=$?\n"
            for index, (command, _) in enumerate(cases)
        ).encode()
        entry = tarfile.TarInfo("checks")
        entry.size = len(script)
        archive.addfile(entry, BytesIO(script))

    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in (direct, ninep):
        result = run(
            [emulator, "run", image, "180000000", "--ram-mib", "16",
             "--disk-ro", str(volume), "--events", str(events)],
            capture_output=True,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        lines = iter(result.stdout.decode().splitlines())
        assert next(lines, None) == "$ . /checks", result
        for index, (command, expected) in enumerate(cases):
            assert next(lines, None) == f"DU-CHECK-{index}", (image, command, result.stdout)
            output = [next(lines, None) for _ in expected]
            if command == "du -a /tmp/tree/left" and output[0] == "1 /tmp/tree/left/link":
                output[0] = "1 /tmp/tree/left/x"
            assert output == expected, (image, command, output, expected, result.stdout)
        assert list(lines) == ["$ exit 0", "console: stopped"], (image, result.stdout)

print("du reports allocated blocks, counts each inode once across operands and honors mount boundaries in both profiles")
