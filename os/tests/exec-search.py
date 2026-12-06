"""Run the executable search, shell fallback and C vector/list calls in the guest."""
import io
from pathlib import Path
import struct
import subprocess
import sys
import tarfile
import tempfile

emulator, probe, shell, *images = sys.argv[1:]
script = (b'test "$0" = /scripts/check && test "$#" = 1 && '
          b'test "$1" = "hello world" && test "$EXEC_MARK" = kept && exit 71\nexit 11\n')
foreign = bytearray(Path(probe).read_bytes())
struct.pack_into("<H", foreign, 18, 3)  # ELF e_machine = EM_386

# Add an initialized segment that crosses the old file ceiling, followed by
# two zero-filled pages. The probe reads the markers after exec.
large_bytes = 1024 * 1024
large = bytearray(Path(probe).read_bytes())
offset = (len(large) + 4095) & ~4095
data_bytes = large_bytes - offset
assert data_bytes > 512 * 1024
table, = struct.unpack_from("<I", large, 28)
count, = struct.unpack_from("<H", large, 44)
assert table + (count + 1) * 32 <= 4096
struct.pack_into("<H", large, 44, count + 1)
struct.pack_into("<8I", large, table + count * 32, 1, offset, 0x800000, 0,
                 data_bytes, data_bytes + 8192, 6, 4096)
large.extend(bytes(large_bytes - len(large)))
large[offset], large[-1] = 0x52, 0x9a
struct.pack_into("<I", large, offset + 4, data_bytes)

oversized = bytearray(large)
# The file fits in staging. Its virtual segment alone needs more than board RAM.
struct.pack_into("<I", oversized, table + count * 32 + 20, 32 * 1024 * 1024)

with tempfile.TemporaryDirectory() as tmp:
    volume = Path(tmp) / "exec-search.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for name in ("bin", "denied", "scripts"):
            entry = tarfile.TarInfo(name)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        for name, data, mode in (
            ("bin/sh", Path(shell).read_bytes(), 0o755),
            ("bin/exec-search-probe", Path(probe).read_bytes(), 0o755),
            ("bin/foreign", foreign, 0o755),
            ("bin/large", large, 0o755),
            ("bin/oversized", oversized, 0o755),
            ("scripts/foreign", b"exit 99\n", 0o755),
            ("denied/check", b"exit 90\n", 0o644),
            ("scripts/check", script, 0o755),
            ("scripts/-check", b'test "$0" = "-check" && exit 74\nexit 12\n', 0o755),
        ):
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), mode
            archive.addfile(entry, io.BytesIO(data))

        # A gap between load segments and a non-loadable tail both exceed guest RAM.
        with (Path(tmp) / "sparse").open("w+b") as sparse:
            gap_end = 36 * 1024 * 1024
            metadata = large[:offset]
            struct.pack_into("<I", metadata, table + count * 32 + 4, gap_end)
            sparse.write(metadata)
            sparse.seek(gap_end)
            sparse.write(memoryview(large)[offset:])
            sparse.truncate(40 * 1024 * 1024)
            sparse.seek(0)
            entry = tarfile.TarInfo("bin/sparse")
            entry.size, entry.mode = 40 * 1024 * 1024, 0o755
            archive.addfile(entry, sparse)

    for image in images:
        result = subprocess.run(
            [emulator, "run", image, "250000000", "--ram-mib", "32", "--disk-ro", str(volume)],
            capture_output=True, timeout=45,
        )
        assert result.returncode == 0, result
        assert result.stdout == b"exec family ok\nconsole: stopped\n", result
        assert b"Halted " in result.stderr, result
print("POSIX exec family passed with a 40 MiB sparse ELF, ENOMEM rollback, PATH and C argv/envp")
