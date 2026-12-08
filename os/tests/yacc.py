"""Generate and inspect yacc output in both guest filesystem profiles."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries, *outputs = sys.argv[1:]
script = br"""set -e
cd /tmp
yacc -dltv -b calc -p calc /grammar
printf 'PREFIX_HEADER\n'
cat calc.tab.h
printf 'PREFIX_SOURCE\n'
cat calc.tab.c
printf 'PREFIX_REPORT\n'
cat calc.output
printf 'PORTABLE_SOURCE\n'
yacc -l /grammar
cat y.tab.c
printf 'SOURCE_END\n'
if yacc /missing 2>/dev/null; then exit 90; fi
echo yacc-ok
"""
grammar = b"""%{
#include <stdio.h>
int yylex(void);
int yyerror(const char *);
%}
%token WORD
%%
start : WORD { puts("accepted"); } ;
%%
int yylex(void)
{
    int c;
    do { c = getchar(); } while (c == '\\n');
    return c == EOF ? 0 : (c == 'a' ? WORD : c);
}
"""


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


def section(text, marker):
    before, found, after = text.partition(marker + b"\n")
    assert found, (marker, text[-1000:])
    return before, after


with TemporaryDirectory() as directory:
    path = Path(directory)
    volume = path / "yacc.ustar"
    events = path / "events"
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("yacc", "cat", "printf", "echo", "sh"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        add(archive, "grammar", grammar)
        add(archive, "checks", script)
    generated = []
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "250000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout[-1000:])
        startup, rest = section(result.stdout, b"PREFIX_HEADER")
        header, rest = section(rest, b"PREFIX_SOURCE")
        source, rest = section(rest, b"PREFIX_REPORT")
        report, rest = section(rest, b"PORTABLE_SOURCE")
        portable, end = section(rest, b"SOURCE_END")
        assert startup == b"$ sh /checks\n", (image, startup)
        assert end == b"yacc-ok\n$ exit\nconsole: stopped\n", (image, end)
        assert b"#define WORD 257" in header, (image, header)
        assert b"#define yyparse calcparse" in source and b"#define yylex calclex" in source, image
        assert b"#define YYDEBUG 1" in source and b"#line" not in source, image
        assert b"state 0" in report and b"start : WORD" in report, (image, report)
        assert b'puts("accepted");' in portable and b"#line" not in portable, image
        generated.append(portable)
    assert generated[0] == generated[1], "the generated parsers differ between profiles"
    if outputs:
        Path(outputs[0]).write_bytes(generated[1])

print("POSIX yacc generated matching C source and passed header, prefix, report, and diagnostics checks in both profiles")
