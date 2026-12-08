"""Check POSIX csplit output and error cleanup in the two guest profiles."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bad_range = b"csplit: /table: invalid split operand, line range, or output file\n"

cases = (
    (b"csplit /table '/^cut$/' '{1}'; cat xx00 xx01 xx02",
     b"2\n6\n6\na\ncut\nb\ncut\nc\n"),
    (b"csplit -sn3 -f number- /table 2 '{1}'; cat number-001; test -f number-002",
     b"cut\nb\n"),
    (br"""csplit -f pattern- /patterns '%foo\%bar%+1' '/x\/y/-1'; cat pattern-00 pattern-01""",
     b"8\n15\nbetween\nbefore\nx/y\nend\n"),
    (br"""printf 'a\nb\nc\n' | csplit -sf stdin- - 3; cat stdin-00 stdin-01""",
     b"a\nb\nc\n"),
    (b"csplit -f terminal- /table '/^c$/+1'; test -f terminal-01 && test ! -s terminal-01",
     b"14\n0\n"),
    (b"csplit -f skip- /table '%^a$%+1'; cat skip-00; test ! -e skip-01",
     b"12\ncut\nb\ncut\nc\n"),
    (b"csplit -f discard- /table 2 99; printf 'error:%s\\n' \"$?\"; test ! -e discard-00",
     b"2\n" + bad_range + b"error:1\n"),
    (b"csplit -kf keep- /table 2 99; printf 'keep:%s\\n' \"$?\"; cat keep-00",
     b"2\n" + bad_range + b"keep:1\na\n"),
    (b"printf 'preexisting\n' >existing-00; csplit -f existing- /table 2 3 99; "
     b"printf 'existing:%s\\n' \"$?\"; cat existing-00; test ! -e existing-01",
     b"2\n4\n" + bad_range + b"existing:1\na\n"),
    (b"cp /table alias-00; csplit -f alias- alias-00 2; printf 'alias:%s\\n' \"$?\"; cmp /table alias-00",
     b"csplit: alias-00: invalid split operand, line range, or output file\nalias:1\n"),
    (b"csplit -n 256 -f too-long- /table 2; printf 'long:%s\\n' \"$?\"",
     b"csplit: /table: output name is too long\nlong:1\n"),
    (b"rm -f ./* && csplit -sn1 -f suffix- /many 2 3 4 5 6 7 8 9 10 11; "
     b"printf 'suffix:%s\\n' \"$?\"; test ! -e suffix-0 && test ! -e suffix-9",
     b"csplit: /many: split range or output suffixes exhausted\nsuffix:1\n"),
    (br"""printf 'stale content' >split-aa; split -l 2 /table split-; cat split-aa split-ab split-ac""",
     b"a\ncut\nb\ncut\nc\n"),
    (b"cp /table split-alias-aa; split -l 2 split-alias-aa split-alias-; "
     b"printf 'split-alias:%s\\n' \"$?\"; cmp /table split-alias-aa",
     b"split: split-alias-: output aliases the input or is not a regular file\nsplit-alias:1\n"),
    (b"LC_CTYPE=C.UTF-8 csplit -f utf8- /utf8 '/^[[:upper:]]$/'; cat utf8-00 utf8-01",
     "6\n8\nstart\nЖ\nrest\n".encode()),
    (b"LC_ALL=ru_RU.CP1251 csplit -f cp1251- /cp1251 '%^[[:upper:]]$%+1'; cat cp1251-00",
     b"4\nend\n"),
    (b"LC_CTYPE=C.UTF-8 LC_ALL=C csplit -f bytes- /utf8 '/^..$/'; cat bytes-01",
     "6\n8\nЖ\nrest\n".encode()),
    (b"localedef -i /collation -f UTF-8 /tmp/csplit-locale >/dev/null && "
     b"LOCPATH=/tmp LC_COLLATE=csplit-locale csplit -f collate- /collated '/^[[.ch.]]$/'; cat collate-01",
     b"6\n8\nch\nrest\n"),
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "csplit.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "csplit", "split", "cat", "printf", "cp", "cmp", "mkdir", "rm", "localedef"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        add(archive, "table", b"a\ncut\nb\ncut\nc\n")
        add(archive, "patterns", b"a\nfoo%bar\nbetween\nbefore\nx/y\nend\n")
        add(archive, "many", b"x\n" * 20)
        add(archive, "utf8", "start\nЖ\nrest\n".encode())
        add(archive, "cp1251", b"begin\n\xc0\nend\n")
        add(archive, "collated", b"start\nch\nrest\n")
        add(archive, "collation", b'LC_COLLATE\ncollating-element <ch> from "ch"\n'
            b'order_start\n<c>\n<h>\n<ch>\nUNDEFINED\norder_end\nEND LC_COLLATE\n')
        add(archive, "checks", b"mkdir /tmp/csplit-test && cd /tmp/csplit-test || exit 99\n" + b"".join(
            command + b"\nprintf 'status:%s\\n' \"$?\"\n" for command, _ in cases
        ))

    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "32",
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

print(f"POSIX csplit and split passed {len(cases)} guest cases in each filesystem profile")
