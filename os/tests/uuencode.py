"""Verify POSIX uuencode and uudecode using independent wire-format fixtures."""
import base64
import binascii
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
tiny = b"\x00\x01\xff!\x7f"
multi = bytes(range(100))
large = bytes(range(256)) * 17 + b"\x00\xff"
body = base64.b64encode(tiny)
historical = b"".join(binascii.b2a_uu(chunk, backtick=True) for chunk in (tiny,))
bad = b"uudecode: /invalid64: invalid encoded data or output file\n"
wrapped = b"From: fixture\r\nbegin ordinary prose\r\nbegin-base64 640 restored\r\n" + body + b"\r\n====\r\n"

cases = (
    (b"uuencode /tiny dest", b"begin 640 dest\n" + historical + b"`\nend\n"),
    (b"uuencode -m /multi dest", b"begin-base64 644 dest\n"
     + base64.b64encode(multi[:57]) + b"\n" + base64.b64encode(multi[57:]) + b"\n====\n"),
    (b"uuencode -m /empty -", b"begin-base64 600 -\n====\n"),
    (b"uuencode -m - </tiny", b"begin-base64 640 -\n" + body + b"\n====\n"),
    (b"umask 027; printf abc | uuencode -m target; RC=$?; umask 022; test \"$RC\" -eq 0",
     b"begin-base64 640 target\nYWJj\n====\n"),
    (b"umask 777; uudecode /wrapped && cmp /tiny restored && set -- $(ls -ld restored) "
     b"&& printf 'created:%s\\n' \"$1\"; RC=$?; umask 022; test \"$RC\" -eq 0",
     b"created:-rw-r-----\n"),
    (b"printf 'old data' >changed; uudecode -o changed /symbolic && cmp /tiny changed "
     b"&& set -- $(ls -ld changed) && printf 'existing:%s\\n' \"$1\"; test ! -e ignored",
     b"existing:-rw-r-----\n"),
    (b"uudecode /old | cmp - /tiny", b""),
    (b"uudecode -o /dev/stdout /mime | cmp - /plain", b""),
    (b"uuencode /large /dev/stdout | uudecode | cmp - /large", b""),
    (b"uuencode -m /large - | uudecode -o - | cmp - /large", b""),
    (b"printf preserved >keep; uudecode /invalid64; printf 'bad:%s\\n' \"$?\"; cat keep; printf '\\n'",
     bad + b"bad:1\npreserved\n"),
    (b"uudecode /invaliduu; printf 'incomplete:%s\\n' \"$?\"; test ! -e incomplete",
     b"uudecode: /invaliduu: invalid encoded data or output file\nincomplete:1\n"),
    (b"cp /wrapped alias; uudecode -o alias alias; printf 'alias:%s\\n' \"$?\"; cmp /wrapped alias",
     b"uudecode: alias: invalid encoded data or output file\nalias:1\n"),
    (b"uudecode /setid && set -- $(ls -ld permissions) && printf 'access:%s\\n' \"$1\"",
     b"access:-rw-r-----\n"),
)

files = (
    ("tiny", tiny, 0o640),
    ("multi", multi, 0o644),
    ("empty", b"", 0o600),
    ("large", large, 0o644),
    ("plain", b"foo", 0o644),
    ("wrapped", wrapped, 0o644),
    ("symbolic", b"begin-base64 u=rw,g=r,o= ignored\n" + body + b"\n====\n", 0o644),
    ("old", b"begin 640 -\n" + binascii.b2a_uu(tiny) + b" \nend\n", 0o644),
    ("mime", b"begin-base64 640 ignored\r\nZm!\r\n9v?\r\n====\r\n", 0o644),
    ("invalid64", b"begin-base64 640 keep\nAA=A\n====\n", 0o644),
    ("invaliduu", b"begin 640 incomplete\n" + historical + b"`\n", 0o644),
    ("setid", b"begin-base64 4640 permissions\n====\n", 0o644),
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "uuencode.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "uuencode", "uudecode", "printf", "cat", "cmp", "ls", "cp"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name, data, mode in files:
            add(archive, name, data, mode)
        add(archive, "checks", b"cd /tmp || exit 99\n" + b"".join(
            command + b"\nprintf 'status:%s\\n' \"$?\"\n" for command, _ in cases
        ))

    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout[-300:])
        opening = b"$ sh /checks\n"
        assert result.stdout.startswith(opening), result.stdout[:100]
        output = result.stdout[len(opening):]
        for command, data in cases:
            expected = data + b"status:0\n"
            assert output.startswith(expected), (image, command, expected, output[:240])
            output = output[len(expected):]
        assert output == b"$ exit\nconsole: stopped\n", output

print(f"POSIX uuencode and uudecode passed {len(cases)} guest cases in each filesystem profile")
