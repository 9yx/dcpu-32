#!/usr/bin/env python3
"""Exercise the POSIX head command with both DCPU-32 filesystem profiles."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

LINES = b"".join(f"{line}\n".encode() for line in range(1, 13))
FIRST_TEN = b"".join(LINES.splitlines(keepends=True)[:10])
THREE = b"first\nsecond\nlast"
BINARY = b"\x00\xff\x80Z\n\x00X"
LONG = b"L" * 8192 + b"\n"

GROUPS = (
    (
        (b"head /lines", FIRST_TEN, 0),
        (b"head -n +2 /short", b"single", 0),
        (b"head -c5 /bytes", BINARY[:5], 0),
        (b"head -c 100 /bytes", BINARY, 0),
        (b"head -n 2 /empty", b"", 0),
        (b"head -n1 /long", LONG, 0),
    ),
    (
        (b"head -n1 /short /lines", b"==> /short <==\nsingle\n==> /lines <==\n1\n", 0),
        (b"head -c2 /bytes /short", b"==> /bytes <==\n\x00\xff\n==> /short <==\nsi", 0),
        (b"head -n1 /missing /lines",
         b"head: /missing: cannot read input\n==> /lines <==\n1\n", 1),
        (b"head -n 0 /lines", b"head: -n: expected a positive decimal count\n", 1),
        (b"head -c1 -n1 /lines", b"head: -c and -n are mutually exclusive\n", 1),
        (b"head -n", b"head: -n: expected a positive decimal count\n", 1),
    ),
    (
        (b"(head -n1; cat) </three", THREE, 0),
        (b"cat /three | (head -n1; cat)", THREE, 0),
        (b"(head -c3; cat) </bytes", BINARY, 0),
        (b"cat /bytes | (head -c3; cat)", BINARY, 0),
        (b"head -n1 -- - </three", b"first\n", 0),
        (b"head -n1 - - </three", b"==> - <==\nfirst\n\n==> - <==\nsecond\n", 0),
    ),
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size = len(data)
    entry.mode = mode
    archive.addfile(entry, BytesIO(data))


def main():
    emulator, direct, ninep, binaries = sys.argv[1:]
    bins = Path(binaries)
    with TemporaryDirectory() as directory:
        volume = Path(directory) / "head.ustar"
        events = Path(directory) / "uart.events"
        with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
            entry = tarfile.TarInfo("bin")
            entry.type = tarfile.DIRTYPE
            entry.mode = 0o755
            archive.addfile(entry)
            for name in ("head", "sh", "cat", "printf"):
                add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
            for name, data in (
                ("lines", LINES), ("short", b"single"), ("three", THREE),
                ("bytes", BINARY), ("long", LONG + b"extra\n"), ("empty", b""),
            ):
                add(archive, name, data)
            for index, group in enumerate(GROUPS):
                script = b"".join(command + b"\nprintf '\\nstatus:%s\\n' \"$?\"\n"
                                  for command, _, _ in group)
                add(archive, f"case{index}", script)

        for image in direct, ninep:
            for index, group in enumerate(GROUPS):
                commands = f"sh /case{index}\nexit\n".encode()
                events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
                result = subprocess.run(
                    [emulator, "run", image, "180000000", "--ram-mib", "16",
                     "--disk-ro", volume, "--events", events],
                    capture_output=True, timeout=30,
                )
                assert result.returncode == 0 and b"Halted " in result.stderr, result
                opening = f"$ sh /case{index}\n".encode()
                assert result.stdout.startswith(opening), result.stdout[:100]
                remaining = result.stdout[len(opening):]
                for command, data, status in group:
                    expected = data + f"\nstatus:{status}\n".encode()
                    assert remaining.startswith(expected), (image, command, remaining[:120], expected[:120])
                    remaining = remaining[len(expected):]
                assert remaining == b"$ exit\nconsole: stopped\n", remaining[:120]
    print(f"POSIX head passed {sum(map(len, GROUPS))} cases in each filesystem profile")


if __name__ == "__main__":
    main()
