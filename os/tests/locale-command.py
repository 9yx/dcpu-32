"""Verify POSIX locale reporting from the guest shell."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries, equivalents = sys.argv[1:]
script = br"""set -e
unset LANG LC_ALL LC_CTYPE LC_COLLATE LC_TIME LC_NUMERIC LC_MONETARY LC_MESSAGES
locale
LANG=POSIX LC_MESSAGES=fr LC_TIME= locale
LANG=C LC_ALL=POSIX LC_MESSAGES=fr locale
LANG="one'two \$three" LC_MESSAGES=C locale >/tmp/locale-env
. /tmp/locale-env
printf '<%s> <%s> <%s>\n' "$LANG" "$LC_MESSAGES" "$LC_NUMERIC"
unset LANG LC_ALL LC_CTYPE LC_COLLATE LC_TIME LC_NUMERIC LC_MONETARY LC_MESSAGES
locale -a
LOCPATH=:/missing:/locale-catalog:/checks:/locale-fallback:/locale-catalog locale -a
localedef -i /user-locale-source /tmp/user-test
LOCPATH=/tmp:/locale-catalog:/locale-fallback locale -a
LOCPATH=/tmp LC_NUMERIC=user-test locale -k decimal_point
LC_MESSAGES=system-test locale -k yesexpr
LC_ALL=C.UTF-8 locale -m
for map in $(locale -m); do
    case $map in
        */US-ASCII)
            localedef -f "$map" -i /user-locale-source /tmp/map-test
            LOCPATH=/tmp LC_NUMERIC=map-test locale -k decimal_point
            LOCPATH=/tmp LC_CTYPE=map-test locale charmap
            localedef -f UTF-8 -i /user-locale-source /tmp/map-test
            LOCPATH=/tmp LC_CTYPE=map-test locale -k charmap
            ;;
    esac
done
LANG=C.UTF-8 locale charmap
LANG=C.ASCII locale charmap
LANG=C.UTF-8 LC_CTYPE= LC_ALL=C locale charmap
LANG=C LC_CTYPE=C.utf8 LC_ALL= locale charmap
LC_CTYPE=ru_RU.CP1251 locale charmap
LC_CTYPE=ru_RU.KOI8-R locale charmap
LC_CTYPE=ru_RU.CP866 locale charmap
LC_CTYPE=ru_RU.ISO-8859-5 locale charmap
locale charmap
LC_TIME=ru_RU.UTF-8 locale -k d_fmt
LC_NUMERIC=ru_RU.UTF-8 locale -k LC_NUMERIC
LC_MONETARY=ru_RU.UTF-8 locale -k decimal_point currency_symbol int_curr_symbol mon_decimal_point mon_thousands_sep mon_grouping frac_digits p_sep_by_space
LC_ALL=C LC_NUMERIC=ru_RU.UTF-8 locale -k decimal_point
LC_TIME=ru_RU.UTF-8 date -u '+%A %B %OB %x'
for codeset in CP1251 KOI8-R CP866 ISO-8859-5; do
    LC_TIME="ru_RU.$codeset" date -u '+%A %B %OB %x'
done
localedef -f KOI8-R -i /copy-russian-time /tmp/ru-time-copy
LOCPATH=/tmp LC_TIME=ru-time-copy date -u '+%A %B %OB %x'
localedef -f CP1251 -i /override-russian-time /tmp/ru_RU.CP1251
LOCPATH=/tmp LC_TIME=ru_RU.CP1251 date -u '+%A %B %OB %x'
rm -r /tmp/ru-time-copy /tmp/ru_RU.CP1251
for codeset in CP1251 KOI8-R CP866 ISO-8859-5; do
    LC_ALL="ru_RU.$codeset" locale -k d_fmt decimal_point currency_symbol yesexpr noexpr
done
LC_MESSAGES=ru_RU.UTF-8 locale -k yesexpr noexpr
localedef -f KOI8-R -i /copy-russian-conventions /tmp/ru-conventions
LOCPATH=/tmp LC_ALL=ru-conventions locale -k currency_symbol yesexpr noexpr
localedef -f CP1251 -i /override-russian-conventions /tmp/ru_RU.CP1251
LOCPATH=/tmp LC_ALL=ru_RU.CP1251 locale -k currency_symbol yesexpr noexpr
rm -r /tmp/ru-conventions /tmp/ru_RU.CP1251
: >/tmp/confirm-legacy
LC_ALL=ru_RU.CP1251 rm -i /tmp/confirm-legacy </cp1251-no
test -f /tmp/confirm-legacy
LC_ALL=ru_RU.CP1251 rm -i /tmp/confirm-legacy </cp1251-yes
test ! -e /tmp/confirm-legacy
for codeset in WINDOWS-1252 ISO-8859-15; do
    localedef -f "$codeset" -i de_DE /tmp/de-western
    LOCPATH=/tmp LC_ALL=de-western locale -k charmap d_fmt currency_symbol
    LOCPATH=/tmp LC_ALL=de-western iconv -f UTF-8 /western-currency
    rm -r /tmp/de-western
done
locale -ck LC_NUMERIC charmap
locale -ck abday day abmon am_pm t_fmt d_t_fmt ab_alt_mon era
locale -k currency_symbol mon_grouping frac_digits int_n_sign_posn
LC_MESSAGES=fr locale -ck LC_MESSAGES
LC_ALL=C LC_NUMERIC=invalid locale -k decimal_point
locale -c LC_COLLATE
if LC_NUMERIC=invalid locale -k decimal_point; then exit 90; fi
if locale missing-keyword; then exit 91; fi
if locale -am; then exit 92; fi
for profile in en_US de_DE; do
    localedef -f UTF-8 -i "$profile" "/tmp/$profile.UTF-8"
    LOCPATH=/tmp LC_ALL="$profile.UTF-8" locale -k charmap d_fmt decimal_point currency_symbol yesexpr
    LOCPATH=/tmp LC_ALL="$profile.UTF-8" date -u '+%A %B %x %X'
    LOCPATH=/tmp LC_ALL="$profile.UTF-8" sort /regional-order
    LOCPATH=/tmp LC_ALL="$profile.UTF-8" sh /regional-glob
    LOCPATH=/tmp LC_ALL="$profile.UTF-8" grep -x '[[=a=]]' /regional-order
done
printf 'locale passed\n'
"""
expected = """$ sh /checks
LANG=
LC_CTYPE="C"
LC_COLLATE="C"
LC_TIME="C"
LC_NUMERIC="C"
LC_MONETARY="C"
LC_MESSAGES="C"
LC_ALL=
LANG=POSIX
LC_CTYPE="POSIX"
LC_COLLATE="POSIX"
LC_TIME=
LC_NUMERIC="POSIX"
LC_MONETARY="POSIX"
LC_MESSAGES=fr
LC_ALL=
LANG=C
LC_CTYPE="POSIX"
LC_COLLATE="POSIX"
LC_TIME="POSIX"
LC_NUMERIC="POSIX"
LC_MONETARY="POSIX"
LC_MESSAGES="POSIX"
LC_ALL=POSIX
<one'two $three> <C> <C>
C
C.ASCII
C.UTF-8
C.UTF-8@unicode
POSIX
ru_RU.UTF-8
system-test
C
C.ASCII
C.UTF-8
C.UTF-8@unicode
POSIX
catalog-test
duplicate
mixed
ru_RU.UTF-8
system-test
LC_NUMERIC
C
C.ASCII
C.UTF-8
C.UTF-8@unicode
POSIX
catalog-test
duplicate
mixed
ru_RU.UTF-8
system-test
user-test
decimal_point=","
yesexpr="^[sS]"
ISO-8859-1
UTF-8
WINDOWS-1251
KOI8-R
CP866
ISO-8859-5
ASCII
WINDOWS-1252
ISO-8859-15
/usr/share/i18n/charmaps/US-ASCII
LC_NUMERIC
LC_CTYPE
decimal_point=","
/usr/share/i18n/charmaps/US-ASCII
LC_NUMERIC
charmap="/usr/share/i18n/charmaps/US-ASCII"
UTF-8
ASCII
ISO-8859-1
UTF-8
WINDOWS-1251
KOI8-R
CP866
ISO-8859-5
ISO-8859-1
d_fmt="%d.%m.%Y"
decimal_point=","
thousands_sep=" "
grouping=3;0
decimal_point="."
int_curr_symbol="RUB "
currency_symbol="₽"
mon_decimal_point=","
mon_thousands_sep=" "
mon_grouping=3;0
frac_digits=2
p_sep_by_space=1
decimal_point="."
вторник января январь 02.01.2024
@encoded-time@
@encoded-conventions@
LC_CTYPE
charmap="ISO-8859-1"
LC_NUMERIC
decimal_point="."
thousands_sep=""
grouping=-1
LC_TIME
abday="Sun;Mon;Tue;Wed;Thu;Fri;Sat"
day="Sunday;Monday;Tuesday;Wednesday;Thursday;Friday;Saturday"
abmon="Jan;Feb;Mar;Apr;May;Jun;Jul;Aug;Sep;Oct;Nov;Dec"
am_pm="AM;PM"
d_t_fmt="%a %b %e %T %Y"
t_fmt="%H:%M:%S"
era=""
ab_alt_mon="Jan;Feb;Mar;Apr;May;Jun;Jul;Aug;Sep;Oct;Nov;Dec"
currency_symbol=""
mon_grouping=-1
frac_digits=-1
int_n_sign_posn=-1
LC_MESSAGES
yesexpr="^[yY]"
noexpr="^[nN]"
decimal_point="."
LC_COLLATE
locale: LC_NUMERIC: unsupported locale
locale: missing-keyword: unknown category or keyword
locale: usage: locale [-a|-m] | locale [-ck] name ...
LC_CTYPE
LC_COLLATE
LC_NUMERIC
LC_MONETARY
LC_TIME
LC_MESSAGES
charmap="UTF-8"
d_fmt="%m/%d/%Y"
decimal_point="."
currency_symbol="$"
yesexpr="^[yY]"
Tuesday January 01/02/2024 03:04:05 AM
ä
z
/regional/ä
/regional/z
/regional/ä
ä
LC_CTYPE
LC_COLLATE
LC_NUMERIC
LC_MONETARY
LC_TIME
LC_MESSAGES
charmap="UTF-8"
d_fmt="%d.%m.%Y"
decimal_point=","
currency_symbol="€"
yesexpr="^[jJ]"
Dienstag Januar 02.01.2024 03:04:05
ä
z
/regional/ä
/regional/z
/regional/ä
ä
locale passed
$ exit
console: stopped
""".encode().replace(
    b"@encoded-time@\n",
    b"".join("вторник января январь 02.01.2024\n".encode(codeset)
             for codeset in ("CP1251", "KOI8-R", "CP866", "ISO-8859-5"))
    + b"LC_TIME\nLC_CTYPE\n"
    + "вторник января январь 02.01.2024\n".encode("KOI8-R")
    + b"LC_TIME\nLC_CTYPE\nTuesday January January 01/02/24\n",
)

time_and_number = 'd_fmt="%d.%m.%Y"\ndecimal_point=","\n'
money = 'currency_symbol="руб."\n'
messages = 'yesexpr="^[+1yYДд]"\nnoexpr="^[-0nNНн]"\n'
expected = expected.replace(b"ru_RU.UTF-8\n",
                            b"ru_RU.CP1251\nru_RU.CP866\nru_RU.ISO-8859-5\nru_RU.KOI8-R\nru_RU.UTF-8\n")
expected = expected.replace(
    b"@encoded-conventions@\n",
    b"".join((time_and_number + money + messages).encode(codeset)
             for codeset in ("CP1251", "KOI8-R", "CP866", "ISO-8859-5"))
    + messages.encode()
    + b"LC_MONETARY\nLC_MESSAGES\nLC_CTYPE\n" + (money + messages).encode("KOI8-R")
    + b'LC_MONETARY\nLC_MESSAGES\nLC_CTYPE\ncurrency_symbol=""\nyesexpr="^[yY]"\nnoexpr="^[nN]"\n'
    + b"rm: remove /tmp/confirm-legacy? rm: remove /tmp/confirm-legacy? "
    + b"".join(
        b"LC_CTYPE\nLC_COLLATE\nLC_NUMERIC\nLC_MONETARY\nLC_TIME\nLC_MESSAGES\n"
        + f'charmap="{codeset}"\nd_fmt="%d.%m.%Y"\ncurrency_symbol="€"\n€\n'.encode(codeset)
        for codeset in ("WINDOWS-1252", "ISO-8859-15")
    ),
)


def add(archive, name, data=None, mode=0o644):
    entry = tarfile.TarInfo(name)
    if data is None:
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
    else:
        entry.size, entry.mode = len(data), mode
        archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "locale.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for directory in (
            "bin", "usr", "usr/lib", "usr/lib/locale", "usr/lib/locale/system-test",
            "usr/share", "usr/share/i18n", "usr/share/i18n/charmaps", "usr/share/i18n/charmaps/directory", "usr/share/i18n/locales",
            "locale-catalog", "locale-fallback", "locale-catalog/catalog-test", "regional",
            "locale-catalog/duplicate", "locale-fallback/duplicate", "locale-catalog/invalid!",
            "locale-catalog/empty", "locale-catalog/corrupt", "locale-catalog/shadowed",
            "locale-fallback/shadowed", "locale-catalog/mixed", "locale-fallback/mixed",
        ):
            add(archive, directory)
        for name in ("sh", "locale", "printf", "date", "localedef", "sort", "grep", "rm", "iconv"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        charmap = "usr/share/i18n/charmaps/US-ASCII"
        add(archive, charmap, (Path(__file__).resolve().parents[1] / "rootfs" / charmap).read_bytes())
        add(archive, "usr/share/i18n/primary-equivalences.bin", Path(equivalents).read_bytes())
        for profile in ("en_US", "de_DE"):
            source = f"usr/share/i18n/locales/{profile}"
            add(archive, source, (Path(__file__).resolve().parents[1] / "rootfs" / source).read_bytes())
        add(archive, "regional-order", "z\nä\n".encode())
        add(archive, "regional/ä", b"")
        add(archive, "regional/z", b"")
        add(archive, "regional-glob",
            b"set -- /regional/*\nprintf '%s\\n' \"$@\"\n"
            b"set -- /regional/[[=a=]]\nprintf '%s\\n' \"$@\"\n"
            b"value=\xc3\xa4Z\ncase \"${value#[[=a=]]}\" in Z) :;; *) exit 93;; esac\n")
        messages = b"DCPU32-LOCALE\x01M^[sS]\0^[nN]\0"
        for directory in ("usr/lib/locale/system-test", "locale-catalog/catalog-test",
                          "locale-catalog/duplicate", "locale-fallback/duplicate",
                          "locale-catalog/invalid!", "locale-fallback/shadowed"):
            add(archive, directory + "/LC_MESSAGES", messages)
        for directory in ("locale-catalog/corrupt", "locale-catalog/shadowed", "locale-catalog/mixed"):
            add(archive, directory + "/LC_MESSAGES", messages[:-1])
        add(archive, "locale-catalog/plain-file", messages)
        add(archive, "locale-fallback/mixed/LC_NUMERIC", b"DCPU32-LOCALE\x01N" + bytes(4) + b",\0\0\0")
        add(archive, "user-locale-source", b'LC_NUMERIC\ndecimal_point ","\nthousands_sep "."\ngrouping 3\nEND LC_NUMERIC\n')
        add(archive, "copy-russian-time", b'LC_TIME\ncopy "ru_RU.CP1251"\nEND LC_TIME\n')
        add(archive, "override-russian-time", b'LC_TIME\ncopy "C"\nEND LC_TIME\n')
        add(archive, "copy-russian-conventions",
            b'LC_MONETARY\ncopy "ru_RU.CP1251"\nEND LC_MONETARY\nLC_MESSAGES\ncopy "ru_RU.UTF-8"\nEND LC_MESSAGES\n')
        add(archive, "override-russian-conventions",
            b'LC_MONETARY\ncopy "C"\nEND LC_MONETARY\nLC_MESSAGES\ncopy "C"\nEND LC_MESSAGES\n')
        add(archive, "cp1251-yes", "Да\n".encode("CP1251"))
        add(archive, "cp1251-no", "Нет\n".encode("CP1251"))
        add(archive, "western-currency", "€\n".encode())
        add(archive, "checks", script)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "1600000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events, "--rtc-us", "1704164645000000"], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout)
        assert result.stdout == expected, (image, result.stdout, expected)

print("POSIX locale reported guest environment, categories and libc data in both profiles")
