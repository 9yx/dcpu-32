"""Exercise POSIX quoting and here-documents through the guest shell and file service."""

from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, binaries, *images = sys.argv[1:]
bins = Path(binaries)
script = br"""printf '<%s>\n' left$'\040'right $'' $'\x2a'
value=set
printf '<%s>\n' ${value:-$'skipped\' } )'}
printf '<%s>\n' "$(printf %s $'sub\'stitution')"
printf 'file contents\n' >$'/tmp/with\x20space'
cat '/tmp/with space'
cat <<$'\105OF'
literal $value
EOF
"""
long_document = (b"x" * 1999 + b"\n") * 35
script += b"wc -c <<$'\\105OF'\n" + long_document + b"EOF\n"
expected = (b"$ sh /checks\n<left right>\n<>\n<*>\n<set>\n<sub'stitution>\n"
            b"file contents\nliteral $value\n70000\n$ exit $?\nconsole: stopped\n")

with TemporaryDirectory() as directory:
    volume = Path(directory) / "root.ustar"
    events = Path(directory) / "events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        bin_directory = tarfile.TarInfo("bin")
        bin_directory.type = tarfile.DIRTYPE
        bin_directory.mode = 0o755
        archive.addfile(bin_directory)
        for name, data, mode in [
            ("bin/sh", (bins / "sh").read_bytes(), 0o755),
            ("bin/cat", (bins / "cat").read_bytes(), 0o755),
            ("bin/printf", (bins / "printf").read_bytes(), 0o755),
            ("bin/wc", (bins / "wc").read_bytes(), 0o755),
            ("checks", script, 0o644),
        ]:
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            entry.mode = mode
            archive.addfile(entry, BytesIO(data))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit $?\n"))
    for image in images:
        result = run([emulator, "run", image, "300000000", "--ram-mib", "32",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("POSIX shell quoting and long here-documents passed in both guest profiles")
