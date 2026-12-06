"""Verify locale-aware expr comparisons and BRE matches in both guest profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)
collation = b"""LC_COLLATE
collating-element <ch> from "ch"
order_start forward
<b>
<a>
<A> <a>
<ch>
UNDEFINED
order_end
END LC_COLLATE
"""
setup = b'localedef -i /collation -f UTF-8 /tmp/expr-locale >/dev/null || exit 99\nexport LOCPATH=/tmp\n'
cases = [
    ("LC_ALL=C.UTF-8 expr 'é🙂x' : '..'", "2", 0),
    ("LC_CTYPE=C.UTF-8 LC_ALL=C expr 'é' : '.*'", "2", 0),
    ("LC_ALL=C.UTF-8 expr 'é' : '.*'", "1", 0),
    ("LC_ALL=C.UTF-8 expr 'Ж9' : '[[:upper:]]'", "1", 0),
    (r"""LC_ALL=ru_RU.CP1251 expr "$(printf '\3009')" : '[[:upper:]]'""", "1", 0),
    (r"LC_ALL=C.UTF-8 expr 'éЖx' : '\(..\)'", "éЖ", 0),
    (r"LC_ALL=C.UTF-8 expr 'xé' : '\(é\)'", "", 1),
    ("LC_COLLATE=expr-locale expr b '<' a", "1", 0),
    ("LC_COLLATE=expr-locale expr A = a", "1", 0),
    ("LC_COLLATE=expr-locale expr A '!=' a", "0", 1),
    ("LC_COLLATE=expr-locale LC_ALL=C expr b '<' a", "0", 1),
    ("LC_ALL=ru_RU.UTF-8 expr ё '<' я", "1", 0),
    ("LC_COLLATE=expr-locale expr 0002 = 2", "1", 0),
    ("LC_COLLATE=expr-locale expr A : '[[=a=]]'", "1", 0),
    ("LC_COLLATE=expr-locale expr chx : '[[.ch.]]'", "2", 0),
    ("LC_ALL=C expr b : '[a-c]'", "1", 0),
]


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.mode = mode
    entry.size = len(data)
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "expr.ustar"
    events = directory / "uart.events"
    checks = setup + b"".join(
        command.encode() + b"\nprintf 'status:%s\\n' \"$?\"\n" for command, _, _ in cases
    )
    expected = b"$ . /checks\n" + b"".join(
        f"{output}\nstatus:{status}\n".encode() for _, output, status in cases
    ) + b"$ exit 0\nconsole: stopped\n"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        for name in ("expr", "localedef", "printf"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        add(archive, "collation", collation)
        add(archive, "checks", checks)

    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in (direct, ninep):
        result = run([emulator, "run", image, "180000000", "--ram-mib", "16",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("expr uses locale ordering, bracket expressions and character counts in both boot profiles")
