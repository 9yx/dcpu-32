"""Extract C strings, join translations and compile a catalog inside the guest."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = b"""mkdir -p /tmp/po /tmp/locales/fr/LC_MESSAGES || exit 98
set -e
xgettext -n -K TR:2 -K PT:3,2 -p /tmp/po /source.c
cmp /tmp/po/messages.po /expected.po
msgfmt -o /tmp/untranslated.mo /tmp/po/messages.po
xgettext -K '' -K TR:2 -d custom -p /tmp/po - </source.c
cmp /tmp/po/custom.po /expected-custom.po
xgettext -a -x /exclude.po -p /tmp/po -d all /all.c
cmp /tmp/po/all.po /expected-all.po
cat /translated.po >/tmp/po/joined.po
xgettext -j -p /tmp/po -d joined /source.c
cmp /tmp/po/joined.po /expected-joined.po
if xgettext -p /tmp/po -d joined /broken.c; then exit 90; fi
cmp /tmp/po/joined.po /expected-joined.po
msgfmt -o /tmp/locales/fr/LC_MESSAGES/app.mo /tmp/po/joined.po
export TEXTDOMAINDIR=/tmp/locales LC_MESSAGES=fr TEXTDOMAIN=app
printf '[%s]\\n' "$(gettext hello)" "$(ngettext apple apples 2)" "$(gettext other)"
printf 'xgettext passed\\n'
"""
header = b'msgid ""\nmsgstr "Plural-Forms: nplurals=2; plural=n != 1;\\n"\n'
translated = header + b"""
msgid "hello"
msgstr "bonjour"

msgid "apple"
msgid_plural "apples"
msgstr[0] "une pomme"
msgstr[1] "des pommes"
"""
fixtures = {
    "checks": script,
    "source.c": br'''#include "ignored.h"
void example(void) {
    // gettext("line comment");
    /* ngettext("block comment", "block comments", n); */
    gettext("he" /* joined */ "llo");
    dcngettext_l(domain, "apple", "apples", n, category, locale);
    gettext("hello");
    TR(call(1, 2), "caf\u00e9");
    PT(call(1, 2), "dogs", "dog");
    gettext("dynamic prefix" + i);
    get\
text("other");
    const char *noise = "gettext(\"hidden\")";
}
#define COMMENT /* start
gettext("hidden in directive comment")
*/
#define HIDDEN gettext("hidden in directive")
''',
    "all.c": br'''#include "ignored.h"
char *a = "ex" "clude", *b = "one\tline\a9", *c = "one\tline\a9";
int marking = '"';
''',
    "broken.c": b'gettext("unclosed);\n',
    "exclude.po": b'msgid "ex"\n"clude"\nmsgstr "ignored"\n',
    "translated.po": translated,
    "expected.po": header + b'''
#: /source.c:5
msgid "hello"
msgstr ""

#: /source.c:6
msgid "apple"
msgid_plural "apples"
msgstr[0] ""
msgstr[1] ""

#: /source.c:7
#~ msgid "hello"
#~ msgstr ""

#: /source.c:8
msgid "caf\xc3\xa9"
msgstr ""

#: /source.c:9
msgid "dog"
msgid_plural "dogs"
msgstr[0] ""
msgstr[1] ""

#: /source.c:12
msgid "other"
msgstr ""
''',
    "expected-custom.po": header + b'\nmsgid "caf\xc3\xa9"\nmsgstr ""\n',
    "expected-all.po": header + br'''
msgid "one\tline\0079"
msgstr ""

#~ msgid "one\tline\0079"
#~ msgstr ""
''',
    "expected-joined.po": translated + b'''
#~ msgid "hello"
#~ msgstr ""

#~ msgid "apple"
#~ msgid_plural "apples"
#~ msgstr[0] ""
#~ msgstr[1] ""

#~ msgid "hello"
#~ msgstr ""

msgid "other"
msgstr ""
''',
}

expected = b"""$ sh /checks
xgettext: /broken.c: newline in C literal
[bonjour]
[des pommes]
[other]
xgettext passed
$ exit
console: stopped
"""


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "xgettext.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "xgettext", "msgfmt", "gettext", "ngettext", "mkdir", "printf", "cmp", "cat"):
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

print("POSIX xgettext extracts, joins, and supplies catalogs to msgfmt and gettext in both guest profiles")
