"""Run guest m4 through the published POSIX shell in both boot profiles."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = br"""set -e
m4 /macros
m4 -DVALUE=one /value -UVALUE /value -D VALUE=two /value
m4 -s /value
m4 -- /value
m4 - < /value
if printf 'm4exit(7)\n' | m4; then exit 90; else test "$?" -eq 7; fi
echo m4-ok
"""
macros = br"""define(`show',`[$1:$2]')dnl
show(`alpha',`beta')
pushdef(`show',`temporary')dnl
show
popdef(`show')dnl
show(1,2)
eval((3+4)*5)
include(`/part')dnl
divert(1)dnl
deferred
divert(0)dnl
first
undivert(1)dnl
syscmd(`echo child')dnl
sysval
"""
expected = (
    b"$ sh /checks\n[alpha:beta]\ntemporary\n[1:2]\n35\nincluded\nfirst\ndeferred\nchild\n0\n"
    b'one\nVALUE\ntwo\n#line 1 "/value"\nVALUE\nVALUE\nVALUE\nm4-ok\n$ exit\nconsole: stopped\n'
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    path = Path(directory)
    volume = path / "m4.ustar"
    events = path / "events"
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("m4", "echo", "printf", "sh"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        add(archive, "value", b"VALUE\n")
        add(archive, "part", b"included\n")
        add(archive, "macros", macros)
        add(archive, "checks", script)
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "120000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result)
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("POSIX m4 passed macro scopes, eval, include, diversion, commands and option ordering in both profiles")
