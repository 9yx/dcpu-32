"""Check the guest C tags producer and consume its output from more."""
from io import BytesIO
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
import sys
import tarfile

emulator, direct, ninep, binaries = sys.argv[1:]

source = br"""/* #define GHOST(x) (x) */
#define SCALE(x) ((x) \
                 * 2)
#define PLAIN (2)
typedef int Number, *NumberPtr;
typedef int (*Callback)(int);
typedef struct {
    int part;
} Pair;
int prototype(int value);
static int
twice(int value)
{
    char *text = "int fake(void) {";
    return SCALE(value);
}
int (*factory(void))(int) { return twice; }
static int legacy(value, adjustment, apply)
    register int value, adjustment;
    int (*apply)(int);
{
    return apply(value) + adjustment;
}
static int (*old_factory(unused))(int)
    int unused;
{
    return twice;
}
int main(void) { return twice(1); }
"""
header = b"typedef unsigned Extra;\n#define/**/ INCR(x) ((x) + 1)\n"
spliced = br"""#def\
ine CON\
NECT(a) (a)
/\
* int phantom(void) { return 0; } *\
/
/\
/ int hidden(void) { return 0; }
typedef unsig\
ned Split;
typedef int Nex\
\
t;
static int spli\
t(Split n) { return CONNECT(n); }
"""
symbols = {
    b"Callback": 6, b"Mexample": 29, b"Number": 5, b"NumberPtr": 5,
    b"Pair": 9, b"SCALE": 2, b"factory": 17, b"legacy": 18,
    b"old_factory": 24, b"twice": 12,
}


def tags(definitions):
    records = []
    for name, file, text, line in definitions:
        content = text.splitlines()[line - 1]
        pattern = content.replace(b"\\", b"\\\\").replace(b"/", b"\\/")
        records.append(name + b"\t" + file + b"\t/^" + pattern + b"$/\n")
    return b"".join(sorted(records))


definitions = [(name, b"/example.c", source, line) for name, line in sorted(symbols.items())]
definitions += [
    (name, b"/spliced.c", spliced, line)
    for name, line in [(b"CONNECT", 1), (b"Next", 11), (b"Split", 10), (b"split", 14)]
]
index = b"".join(
    name + b" " + str(line).encode() + b" " + file + b" " + text.splitlines()[line - 1] + b"\n"
    for name, file, text, line in sorted(definitions)
)

checks = br"""set -e
cd /tmp
ctags -x -f unused /example.c /spliced.c >index
test ! -e unused
cmp index /expected-index
ctags /example.c /spliced.c
cmp tags /expected-tags
ctags -f custom /example.c /spliced.c
ctags -a -f custom /extra.h
cmp custom /expected-combined
if ctags -a -f custom /missing.c; then exit 31; fi
cmp custom /expected-combined
more -en2 -t Mexample
more -en3 -t split
printf 'ctags passed\n'
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "ctags.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        files = [(f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
                 for name in ("sh", "ctags", "more", "cmp", "test", "printf")]
        files += [
            ("checks", checks, 0o644),
            ("example.c", source, 0o644),
            ("extra.h", header, 0o644),
            ("spliced.c", spliced, 0o644),
            ("expected-index", index, 0o644),
            ("expected-tags", tags(definitions), 0o644),
            ("expected-combined", tags(definitions + [
                (b"Extra", b"/extra.h", header, 1),
                (b"INCR", b"/extra.h", header, 2),
            ]), 0o644),
        ]
        for name, data, mode in files:
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), mode
            archive.addfile(entry, BytesIO(data))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit $?\n"))
    for image in direct, ninep:
        result = run([emulator, "run", image, "260000000", "--ram-mib", "16",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert b"int main(void) { return twice(1); }\n" in result.stdout, result
        assert b"static int spli\\\nt(Split n) { return CONNECT(n); }\nctags passed\n" in result.stdout, result
print("Guest ctags produced sorted tags, cross-references and a working more -t target in both profiles")
