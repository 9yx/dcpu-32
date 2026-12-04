"""Verify tput control sequences and exit statuses in the guest."""
from io import BytesIO
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
import sys
import tarfile

emulator, direct, ninep, binaries = sys.argv[1:]
script = br"""unset TERM
tput clear || exit 11
TERM= tput -- init || exit 12
TERM=xterm-256color tput reset || exit 13
TERM=dumb tput clear init reset || exit 14
TERM=unknown tput -T vt510 clear || exit 15
TERM=dumb tput -Txterm init || exit 16
tput init invalid clear
test "$?" -eq 4 || exit 17
TERM=unknown tput clear
test "$?" -eq 3 || exit 18
tput -T
test "$?" -eq 2 || exit 19
tput
test "$?" -eq 2 || exit 20
tput clear 1>&-
test "$?" -eq 5 || exit 21
printf 'tput passed\n'
"""
clear = b"\x1b[H\x1b[2J"
initialize = b"\x1b[!p\x1b[?7h"
usage = b"tput: usage: tput [-T type] clear|init|reset ...\n"
expected = (
    b"$ sh /checks\n"
    + clear + initialize + initialize + clear
    + clear + initialize + initialize
    + b"tput: invalid: invalid operand\n" + clear
    + b"tput: unknown: unknown terminal type\n"
    + usage + usage
    + b"tput: cannot write standard output\n"
    b"tput passed\n$ exit $?\nconsole: stopped\n"
)

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "tput.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        files = [(f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
                 for name in ("sh", "tput", "printf")]
        files.append(("checks", script, 0o644))
        for name, data, mode in files:
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), mode
            archive.addfile(entry, BytesIO(data))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit $?\n"))
    for image in direct, ninep:
        result = run([emulator, "run", image, "85000000", "--ram-mib", "16",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected)

print("POSIX tput passed in both guest profiles")
