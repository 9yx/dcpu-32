"""Compile catalogs on the guest and look them up through its C ABI."""
from io import BytesIO
from pathlib import Path
from struct import pack
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = b"""mkdir -p /tmp/locales/fr/LC_MESSAGES /tmp/locales/it/LC_MESSAGES || exit 98
msgfmt -o /tmp/locales/fr/LC_MESSAGES/app.mo /french || exit 97
msgfmt -o /tmp/locales/it/LC_MESSAGES/app.mo /italian || exit 96
gettext-probe
printf 'gettext-exit:%s\\n' "$?"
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
expected = b"$ sh /checks\ngettext probe passed\ngettext-exit:0\n$ exit\nconsole: stopped\n"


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
        for name in ("sh", "msgfmt", "gettext-probe", "mkdir", "printf"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name, data in fixtures.items():
            add(archive, name, data)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout)
        assert result.stdout == expected, (image, result.stdout, expected)

print("POSIX gettext read guest-generated MO catalogs in both profiles")
