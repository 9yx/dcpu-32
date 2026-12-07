#!/usr/bin/env python3
"""Exercise the guest lex and yacc entry points and extract generated C."""
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


def add(archive, path, data, mode=0o644):
    entry = tarfile.TarInfo(path)
    entry.mode = mode
    entry.size = len(data)
    archive.addfile(entry, io.BytesIO(data))


def extract(output, start, end):
    return output.split(start + b"\n", 1)[1].split(end + b"\n", 1)[0]


emulator, direct, ninep, binaries, *outputs = sys.argv[1:]
standalone = br"""%{
#include <stdio.h>
%}
%%
[0-9]+ printf("<%s>", yytext);
%%
"""
scanner = br"""%{
#include <stdlib.h>
#include "y.tab.h"
extern int yylval;
%}
%%
[0-9]+ { yylval = atoi(yytext); return NUMBER; }
\n     ;
.      return yytext[0];
%%
"""
grammar = br"""%{
#include <stdio.h>
int yylex(void);
int yyerror(const char *);
%}
%token NUMBER
%%
input : NUMBER '+' NUMBER { printf("%d\n", $1 + $3); } ;
%%
"""
script = b"""set -e
cd /tmp
lex -t /standalone.l > standalone.c
lex -n /scanner.l
yacc -d -l /grammar.y
echo STANDALONE_BEGIN
cat standalone.c
echo SCANNER_BEGIN
cat lex.yy.c
echo HEADER_BEGIN
cat y.tab.h
echo PARSER_BEGIN
cat y.tab.c
echo GENERATION_END
echo lex-ok
"""

with tempfile.TemporaryDirectory() as work:
    volume = Path(work) / "shell.ustar"
    events = Path(work) / "events"
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        for name in ("lex", "m4", "yacc", "cat", "echo", "sh"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        add(archive, "standalone.l", standalone)
        add(archive, "scanner.l", scanner)
        add(archive, "grammar.y", grammar)
        add(archive, "checks", script)
    generated = []
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "3200000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=180,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout[-1000:])
        assert result.stdout.endswith(b"GENERATION_END\nlex-ok\n$ exit\nconsole: stopped\n"), (image, result.stdout[-1000:])
        standalone_c = extract(result.stdout, b"STANDALONE_BEGIN", b"SCANNER_BEGIN")
        scanner_c = extract(result.stdout, b"SCANNER_BEGIN", b"HEADER_BEGIN")
        header = extract(result.stdout, b"HEADER_BEGIN", b"PARSER_BEGIN")
        parser = extract(result.stdout, b"PARSER_BEGIN", b"GENERATION_END")
        assert b'printf("<%s>", yytext);' in standalone_c, image
        assert b"return NUMBER;" in scanner_c and b"#define NUMBER 257" in header, image
        assert b"YYSTYPE yyval;" in parser, image
        generated.append((standalone_c, scanner_c, header, parser))
    assert generated[0] == generated[1], "the generated C differs between guest profiles"
    if outputs:
        for name, data in zip(("standalone.c", "lex.yy.c", "y.tab.h", "y.tab.c"), generated[1], strict=True):
            (Path(outputs[0]) / name).write_bytes(data)

print("POSIX lex and yacc generated identical scanner and parser sources in both guest profiles")
