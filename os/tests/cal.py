"""Check the XSI civil calendar in the direct and 9P shell profiles."""
from calendar import month_name
from io import BytesIO
from pathlib import Path
from struct import pack
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = br"""cal 9 1752
cal 2 1700
cal 2 1900
cal 2 2000
cal 1 1
cal 12 9999
cal -- 83
cal 1752
LC_TIME=ru_RU.UTF-8 cal 1 2024
LC_TIME=ru_RU.UTF-8 cal 2024
LC_ALL=C LC_TIME=ru_RU.UTF-8 cal 1 2024
localedef -i /russian-time.src -f CP1251 /tmp/timefmt >/dev/null || exit 98
LOCPATH=/tmp LC_TIME=timefmt cal 1 2024
localedef -i /wide-time.src -f UTF-8 /tmp/widetime >/dev/null || exit 97
LOCPATH=/tmp LC_TIME=widetime cal 1 2024
date -u 010100002024 >/dev/null || exit 99
TZ=UTC0 cal
TZ=EST5 cal
TZ=Asia/Kathmandu date '+%F %H:%M %z %Z'
TZ=Asia/Kathmandu date 010100002024 >/dev/null || exit 96
TZ=Asia/Kathmandu cal
TZ=Asia/Kathmandu date -u '+%F %H:%M'
TZ=Asia/Kathmandu touch -d 2024-01-01T00:00:00 /tmp/named || exit 95
touch -d 2023-12-31T18:15:00Z /tmp/utc || exit 94
if test /tmp/named -nt /tmp/utc || test /tmp/named -ot /tmp/utc; then exit 93; fi
TZ=:Asia/Kathmandu touch -t 202401010100 /tmp/named || exit 92
touch -d 2023-12-31T19:15:00Z /tmp/utc || exit 91
if test /tmp/named -nt /tmp/utc || test /tmp/named -ot /tmp/utc; then exit 90; fi
cal 0 2024; printf 'invalid-month:%s\n' "$?"
cal 10000; printf 'invalid-year:%s\n' "$?"
cal +2024; printf 'invalid-decimal:%s\n' "$?"
cal 1 2024 2; printf 'extra-operand:%s\n' "$?"
"""

WEEK = "Su Mo Tu We Th Fr Sa"
RUSSIAN_WEEK = "вс пн вт ср чт пт сб"
RUSSIAN_MONTHS = ("", "январь", "февраль", "март", "апрель", "май", "июнь",
                  "июль", "август", "сентябрь", "октябрь", "ноябрь", "декабрь")


def centered(text, width):
    return " " * ((width - len(text)) // 2) + text


def grid(year, month):
    slots = ["  "] * 42
    for day in range(1, 32):
        julian = (year, month, day) <= (1752, 9, 2)
        if (1752, 9, 2) < (year, month, day) < (1752, 9, 14):
            continue
        leap = year % 4 == 0 and (julian or year % 100 != 0 or year % 400 == 0)
        limit = (31, 28 + leap, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31)[month - 1]
        if day > limit:
            break

        shift = (14 - month) // 12
        y, m = year + 4800 - shift, month + 12 * shift - 3
        jdn = day + (153 * m + 2) // 5 + 365 * y + y // 4
        jdn += -32083 if julian else -(y // 100) + y // 400 - 32045
        if day == 1:
            first = jdn
            offset = (jdn + 1) % 7
        slot = offset + jdn - first
        slots[slot] = f"{day:2d}"

    rows = [" ".join(slots[start:start + 7]).rstrip() for start in range(0, 42, 7)]
    return [row for row in rows if row]


def month_view(year, month, names=month_name, week=WEEK):
    return [centered(f"{names[month]} {year}", 20), week, *grid(year, month)]


def year_view(year, names=month_name, weekdays=WEEK):
    rows = [centered(str(year), 64)]
    for first in range(1, 13, 3):
        months = range(first, first + 3)
        rows.extend(("", "  ".join(centered(names[m], 20).ljust(20) for m in months).rstrip(),
                     "  ".join([weekdays] * 3)))
        grids = [grid(year, month) for month in months]
        for week in range(max(map(len, grids))):
            rows.append("  ".join((days[week] if week < len(days) else "").ljust(20) for days in grids).rstrip())
    return rows


expected = ["$ sh /checks"]
for year, month in [(1752, 9), (1700, 2), (1900, 2), (2000, 2), (1, 1), (9999, 12)]:
    expected += month_view(year, month)
expected += year_view(83) + year_view(1752)
russian_month = month_view(2024, 1, RUSSIAN_MONTHS, RUSSIAN_WEEK)
expected += russian_month + year_view(2024, RUSSIAN_MONTHS, RUSSIAN_WEEK) + month_view(2024, 1)
expected_bytes = ("\n".join(expected) + "\n").encode() + ("\n".join(russian_month) + "\n").encode("cp1251")
expected = month_view(2024, 1, week="月 Mo Tu We Th Fr Sa")
expected += month_view(2024, 1) + month_view(2023, 12)
expected += ["2024-01-01 05:45 +0545 +0545"] + month_view(2024, 1) + ["2023-12-31 18:15"]
for label in ("invalid-month", "invalid-year", "invalid-decimal", "extra-operand"):
    expected += ["cal: usage: cal [[month] year]", f"{label}:2"]
expected += ["$ exit", "console: stopped", ""]
expected = expected_bytes + "\n".join(expected).encode()


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "cal.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for name in ("bin", "usr", "usr/share", "usr/share/zoneinfo", "usr/share/zoneinfo/Asia"):
            entry = tarfile.TarInfo(name)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        # A fixed-offset TZif keeps the guest regression independent of host tzdata.
        kathmandu = b"TZif" + bytes(16) + pack(">6I", 0, 0, 0, 0, 1, 6)
        kathmandu += pack(">iBB", 20700, 0, 0) + b"+0545\0"
        add(archive, "usr/share/zoneinfo/Asia/Kathmandu", kathmandu)
        for name in ("sh", "cal", "date", "printf", "localedef", "touch", "test"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        add(archive, "russian-time.src", b'LC_TIME\ncopy "ru_RU.UTF-8"\nEND LC_TIME\n')
        add(archive, "wide-time.src", ('LC_TIME\nabday "月曜";"Mon";"Tue";"Wed";"Thu";"Fri";"Sat"\n'
                                      'END LC_TIME\n').encode())
        add(archive, "checks", script)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout)
        if result.stdout != expected:
            from difflib import unified_diff
            diff = "".join(unified_diff(expected.decode(errors="backslashreplace").splitlines(True),
                                        result.stdout.decode(errors="backslashreplace").splitlines(True)))
            raise AssertionError((image, diff))

print("XSI cal passed calendar reform, leap years, year bounds, LC_TIME and TZ in both profiles")
