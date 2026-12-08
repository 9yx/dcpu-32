"""Verify text and NUL argument streams in both guest boot profiles."""
from io import BytesIO
import os
from pathlib import Path
import pty
import re
import select
from subprocess import PIPE, Popen, run
import sys
import tarfile
from tempfile import TemporaryDirectory
from time import monotonic

emulator, binaries, *images = sys.argv[1:]
bins = Path(binaries)
checks = br"""cat /words | xargs -n2 /bin/printf '<%s>\n'
xargs -0 /bin/printf '[%s]\n' </nul
xargs -0 -L 2 /batch </nul
find /names -type f -print0 | xargs -0 /bin/printf 'file=<%s>\n'
xargs -E END </stop
(xargs -E END; cat) </stop
(xargs -L 1 -E END; cat) </line-stop
cat /stop | xargs -E END
xargs -L 1 /bin/printf '<%s>\n' </lines
LC_ALL=C.UTF-8 xargs -n1 /bin/printf '<%s>\n' </localized-words
LC_ALL=C LC_CTYPE=C.UTF-8 xargs -n1 /bin/printf '<%s>\n' </localized-words
LC_ALL=C.UTF-8 xargs -L 2 /bin/echo item </localized-lines
LC_ALL=C.UTF-8 xargs -I '{}' /bin/printf '<%s>\n' '{}' </localized-insert
LC_ALL=C.UTF-8 xargs /bin/printf '<%s>\n' </boundary
xargs -I '{}' /bin/printf '%s\n' 'prefix={}!' </replace
xargs -s 15 echo </sized
xargs -xs 15 echo </sized
printf 'limit=%s\n' "$?"
xargs -s 9 echo </size-boundary
xargs -s 10 echo </size-boundary
xargs -xs 9 echo </size-boundary
printf 'exact-limit=%s\n' "$?"
xargs -s 9 -I '{}' echo '{}' </insert-boundary
printf 'insert-limit=%s\n' "$?"
xargs -r echo skipped </empty
xargs echo empty </empty
xargs -I '{}' echo insert-empty '{}' </empty
xargs -rI '{}' echo skipped '{}' </empty
xargs -I '{}' -E END echo insert-eof '{}' </first-eof
printf "''\n" | xargs -rI '{}' /bin/printf 'insert-quoted=<%s>\n' '{}'
xargs -s 7 -I '{}' echo '{}' </empty
printf 'empty-insert-limit=%s\n' "$?"
xargs -n1 /result </codes
printf 'continued=%s\n' "$?"
xargs -n1 /result </fatal
printf 'stopped=%s\n' "$?"
xargs /bin/cat </empty
xargs /missing </empty
printf 'missing=%s\n' "$?"
xargs /blocked </empty
printf 'blocked=%s\n' "$?"
xargs </unmatched
printf 'quoting=%s\n' "$?"
xargs /batch </big
"""
expected_prefix = """$ . /checks
<one>
<two words>
<escaped space>
<>
[space name]
[quo'te]
[]
batch=2
batch=1
file=</names/a b>
file=</names/quo'te>
first
first
ignored
first
next
first
<one twothree>
<four>
<a>
<b>
<c\u2003d>
<e\u2003f>
<a\u2003b>
<c\u2003d>
<e\u2003f>
item ab c\u2003
item d\u2003
<x\u2003y\u2003>
<edge>
prefix=two words!
prefix=third line!
12345
67890
xargs: echo: command line is too large
limit=1
a
b
a b
xargs: echo: command line is too large
exact-limit=1
xargs: echo: replacement is too large
insert-limit=1
empty
insert-empty {}
insert-eof {}
insert-quoted=<>
xargs: echo: initial command line is too large
empty-insert-limit=1
seen=127
seen=0
continued=1
seen=255
xargs: /result: exited with status 255
stopped=1
xargs: /missing: not found
missing=127
xargs: /blocked: cannot execute
blocked=126
xargs: unmatched quote
quoting=1
""".encode()
prompt = br"""xargs -p -n1 echo </answers
printf 'prompt=%s\n' "$?"
"""
locale_prompt = br"""localedef -i /yes-locale -f UTF-8 /tmp/xargs-locale >/dev/null || exit 98
LOCPATH=/tmp LC_CTYPE=C.UTF-8 LC_MESSAGES=xargs-locale xargs -p -n1 echo </locale-answers
printf 'localized-prompt=%s\n' "$?"
"""


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size = len(data)
    entry.mode = mode
    archive.addfile(entry, BytesIO(data))


def receive(master, marker):
    output = b""
    deadline = monotonic() + 10
    while marker not in output:
        remaining = deadline - monotonic()
        assert remaining > 0 and select.select([master], [], [], remaining)[0], output
        output += os.read(master, 2048)
    return output


def check_prompt(image, volume):
    master, slave = pty.openpty()
    command = [emulator, "run", image, "350000000", "--ram-mib", "32",
               "--console", "--disk-ro", volume]
    try:
        with Popen(command, stdin=slave, stdout=slave, stderr=PIPE) as guest:
            try:
                receive(master, b"$ ")
                os.write(master, b". /prompt\n")
                receive(master, b"echo approved?...")
                os.write(master, b"y\n")
                approved = receive(master, b"echo declined?...")
                assert b"\r\napproved\r\n" in approved, approved
                os.write(master, b"n\n")
                declined = receive(master, b"prompt=0\r\n")
                assert b"\r\ndeclined\r\n" not in declined, declined
                os.write(master, b". /locale-prompt\n")
                receive(master, b"echo localized-declined?...")
                os.write(master, "да! лишнее\n".encode())
                skipped = receive(master, b"echo localized-approved?...")
                assert b"\r\nlocalized-declined\r\n" not in skipped, skipped
                os.write(master, "да!\n".encode())
                localized = receive(master, b"localized-prompt=0\r\n")
                assert b"\r\nlocalized-approved\r\n" in localized, localized
                os.write(master, b"exit 0\n")
                _, error = guest.communicate(timeout=10)
                assert guest.returncode == 0 and b"Halted " in error, error
            finally:
                if guest.poll() is None:
                    guest.kill()
    finally:
        os.close(slave)
        os.close(master)


with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "xargs.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for name in ("bin", "names"):
            entry = tarfile.TarInfo(name)
            entry.type = tarfile.DIRTYPE
            entry.mode = 0o755
            archive.addfile(entry)
        for name in ("sh", "xargs", "find", "echo", "printf", "cat", "localedef"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        for name, data in (
            ("checks", checks), ("prompt", prompt), ("answers", b"approved declined\n"),
            ("locale-prompt", locale_prompt), ("locale-answers", b"localized-declined localized-approved\n"),
            ("yes-locale", 'LC_MESSAGES\nyesexpr "^да!$"\nnoexpr "^нет$"\nEND LC_MESSAGES\n'.encode()),
            ("words", b"one 'two words' escaped\\ space ''\n"),
            ("nul", b"space name\0quo'te\0\0"), ("names/a b", b""), ("names/quo'te", b""),
            ("stop", b"first 'END' ignored\n"), ("first-eof", b"'END'\nignored\n"),
            ("line-stop", b"first\nEND\nnext\n"),
            ("lines", b"one two \t\n\nthree\nfour\n"),
            ("localized-words", "a\u2003b 'c\u2003d' e\\\u2003f\n".encode()),
            ("localized-lines", "a\u2003\n\nb\nc\\\u2003\nd'\u2003'\n".encode()),
            ("localized-insert", "\u2003x\u2003y\u2003\n".encode()),
            ("boundary", b" " * 4095 + "\u2003edge\n".encode()),
            ("replace", b"  two words\n 'third line'\n"), ("empty", b""),
            ("codes", b"127 0\n"), ("fatal", b"255 0\n"), ("unmatched", b"'never closed\n"),
            ("sized", b"12345 67890\n"), ("big", (b"X" * 100 + b"\n") * 80),
            ("size-boundary", b"a b\n"), ("insert-boundary", b"abc\n"),
            ("blocked", b"exit 0\n"),
        ):
            add(archive, name, data)
        add(archive, "result", br"""/bin/printf 'seen=%s\n' "$1"
exit "$1"
""", 0o755)
        add(archive, "batch", br"""/bin/printf 'batch=%s\n' "$#"
""", 0o755)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in images:
        result = run([emulator, "run", image, "800000000", "--ram-mib", "32",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout.startswith(expected_prefix), (image, result.stdout, result.stderr)
        tail = result.stdout[len(expected_prefix):]
        assert re.fullmatch(rb"(batch=[1-9][0-9]*\n)+\$ exit 0\nconsole: stopped\n", tail), tail
        groups = [int(size) for size in re.findall(rb"batch=(\d+)", tail)]
        assert len(groups) > 1 and sum(groups) == 80 and max(groups) <= 29, groups
        check_prompt(image, volume)

print("xargs respects input boundaries, argument limits, exit statuses and prompts in both profiles")
