"""Verify environment replacement and PATH lookup in both guest profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, binaries, *images = sys.argv[1:]
bins = Path(binaries)
checks = br"""env -i /bin/env
printf 'empty=%s\n' "$?"
env -i B=old A=first EMPTY= B=last 'A=two=three' /bin/env
env -i -- 'RAW=a b' 'BYTE=\xFF'
KEEP=outer PATH=/tools /bin/env inspect 'x y' ARG=argument
printf 'inherited-status=%s\n' "$?"
KEEP=outer env -i PATH=/tools MARK=added inspect 'x y' ARG=argument
printf 'cleared-status=%s\n' "$?"
cd /tools
env -i PATH= inspect '' ''
printf 'current-status=%s\n' "$?"
env -i printf 'default-path\n'
env -i PATH=/missing printf 'wrong lookup\n'
printf 'not-found=%s\n' "$?"
env -i /blocked
printf 'not-executable=%s\n' "$?"
env -i ONE=foo >&-
printf 'write-error=%s\n' "$?"
""".replace(br"\xFF", b"\xff")
inspect = br"""/bin/printf 'path=<%s> keep=<%s> mark=<%s> args=<%s>/<%s>\n' "$PATH" "${KEEP-unset}" "${MARK-unset}" "$1" "$2"
exit 37
"""
expected = b"""$ . /checks
empty=0
A=two=three
B=last
EMPTY=
BYTE=\xff
RAW=a b
path=</tools> keep=<outer> mark=<unset> args=<x y>/<ARG=argument>
inherited-status=37
path=</tools> keep=<unset> mark=<added> args=<x y>/<ARG=argument>
cleared-status=37
path=<> keep=<unset> mark=<unset> args=<>/<>
current-status=37
default-path
env: printf: not found
not-found=127
env: /blocked: cannot execute
not-executable=126
env: cannot write stdout
write-error=1
$ exit 0
console: stopped
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "env.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for name in ("bin", "tools"):
            entry = tarfile.TarInfo(name)
            entry.type = tarfile.DIRTYPE
            entry.mode = 0o755
            archive.addfile(entry)
        for name in ("sh", "env", "printf"):
            path = bins / name
            entry = archive.gettarinfo(path, arcname=f"bin/{name}")
            entry.mode = 0o755
            with path.open("rb") as program:
                archive.addfile(entry, program)
        for name, contents, mode in (("checks", checks, 0o644), ("tools/inspect", inspect, 0o755),
                                     ("blocked", b"exit 0\n", 0o644)):
            entry = tarfile.TarInfo(name)
            entry.size = len(contents)
            entry.mode = mode
            archive.addfile(entry, BytesIO(contents))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in images:
        result = run([emulator, "run", image, "200000000", "--ram-mib", "16",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("env replaces bindings, searches the resulting PATH, and keeps utility status in both profiles")
