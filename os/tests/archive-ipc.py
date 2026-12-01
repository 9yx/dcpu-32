#!/usr/bin/env python3
"""Boot init, a POSIX-slot probe, and the isolated file services."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, image, *writable_images = sys.argv[1:]
with TemporaryDirectory() as directory:
    disk = Path(directory) / "files.ustar"
    for data in (b"9P through an isolated guest\n", b"same clients and different bytes\n"):
        with tarfile.open(disk, "w", format=tarfile.USTAR_FORMAT) as archive:
            entry = tarfile.TarInfo("data")
            entry.size = len(data)
            archive.addfile(entry, BytesIO(data))
            link = tarfile.TarInfo("alias")
            link.type = tarfile.SYMTYPE
            link.linkname = entry.name
            archive.addfile(link)
            page = bytes(range(256)) * 16
            block = tarfile.TarInfo("block")
            block.size = len(page)
            archive.addfile(block, BytesIO(page))
        result = run(
            [emulator, "run", image, "2000000", "--ram-mib", "16", "--disk-ro", str(disk)],
            capture_output=True, check=True,
        )
        assert result.stdout == data + b"microkernel: init\nEBADF ok\narchive IPC stopped\n", result
print("9P IPC read a full page in one reply and followed a link with an outstanding POSIX call")

for image in writable_images:
    result = run(
        [emulator, "run", image, "9000000", "--ram-mib", "16"],
        capture_output=True, check=True,
    )
    assert result.stdout == (b"9P tmpfs metadata, links and rename anchors OK\n"
                             b"9P tmpfs writes and fid lifetimes OK\n"
                             b"microkernel: init\nEBADF ok\narchive IPC stopped\n"), result
    print("9P IPC validated writable tmpfs, credentials, links, metadata and rename anchors")
