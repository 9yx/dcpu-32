"""Verify guest carriage controls and SCCS identification, including FIFO input."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = br"""set -e
asa /asa1 /asa2 >/tmp/result
cmp /tmp/result /asa.expected
asa </asa1 >/tmp/result
cmp /tmp/result /asa-stdin.expected
asa /blank - </asa2 >/tmp/result
cmp /tmp/result /asa-stdin2.expected
asa /asa-boundary >/tmp/result
cmp /tmp/result /asa-boundary.expected
what /binary /what-none >/tmp/result
cmp /tmp/result /what.expected
what -s /binary /what-none /another >/tmp/result
cmp /tmp/result /what-one.expected
if what /what-none >/tmp/result; then exit 90; fi
cmp /tmp/result /what-none.expected
if what /missing /another >/tmp/result; then exit 91; fi
cmp /tmp/result /what-missing.expected
cd /
what -- - >/tmp/result
cmp /tmp/result /what-dash.expected
mkfifo /tmp/stream
mkfifo /tmp/done
(printf '@(#)fifo-id\n'; cat /tmp/done >/dev/null) >/tmp/stream &
writer=$!
what -s /tmp/stream >/tmp/result
printf 'closed\n' >/tmp/done
wait "$writer"
cmp /tmp/result /what-fifo.expected
printf 'asa and what passed\n'
"""
long_identification = b"x" * 5000
fixtures = {
    "checks": script,
    "asa1": b"+start\n normal\n0double\n1page\n",
    "asa2": b"+over\n?unknown\n",
    "blank": b"",
    "asa.expected": b"start\nnormal\n\ndouble\n\x0cpage\rover\nunknown\n",
    "asa-stdin.expected": b"start\nnormal\n\ndouble\n\x0cpage\n",
    "asa-stdin2.expected": b"over\nunknown\n",
    "asa-boundary": b" " + b"z" * 4094 + b"\n+over\n",
    "asa-boundary.expected": b"z" * 4094 + b"\rover\n",
    "binary": (
        b"z" * 4093 + b"@@(#)" + long_identification
        + b'\0@(#)quote"@(#)greater>@(#)slash\\@(#)newline\n@(#)nested @(#)text\n@(#)eof'
    ),
    "what-none": b"prefix @( partial\n",
    "another": b'@(#)first"@(#)not-printed',
    "-": b"@(#)literal dash\n",
    "what.expected": (
        b"/binary:\n\t" + long_identification
        + b"\n\tquote\n\tgreater\n\tslash\n\tnewline\n\tnested @(#)text\n\teof\n/what-none:\n"
    ),
    "what-one.expected": b"/binary:\n\t" + long_identification + b"\n/what-none:\n/another:\n\tfirst\n",
    "what-none.expected": b"/what-none:\n",
    "what-missing.expected": b"/missing:\n/another:\n\tfirst\n\tnot-printed\n",
    "what-dash.expected": b"-:\n\tliteral dash\n",
    "what-fifo.expected": b"/tmp/stream:\n\tfifo-id\n",
}
expected = b"""$ sh /checks
what: /missing: cannot open input
asa and what passed
$ exit
console: stopped
"""


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    work = Path(directory)
    volume = work / "asa-what.ustar"
    events = work / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "asa", "what", "cmp", "printf", "mkfifo", "cat"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name, data in fixtures.items():
            add(archive, name, data)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout)
        assert result.stdout == expected, (image, result.stdout, expected)

print("POSIX asa and what passed exact byte, block-boundary, and FIFO checks in both guest profiles")
