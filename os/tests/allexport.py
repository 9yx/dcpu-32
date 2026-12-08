"""Check shell allexport by reading the actual environment after exec."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)

cases = (
    (br"""sh -a -c 'X=cli; programs-probe --environment X'""", b"X=cli\n"),
    (br"""sh -ac 'echo "$-"; X=grouped; programs-probe --environment X'""", b"a\nX=grouped\n"),
    (br"""sh -o allexport -c 'X=named; programs-probe --environment X'""", b"X=named\n"),
    (br"""sh -a /assignments""", b"FILE=loaded\n"),
    (br"""sh -c 'set -a; . /assignments'""", b"FILE=loaded\n"),
    (br"""sh -c 'A=old; set -a; programs-probe --environment A; A=assigned; programs-probe --environment A'""",
     b"A=<unset>\nA=assigned\n"),
    (br"""sh -a -c 'A=one; set +a; A=two; B=hidden; programs-probe --environment A B'""",
     b"A=two\nB=<unset>\n"),
    (br"""sh -a -c 'A=exported; unset A; set +a; A=local; programs-probe --environment A'""",
     b"A=<unset>\n"),
    (br"""sh -a -c 'set +o >/tmp/allexport; set +o allexport; . /tmp/allexport; X=reloaded; programs-probe --environment X'""",
     b"X=reloaded\n"),
    (br"""sh -a -c 'EMPTY=; readonly ASSIGNED=defined; readonly BARE; programs-probe --environment EMPTY ASSIGNED BARE'""",
     b"EMPTY=\nASSIGNED=defined\nBARE=<unset>\n"),
    (br"""sh -c 'X=local; set -a; X=temporary programs-probe --environment X; echo "$X"; programs-probe --environment X'""",
     b"X=temporary\nlocal\nX=<unset>\n"),
    (br"""sh -a -c 'SPECIAL=kept :; programs-probe --environment SPECIAL'""", b"SPECIAL=kept\n"),
    (br"""sh -a -c 'IFS=: read R1 R2 </fields; programs-probe --environment R1 R2 IFS'""",
     b"R1=first\nR2=remaining\nIFS=<unset>\n"),
    (br"""sh -a -c 'getopts ":a:" OPT -a car; programs-probe --environment OPT OPTARG OPTIND'""",
     b"OPT=a\nOPTARG=car\nOPTIND=3\n"),
    (br"""sh -a -c 'getopts ":a:" OPT -a car; getopts ":a:" OPT -a car; programs-probe --environment OPT OPTARG OPTIND'""",
     b"OPT=?\nOPTARG=<unset>\nOPTIND=3\n"),
    (br"""sh -a -c 'unset PWD OLDPWD; cd /tmp; programs-probe --environment PWD OLDPWD'""",
     b"PWD=/tmp\nOLDPWD=/\n"),
    (br"""sh -a -c 'for TOKEN in one two; do programs-probe --environment TOKEN; done'""",
     b"TOKEN=one\nTOKEN=two\n"),
    (br"""sh -a -c ': "${DEFAULT:=assigned}"; : "$((TOTAL=4))"; programs-probe --environment DEFAULT TOTAL'""",
     b"DEFAULT=assigned\nTOTAL=4\n"),
    (br"""sh -a -c 'echo "$(SUB=child; programs-probe --environment SUB)"; programs-probe --environment SUB'""",
     b"SUB=child\nSUB=<unset>\n"),
    (br"""sh -a -c '(OFF=child; set +a; HIDDEN=x; programs-probe --environment OFF HIDDEN); ON=parent; programs-probe --environment ON OFF'""",
     b"OFF=child\nHIDDEN=<unset>\nON=parent\nOFF=<unset>\n"),
    (br"""sh -a -c 'f() { FROM_FUNCTION=value; }; f; programs-probe --environment FROM_FUNCTION'""",
     b"FROM_FUNCTION=value\n"),
    (br"""sh -a -c 'EXEC=replaced; exec programs-probe --environment EXEC'""", b"EXEC=replaced\n"),
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "allexport.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "echo", "printf", "programs-probe"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        add(archive, "assignments", b"FILE=loaded\nprograms-probe --environment FILE\n")
        add(archive, "fields", b"first:remaining\n")
        add(archive, "checks", b"".join(command + b"\nprintf 'status:%s\\n' \"$?\"\n"
                                      for command, _ in cases))

    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events],
            capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        opening = b"$ sh /checks\n"
        assert result.stdout.startswith(opening), result.stdout[:200]
        output = result.stdout[len(opening):]
        for command, data in cases:
            expected = data + b"status:0\n"
            assert output.startswith(expected), (image, command, expected, output[:240])
            output = output[len(expected):]
        assert output == b"$ exit\nconsole: stopped\n", output

print(f"POSIX allexport passed {len(cases)} cases in each filesystem profile")
