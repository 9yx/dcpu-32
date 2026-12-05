"""Verify POSIX locale reporting from the guest shell."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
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
LC_ALL=C.UTF-8 locale -m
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
locale -ck LC_NUMERIC charmap
locale -ck abday day abmon am_pm t_fmt d_t_fmt ab_alt_mon era
locale -k currency_symbol mon_grouping frac_digits int_n_sign_posn
LC_MESSAGES=fr locale -ck LC_MESSAGES
LC_ALL=C LC_NUMERIC=invalid locale -k decimal_point
locale -c LC_COLLATE
if LC_NUMERIC=invalid locale -k decimal_point; then exit 90; fi
if locale missing-keyword; then exit 91; fi
if locale -am; then exit 92; fi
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
POSIX
ru_RU.UTF-8
ISO-8859-1
UTF-8
WINDOWS-1251
KOI8-R
CP866
ISO-8859-5
ASCII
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
locale passed
$ exit
console: stopped
""".encode()


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "locale.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "locale", "printf", "date"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        add(archive, "checks", script)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events, "--rtc-us", "1704164645000000"], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout)
        assert result.stdout == expected, (image, result.stdout, expected)

print("POSIX locale reported guest environment, categories and libc data in both profiles")
