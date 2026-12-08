"""Compile catalogs on the guest and look them up through its C ABI."""
from io import BytesIO
from pathlib import Path
from struct import pack
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]


def french_libc_catalog():
    keys = [b"", b"Broken pipe", b"No such file or directory"]
    values = [b"Content-Type: text/plain; charset=UTF-8\n", "Tube brisé".encode(), "Entrée introuvable".encode()]
    count = len(keys)
    originals = 28
    translations = originals + 8 * count
    start = translations + 8 * count
    strings = bytearray()
    tables = []
    for entries in keys, values:
        for entry in entries:
            tables.extend([len(entry), start + len(strings)])
            strings.extend(entry + b"\0")
    words = [0x950412DE, 0, count, originals, translations, 0, 0, *tables]
    return pack(f"<{len(words)}I", *words) + strings


script = b"""mkdir -p /tmp/locales/fr/LC_MESSAGES /tmp/locales/it/LC_MESSAGES || exit 98
msgfmt -o /tmp/locales/fr/LC_MESSAGES/app.mo /french || exit 97
msgfmt -o /tmp/locales/it/LC_MESSAGES/app.mo /italian || exit 96
gettext-probe
printf 'gettext-exit:%s\\n' "$?"
export TEXTDOMAINDIR=/tmp/locales LC_MESSAGES=fr TEXTDOMAIN=app
printf '['; gettext hello; printf ']\\n'
printf '['; TEXTDOMAIN=missing gettext -d app hello; printf ']\\n'
printf '['; gettext -d missing app hello; printf ']\\n'
printf '['; gettext -d '' hello; printf ']\\n'
printf '['; ngettext apple apples 1; printf ']\\n'
printf '['; ngettext apple apples +2; printf ']\\n'
printf '['; ngettext apple apples 0; printf ']\\n'
printf '['; TEXTDOMAIN= ngettext apple apples 2; printf ']\\n'
printf '['; gettext -e 'two\\x20words'; printf ']\\n'
printf '['; gettext -E 'two\\x20words'; printf ']\\n'
printf '['; gettext -e 'two\\040words'; printf ']\\n'
printf '['; gettext -s hello world; printf ']\\n'
printf '['; gettext -sn hello world; printf ']\\n'
printf '['; gettext -se 'hello\\cignored' world; printf ']\\n'
printf '['; LC_ALL=it gettext hello; printf ']\\n'
printf '['; LANGUAGE=it:fr gettext hello; printf ']\\n'
printf '['; NLSPATH=/tmp/locales/it/LC_MESSAGES/%N.mo TEXTDOMAINDIR=/missing gettext hello; printf ']\\n'
printf '['; ngettext -e 'one\\n' 'many\\n' 42; printf ']\\n'
ngettext apple apples -1
printf 'invalid-count:%s\\n' "$?"
"""
fixtures = {
    "checks": script,
    "broken": b"not an MO catalog",
    "big.mo": pack(">11I", 0x950412DE, 0, 1, 28, 36, 0, 0, 5, 44, 5, 50)
    + b"hello\0salut\0",
    "french": br"""msgid ""
msgstr ""
"Content-Type: text/plain; charset=UTF-8\n"
"Plural-Forms: nplurals=3; plural=n == 1 ? 0 : n != 0 && 4 / n == 2 ? 1 : 2;\n"

msgid "hello"
msgstr "bonjour"

msgid "two words"
msgstr "deux mots"

msgid "coffee"
msgstr "caf\xC3\xA9"

msgid "apple"
msgid_plural "apples"
msgstr[0] "une pomme"
msgstr[1] "deux pommes"
msgstr[2] "des pommes"
""",
    "italian": b'msgid "hello"\nmsgstr "ciao"\n',
}
expected = b"""$ sh /checks
catalog: Entr\xe9e introuvable
psignal: Tube bris\xe9
psiginfo: Tube bris\xe9
gettext probe passed
gettext-exit:0
[bonjour]
[bonjour]
[bonjour]
[hello]
[une pomme]
[deux pommes]
[des pommes]
[apple]
[deux mots]
[two\\x20words]
[deux mots]
[bonjour world
]
[bonjour world]
[bonjour world]
[ciao]
[ciao]
[ciao]
[many
]
ngettext: usage: ngettext [-e|-E] [-d domain] [domain] msgid msgid_plural n
invalid-count:2
$ exit
console: stopped
"""


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "gettext.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "msgfmt", "gettext-probe", "gettext", "ngettext", "mkdir", "printf"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name in ("usr", "usr/share", "usr/share/locale", "usr/share/locale/fr", "usr/share/locale/fr/LC_MESSAGES"):
            entry = tarfile.TarInfo(name)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        add(archive, "usr/share/locale/fr/LC_MESSAGES/libc.mo", french_libc_catalog())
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

print("POSIX gettext and ngettext read guest-generated MO catalogs through C ABI and shell in both profiles")
