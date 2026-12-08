"""Verify POSIX sort through the guest shell in both boot profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)
russian_codepages = ("CP1251", "KOI8-R", "CP866", "ISO-8859-5")

cases = [
    (b"sort /first /second", b"alpha\nbravo\nbravo\ncharlie\ndelta\n", 0),
    (b"sort -mr /descending1 /descending2", b"z\ny\nb\na\n", 0),
    (b"sort -mu /left /right", b"alpha\nbravo\ncharlie\ndelta\n", 0),
    (b"printf 'z\nb\na' | sort -", b"a\nb\nz\n", 0),
    (b"sort -n /numbers", b"-9999999999999999999999999\n-.3\n-0\nx\n.001\n2\n10\n", 0),
    (b"sort -un /zeroes | wc -l", b"1\n", 0),
    (b"sort -t : -k 2,2n -k 1,1 /accounts", b"bar:2\nfoo:2\nabc:10\n", 0),
    (b"sort -n -t: -k2,2r /accounts", b"bar:2\nfoo:2\nabc:10\n", 0),
    (b"sort -t: -k 2,2 /empty-fields", b"z::b\na:a:b\n", 0),
    (b"sort -k 2.2b,2.2b /characters", b"z     ax\na by\n", 0),
    (b"LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -k 1.2,1.2 /utf8-keys", "жa\néz\n".encode(), 0),
    (b"LC_ALL=C LC_CTYPE=C.UTF-8 sort -k 1.2,1.2 /utf8-keys", "éz\nжa\n".encode(), 0),
    (b"LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -u -k 1.1,1.1 /utf8-first | wc -l", b"2\n", 0),
    ("LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -t '│' -k 2.2b,2.2b /utf8-fields".encode(),
     "a│  жa\nz│  éz\n".encode(), 0),
    (b"LC_ALL=ru_RU.CP1251 sort -k 1.2,1.2 /cp1251-keys", b"\xe6a\n\xe9z\n", 0),
    (b"sort -b /blanks", b"a\n b\n", 0),
    (b"LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -k 2,2 /locale-fields",
     "z\u2003a\na\u2003z\n".encode(), 0),
    (b"LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -b -t : -k 2.1,2.1 /locale-key-blanks",
     "z:\u2003a\na:z\n".encode(), 0),
    (b"LC_ALL=C LC_CTYPE=C.UTF-8 sort -b -t : -k 2.1,2.1 /locale-key-blanks",
     "a:z\nz:\u2003a\n".encode(), 0),
    (b"LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -n /locale-numeric-blanks", "2\n\u200310\n".encode(), 0),
    (b"LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -C -k 2,2 /locale-fields", b"", 1),
    (b"LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -m -k 2,2 /locale-left /locale-right",
     "z\u2003a\na\u2003z\n".encode(), 0),
    (b"LC_NUMERIC=ru_RU.UTF-8 sort -n /localized-numbers",
     "-0,1\n-0,02\n2,1\n2,9\n999,99\n1\u00a0000,01\n".encode(), 0),
    (b"LC_ALL=C LC_NUMERIC=ru_RU.UTF-8 sort -n /localized-numbers",
     "-0,02\n-0,1\n1\u00a0000,01\n2,1\n2,9\n999,99\n".encode(), 0),
    (b"LC_NUMERIC=ru_RU.UTF-8 sort -nu /localized-equal | wc -l", b"2\n", 0),
    (b"localedef -i /number-locale.src -f UTF-8 /tmp/sort-number", b"LC_NUMERIC\nLC_CTYPE\n", 0),
    (b"LOCPATH=/tmp LC_NUMERIC=sort-number sort -t : -k 2,2n /installed-numbers",
     b"z:0,09\na:0,8\nb:999.999.999.999.999.999.999,99\nc:1.000.000.000.000.000.000.000,01\n", 0),
    (b"sort -df /dictionary", b"A.a\n-b\nz\n", 0),
    (b"sort -i /nonprintable", b"a\n\tb\nc\n", 0),
    (b"LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -du /locale-dictionary | wc -l", b"2\n", 0),
    (b"LC_ALL=C LC_CTYPE=C.UTF-8 sort -du /locale-dictionary | wc -l", b"1\n", 0),
    (b"LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -iu /locale-printable | wc -l", b"2\n", 0),
    (b"LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -fu /locale-fold | wc -l", b"3\n", 0),
    (b"LC_CTYPE=ru_RU.CP1251 LC_COLLATE=C sort -fu /cp1251-fold | wc -l", b"2\n", 0),
    (b"LC_COLLATE=ru_RU.UTF-8 LC_CTYPE=C.UTF-8 sort -f /russian", "еж\nёж\nжук\n".encode(), 0),
    (b"LC_ALL=ru_RU.UTF-8 sort -C -k 1,1f /locale-fold-sorted", b"", 0),
    (b"LC_CTYPE=C.UTF-8 LC_COLLATE=C sort -mfu /locale-fold-left /locale-fold-right",
     b"abc\nBbc\n" + b"z" * 100 + "\né\n".encode(), 0),
    (b"LC_ALL=C.UTF-8 sort -f /long | wc -c", b"10005\n", 0),
    (b"LC_COLLATE=ru_RU.UTF-8 sort /russian", "еж\nёж\nжук\n".encode(), 0),
    (b"LC_ALL=C LC_COLLATE=ru_RU.UTF-8 sort /russian", "еж\nжук\nёж\n".encode(), 0),
    *((f"LC_COLLATE=ru_RU.{encoding} sort /ru-{encoding}".encode(),
       "е\nё\nж\n".encode(encoding), 0) for encoding in russian_codepages),
    (b"LC_ALL=ru_RU.CP1251 sh /cp1251-glob", b"/tmp/ru-\xe5 /tmp/ru-\xb8 /tmp/ru-\xe6\n", 0),
    (b"localedef -f KOI8-R -i /copy-russian.src /tmp/ru-copy", b"LC_COLLATE\nLC_CTYPE\n", 0),
    (b"LOCPATH=/tmp LC_COLLATE=ru-copy sort /ru-KOI8-R", "е\nё\nж\n".encode("KOI8-R"), 0),
    (b"localedef -f CP1251 -i /override-russian.src /tmp/ru_RU.CP1251", b"LC_COLLATE\nLC_CTYPE\n", 0),
    (b"LOCPATH=/tmp LC_COLLATE=ru_RU.CP1251 sort /ab", b"b\na\n", 0),
    (b"LANG=ru_RU.UTF-8 sort -u /equivalent | wc -l", b"1\n", 0),
    (b"sort -c /left", b"", 0),
    (b"sort -c /first", b"sort: /first: disorder or duplicate key at line 2\n", 1),
    (b"sort -C /first", b"", 1),
    (b"sort -Cu /duplicates", b"", 1),
    (b"sort -C /missing", b"sort: /missing: cannot process file\n", 2),
    (b"sort /long | wc -c", b"10005\n", 0),
    (b"sort /empty | wc -c", b"0\n", 0),
    (b"cat /left > /tmp/output", b"", 0),
    (b"ln /tmp/output /tmp/linked", b"", 0),
    (b"sort -mu -o /tmp/linked /tmp/output /right", b"", 0),
    (b"cat /tmp/output", b"alpha\nbravo\ncharlie\ndelta\n", 0),
    (b"sort -r -o /tmp/output /tmp/output", b"", 0),
    (b"cat /tmp/linked", b"delta\ncharlie\nbravo\nalpha\n", 0),
    (b"sort -o /tmp/output /missing", b"sort: /missing: cannot process file\n", 2),
    (b"cat /tmp/linked", b"delta\ncharlie\nbravo\nalpha\n", 0),
]

files = {
    **{f"ru-{encoding}": "ж\nё\nе\n".encode(encoding) for encoding in russian_codepages},
    "cp1251-glob": b": >/tmp/ru-\xe5; : >/tmp/ru-\xb8; : >/tmp/ru-\xe6\nset -- /tmp/ru-*\nprintf '%s\\n' \"$*\"\n",
    "copy-russian.src": b'LC_COLLATE\ncopy "ru_RU.CP1251"\nEND LC_COLLATE\n',
    "override-russian.src": b"LC_COLLATE\norder_start\n<b>\n<a>\nUNDEFINED\norder_end\nEND LC_COLLATE\n",
    "ab": b"a\nb\n",
    "first": b"bravo\nalpha\n",
    "second": b"delta\nbravo\ncharlie",
    "descending1": b"z\na\n",
    "descending2": b"y\nb\n",
    "left": b"alpha\nbravo\ndelta\n",
    "right": b"bravo\ncharlie\n",
    "accounts": b"foo:2\nabc:10\nbar:2\n",
    "numbers": b"10\n-0\n.001\n-9999999999999999999999999\n2\nx\n-.3\n",
    "zeroes": b"-0.00\n0\n000000\nnone\n",
    "empty-fields": b"a:a:b\nz::b\n",
    "characters": b"a by\nz     ax\n",
    "utf8-keys": "éz\nжa\n".encode(),
    "utf8-first": "êa\néz\n".encode(),
    "utf8-fields": "z│  éz\na│  жa\n".encode(),
    "cp1251-keys": b"\xe9z\n\xe6a\n",
    "blanks": b" b\na\n",
    "locale-fields": "a\u2003z\nz\u2003a\n".encode(),
    "locale-left": "a\u2003z\n".encode(),
    "locale-right": "z\u2003a\n".encode(),
    "locale-key-blanks": "a:z\nz:\u2003a\n".encode(),
    "locale-numeric-blanks": "\u200310\n2\n".encode(),
    "localized-numbers": "2,9\n1\u00a0000,01\n-0,02\n999,99\n2,1\n-0,1\n".encode(),
    "localized-equal": "0,0\n-0,000\n0001\u00a0234,050\n1234,05\n".encode(),
    "number-locale.src": b'LC_NUMERIC\ndecimal_point ","\nthousands_sep "."\ngrouping 3\nEND LC_NUMERIC\n',
    "installed-numbers": b"a:0,8\nc:1.000.000.000.000.000.000.000,01\nz:0,09\nb:999.999.999.999.999.999.999,99\n",
    "dictionary": b"z\n-b\nA.a\n",
    "locale-dictionary": "é!\nê?\né\n".encode(),
    "locale-printable": "é\n\x01é\nê\n".encode(),
    "locale-fold": "ё\nЁ\nЕ\nȿ\nⱾ\n".encode(),
    "cp1251-fold": b"\xb8\n\xa8\n\xc5\n",
    "locale-fold-sorted": "еж\nЁЖ\nжук\n".encode(),
    "locale-fold-left": b"abc\n" + b"z" * 100 + "\né\n".encode(),
    "locale-fold-right": b"ABC\nBbc\n",
    "nonprintable": b"\tb\nc\na\n",
    "russian": "жук\nёж\nеж\n".encode(),
    "equivalent": "ёж\nе\u0308ж\n".encode(),
    "duplicates": b"alpha\nalpha\n",
    "long": b"x" * 10001 + b"\nyy",
    "empty": b"",
}


def add(archive, name, contents, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size = len(contents)
    entry.mode = mode
    archive.addfile(entry, BytesIO(contents))


with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "sort.ustar"
    events = directory / "uart.events"
    checks = b"".join(command + b"\nprintf 'status:%s\\n' \"$?\"\n"
                      for command, _, _ in cases)
    expected = b"$ . /checks\n" + b"".join(
        text + f"status:{status}\n".encode() for _, text, status in cases
    ) + b"$ exit 0\nconsole: stopped\n"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        archive.addfile(entry)
        for name in ("sh", "sort", "cat", "printf", "wc", "ln", "localedef"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        for name, contents in files.items():
            add(archive, name, contents)
        add(archive, "checks", checks)

    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in (direct, ninep):
        result = run([emulator, "run", image, "800000000", "--ram-mib", "32",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("sort, merge, C and Russian collation and aliased output passed in both boot profiles")
