"""Exercise the guest strings utility in both filesystem profiles."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)
sample = b"abc\0ELF magic\n\x01next\xfflast"
long = b"L" * 10_000
cases = (
    (b"strings /sample", b"ELF magic\nnext\nlast\n", 0),
    (b"strings -atd /sample", b"4 ELF magic\n15 next\n20 last\n", 0),
    (b"strings -t o -- /sample", b"4 ELF magic\n17 next\n24 last\n", 0),
    (b"strings -tx /sample", b"4 ELF magic\nf next\n14 last\n", 0),
    (b"strings -n5 /sample", b"ELF magic\n", 0),
    (b"strings -n3 </sample", b"abc\nELF magic\nnext\nlast\n", 0),
    (b"cat /sample | strings", b"ELF magic\nnext\nlast\n", 0),
    (b"strings -n4097 -td /long", b"4094 " + long + b"\n", 0),
    (b"strings -n10001 /long", b"", 0),
    (b"strings -t d /empty /sample /sample", b"4 ELF magic\n15 next\n20 last\n" * 2, 0),
    (b"strings /missing /sample",
     b"strings: /missing: cannot read input\nELF magic\nnext\nlast\n", 1),
    (b"strings -n0 /sample", b"strings: -n0: expected a positive decimal count\n", 1),
    (b"strings -tu /sample", b"strings: -tu: expected offset format d, o, or x\n", 1),
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "strings.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("strings", "cat", "sh", "printf"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        add(archive, "sample", sample)
        add(archive, "long", b"\0" * 4094 + long + b"\0")
        add(archive, "empty", b"")
        add(archive, "checks", b"".join(command + b"\nprintf 'status:%s\\n' \"$?\"\n"
                                      for command, _, _ in cases))

    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    expected = b"$ sh /checks\n" + b"".join(
        output + f"status:{status}\n".encode() for _, output, status in cases
    ) + b"$ exit\nconsole: stopped\n"
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "250000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events],
            capture_output=True, timeout=30, check=True,
        )
        assert b"Halted " in result.stderr, result.stderr
        assert result.stdout == expected, (image, result.stdout[:200], result.stdout[-250:])

print(f"POSIX strings passed {len(cases)} cases in each filesystem profile")
