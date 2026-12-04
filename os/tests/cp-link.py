"""Check replacement of a symbolic-link destination on a full tmpfs."""
from io import BytesIO
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
import sys
import tarfile

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)

checks = br"""set -e
cd /tmp
ln -s reference source
printf 'original\n' >target
ln target backup
for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14; do
    : >fill.$i
done
if printf '' 2>/dev/null >overflow; then exit 30; fi
if cp -P source target 2>/dev/null; then exit 31; fi
if ! test target -ef backup; then
    printf 'destination lost\n'
    exit 32
fi
test "$(cat target)" = original
set -- .cp-*
test "$1" = '.cp-*'

rm fill.*
printf 'reference contents\n' >reference
printf 'n\n' | cp -Pi source target 2>/dev/null
test target -ef backup
cp -Pp source target
test -L target
test "$(cat target)" = 'reference contents'
test "$(cat backup)" = original
set -- .cp-*
test "$1" = '.cp-*'
printf 'symbolic replacement passed\n'
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "cp-link.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        files = [(f"bin/{name}", (bins / name).read_bytes(), 0o755)
                 for name in ("sh", "cp", "ln", "rm", "printf", "cat")]
        files.append(("checks", checks, 0o644))
        for name, data, mode in files:
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), mode
            archive.addfile(entry, BytesIO(data))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit $?\n"))
    for image in (direct, ninep):
        result = run([emulator, "run", image, "180000000", "--ram-mib", "16",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == b"$ sh /checks\nsymbolic replacement passed\n$ exit $?\nconsole: stopped\n", result

print("cp preserves the destination on failed symbolic replacement in both profiles")
