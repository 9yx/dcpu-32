"""Generate and merge catalogs in the guest, then read them with catgets."""
from io import BytesIO
from pathlib import Path
import struct
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)

source = (
    b'$ source comment\n1 replacement\n2\n3 \n4  leading blank\n'
    b'5 joined \\\ntext\n$quote "\n6 "escape:\\t\\101\\"\\\\\\q  "\n'
    b'$quote\n7 plain "quote"\n$delset 2 old set\n$set 3\n1 third set\n'
)
second = b'$quote |\n1 |second file|\n$set 3\n7 high message\n'
malformed = b'1 accidental replacement\n$quote "\n2 "unclosed\n'
collision = b'3 collision one\n$set 2\n2 collision two\n'
messages = [b"old", b"delete me", b"old set", b"retained"]
entries = (2, 1, 0, 2, 2, 4, 3, 5, 14, 4, 2, 22)
legacy = (
    struct.pack("<3I", 0x960408DE, 1, 4) + struct.pack("<12I", *entries)
    + struct.pack(">12I", *entries) + b"\0".join(messages) + b"\0"
)
probe = b"programs-probe --catalog-get "
out = probe + b"/tmp/messages "
cases = (
    (b"getconf NL_SETMAX; getconf NL_MSGMAX; getconf NL_TEXTMAX", b"2147483647\n2147483647\n65535\n", 0),
    (b"cat /legacy >/tmp/messages", b"", 0),
    (b"gencat /tmp/messages /source", b"", 0),
    (out + b"1 1", b"replacement\n", 0),
    (out + b"1 2", b"", 2),
    (out + b"1 3", b"\n", 0),
    (out + b"1 4", b" leading blank\n", 0),
    (out + b"1 5", b"joined text\n", 0),
    (out + b"1 6", b'escape:\tA"\\q  \n', 0),
    (out + b"1 7", b'plain "quote"\n', 0),
    (out + b"2 5", b"", 2),
    (out + b"3 1", b"third set\n", 0),
    (out + b"3 2", b"retained\n", 0),
    (b"gencat /tmp/messages /invalid", b"gencat: /invalid:3: missing closing quote\n", 1),
    (out + b"1 1", b"replacement\n", 0),
    (b"gencat /tmp/messages /source /second", b"", 0),
    (out + b"1 1", b"second file\n", 0),
    (out + b"3 7", b"high message\n", 0),
    (b"cat /collision | gencat - - >/tmp/pipe.cat", b"", 0),
    (probe + b"/tmp/pipe.cat 1 3", b"collision one\n", 0),
    (probe + b"/tmp/pipe.cat 2 2", b"collision two\n", 0),
    (b"gencat /tmp/empty /empty", b"", 0),
    (probe + b"/tmp/empty 1 1", b"", 2),
    (b"gencat /tmp/empty /collision", b"", 0),
    (probe + b"/tmp/empty 2 2", b"collision two\n", 0),
    (b"printf broken >/tmp/bad; gencat /tmp/bad /source",
     b"gencat: /tmp/bad: invalid existing catalog\n", 1),
    (b"cat /tmp/bad", b"broken", 0),
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "gencat.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("gencat", "programs-probe", "getconf", "cat", "sh", "printf"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        for name, data in (
            ("source", source), ("second", second), ("invalid", malformed),
            ("collision", collision), ("legacy", legacy), ("empty", b""),
        ):
            add(archive, name, data)
        add(archive, "checks", b"".join(command + b"\nprintf 'status:%s\\n' \"$?\"\n"
                                      for command, _, _ in cases))

    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "320000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events],
            capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        opening = b"$ sh /checks\n"
        assert result.stdout.startswith(opening), result.stdout[:200]
        output = result.stdout[len(opening):]
        for command, data, status in cases:
            expected = data + f"status:{status}\n".encode()
            assert output.startswith(expected), (image, command, expected, output[:240])
            output = output[len(expected):]
        assert output == b"$ exit\nconsole: stopped\n", output

print(f"POSIX gencat passed {len(cases)} cases in each filesystem profile")
