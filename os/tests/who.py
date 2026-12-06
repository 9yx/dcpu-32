"""Exercise session accounting and terminal messaging in both guest profiles."""
from io import BytesIO
from pathlib import Path
from struct import pack
from subprocess import run
from tempfile import TemporaryDirectory
import re
import sys
import tarfile

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)


def record(user, terminal, pid, kind, bank=0):
    entry = pack("<4s32s4s32sihqi", b"UTX1", user, b"", terminal, pid, kind, 1700000000, 0)
    blank = bytes(len(entry))
    return bytes([bank]) + (blank + entry if bank else entry + blank)


records = b"".join((
    record(b"", b"", 0, 2),
    record(b"alice", b"/dev/tty", 1, 7, bank=1),
    record(b"bob", b"pts/17", 14, 7),
    record(b"", b"tty2", 16, 6),
    record(b"ended", b"pts/18", 21, 8),
    record(b"initproc", b"", 22, 5),
    record(b"", b"", 0, 4),
    record(b"", b"", 0, 3),
))
checks = br"""set -e
who -q
TZ=UTC0 who -qTam /records
if mesg; then exit 33; fi
TZ=UTC0 who -Ts /records
mesg y </dev/null >/tmp/mesg
mesg </dev/null
TZ=UTC0 who -Ts /records
if mesg n; then exit 34; fi
if mesg </dev/null >/dev/null 2>&1; then exit 35; else test "$?" -eq 2; fi
TZ=UTC0 who -b /records
TZ=UTC0 who -l /records
TZ=UTC0 who -d /records
TZ=UTC0 who -p /records
TZ=UTC0 who -t /records
umask 022
mkdir /tmp/.dcpu32-accounting
cat /records >/tmp/.dcpu32-accounting/utmpx
TZ=UTC-02 who am I </dev/null
TZ=UTC0 who -Hu
if who /missing >/dev/null 2>&1; then exit 31; fi
if who /invalid >/dev/null 2>&1; then exit 32; fi
"""
expected = (
    b"$ sh /checks\n"
    b"\n# users=0\n"
    b"alice bob\n# users=2\n"
    b"is n\n"
    b"alice - tty Nov 14 22:13\n"
    b"bob ? pts/17 Nov 14 22:13\n"
    b"is y\n"
    b"alice + tty Nov 14 22:13\n"
    b"bob ? pts/17 Nov 14 22:13\n"
    b" system boot Nov 14 22:13\n"
    b"LOGIN tty2 Nov 14 22:13 16\n"
    b"ended pts/18 Nov 14 22:13 21 term=? exit=?\n"
    b"initproc  Nov 14 22:13 22\n"
    b" old time Nov 14 22:13\n"
    b" new time Nov 14 22:13\n"
    b"alice tty Nov 15 00:13\n"
    b"NAME LINE TIME IDLE PID\n"
    b"alice tty Nov 14 22:13 . 1\n"
    b"bob pts/17 Nov 14 22:13 ? 14\n"
    b"$ exit $?\nconsole: stopped\n"
)
def archive_files(volume, programs, files):
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for directory in ("bin", "etc"):
            entry = tarfile.TarInfo(directory)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        for name in programs:
            contents = (bins / name).read_bytes()
            entry = tarfile.TarInfo(f"bin/{name}")
            entry.size, entry.mode = len(contents), 0o755
            archive.addfile(entry, BytesIO(contents))
        for name, contents in files:
            entry = tarfile.TarInfo(name)
            entry.size = len(contents)
            archive.addfile(entry, BytesIO(contents))


def receive(step, data):
    return "".join(f"{step} rx {byte}\n" for byte in data)


def replay(image, volume, script):
    events.write_text(script)
    return run([emulator, "run", image, "70000000", "--ram-mib", "16",
                "--disk-ro", volume, "--events", events, "--rtc-us", "1700000000000000"],
               capture_output=True, timeout=30)


def boot(image, volume, commands, expected):
    result = replay(image, volume, receive(0, commands))
    assert result.returncode == 0 and b"Halted " in result.stderr, result
    assert result.stdout == expected, (image, result.stdout, expected, result.stderr)


def interrupt_write(image, volume):
    command = b"TZ=UTC0 write root\n"
    connected = b"$ " + command + b"\nMessage from root (tty) [Nov 14 22:13]...\n\x07\x07"
    start = receive(0, command)
    waiting = replay(image, volume, start)
    assert waiting.stdout == connected and b"Waiting steps=" in waiting.stderr, waiting
    step = int(re.search(rb"Waiting steps=(\d+)", waiting.stderr)[1])
    interrupted = start + receive(step, b"\x03")
    prompt = replay(image, volume, interrupted)
    assert prompt.stdout == connected + b"EOT\n$ " and b"Waiting steps=" in prompt.stderr, prompt
    step = int(re.search(rb"Waiting steps=(\d+)", prompt.stderr)[1])
    result = replay(image, volume, interrupted + receive(step, b"echo $?\nexit 0\n"))
    assert result.returncode == 0 and b"Halted " in result.stderr, result
    assert result.stdout == connected + b"EOT\n$ echo $?\n0\n$ exit 0\nconsole: stopped\n", result


with TemporaryDirectory() as temp:
    temp = Path(temp)
    volume = temp / "root.ustar"
    configured = temp / "configured.ustar"
    archive_files(volume, ("sh", "who", "mesg", "mkdir", "cat"),
                  (("records", records), ("checks", checks), ("invalid", bytes(181))))
    utf8_prefix = b"a" * 255 + "🙂 Л\u2003".encode()
    legacy_message = "Привет\n".encode("cp1251")
    archive_files(configured, ("sh", "who", "date", "write", "echo"),
                  (("etc/console-login", b"root\n"), ("message", b"hello\x1b\x07\n"),
                   ("utf8-message", utf8_prefix + b"\x1b\x9b\xff\t\n\xe2\x82"),
                   ("legacy-message", legacy_message)))
    events = temp / "events"
    first_step = b"date -u 111423002023 >/dev/null"
    second_step = b"date -u 111423452023 >/dev/null"
    restart = b"exec /bin/sh -c 'who -q; TZ=UTC0 who -b; TZ=UTC0 who -t; TZ=UTC0 who am i'"
    message = b"TZ=UTC0 write root /dev/tty </message"
    missing = b"write root pts/99 </message 2>/dev/null; echo $?"
    commands = b"\n".join((b"TZ=UTC0 who am i", message, missing, b"who -t",
                            first_step, second_step, restart, b""))
    configured_output = (
        b"$ TZ=UTC0 who am i\nroot tty Nov 14 22:13\n"
        b"$ " + message + b"\n\nMessage from root (tty) [Nov 14 22:13]...\n"
        b"\x07\x07hello\\033\x07\nEOT\n"
        b"$ " + missing + b"\n1\n"
        b"$ who -t\n"
        b"$ " + first_step + b"\n"
        b"$ " + second_step + b"\n"
        b"$ " + restart + b"\nroot\n# users=1\n"
        b" system boot Nov 14 22:13\n"
        b" old time Nov 14 23:00\n"
        b" new time Nov 14 23:45\n"
        b"root tty Nov 14 22:13\nconsole: stopped\n"
    )
    utf8 = b"TZ=UTC0 LC_CTYPE=C.UTF-8 write root </utf8-message"
    legacy = b"TZ=UTC0 LC_CTYPE=ru_RU.CP1251 write root </legacy-message"
    posix = b"TZ=UTC0 LC_ALL=C LC_CTYPE=ru_RU.CP1251 write root </legacy-message"
    message_header = b"\n\nMessage from root (tty) [Nov 14 22:13]...\n\x07\x07"
    locale_commands = b"\n".join((utf8, legacy, posix, b"exit", b""))
    locale_output = (
        b"$ " + utf8 + message_header + utf8_prefix + b"\\033\\233\\377\t\n\\342\\202EOT\n"
        b"$ " + legacy + message_header + legacy_message + b"EOT\n"
        b"$ " + posix + message_header + b"\\317\\360\\350\\342\\345\\362\nEOT\n"
        b"$ exit\nconsole: stopped\n"
    )
    for image in (direct, ninep):
        boot(image, volume, b"sh /checks\nexit $?\n", expected)
        boot(image, configured, commands, configured_output)
        interrupt_write(image, configured)
        boot(image, configured, locale_commands, locale_output)

print("who, mesg, and write passed through both guest profiles")
