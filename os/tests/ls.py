#!/usr/bin/env python3
"""Exercise the guest ls command from the shell on both filesystem profiles."""
from io import BytesIO
from pathlib import Path
import re
from struct import pack
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory


def add(archive, name, mode, *, data=None, link=None, uid=0, gid=0, mtime=0):
    entry = tarfile.TarInfo(name)
    entry.mode = mode
    entry.uid = uid
    entry.gid = gid
    entry.mtime = mtime
    if data is not None:
        entry.size = len(data)
        archive.addfile(entry, BytesIO(data))
        return
    entry.type = tarfile.DIRTYPE if link is None else tarfile.SYMTYPE
    entry.linkname = link or ""
    archive.addfile(entry)


emulator, direct, ninep, binary = sys.argv[1:]
binary = Path(binary)
component = b"d" * 220
deep_script = b"d=" + component + br"""
(
    mkdir /tmp/deep && cd /tmp/deep || exit 2
    for level in 1 2 3 4 5 6
    do
        mkdir "$d" && cd "$d" || exit 2
    done
    : > marker
    ln -s . loop
) || exit 2
ls -R /tmp/deep || exit 2
ls -LR /tmp/deep
"""
deep_path = b"/tmp/deep"
deep_listing = b""
for _ in range(6):
    deep_listing += deep_path + b":\n" + component + b"\n\n"
    deep_path += b"/" + component
deep_listing += deep_path + b":\nloop\nmarker\n"

cases = [
    (b"ls", b"link\nnested\nrun\nz\n", 0),
    (b"ls -A", b".hidden\nlink\nnested\nrun\nz\n", 0),
    (b"ls -a", b".\n..\n.hidden\nlink\nnested\nrun\nz\n", 0),
    (b"ls -F", b"link@\nnested/\nrun*\nz\n", 0),
    (b"COLUMNS=14 ls -C", b"link    run\nnested  z\n", 0),
    (b"COLUMNS=14 ls -x", b"link    nested\nrun     z\n", 0),
    (b"COLUMNS=14 ls -m", b"link, nested, \nrun, z\n", 0),
    (b"COLUMNS=2 ls -C", b"link\nnested\nrun\nz\n", 0),
    (b"COLUMNS=0 ls -C", b"link    nested  run     z\n", 0),
    (b"COLUMNS=14 ls -lC", b"link    run\nnested  z\n", 0),
    (b"COLUMNS=14 ls -C1", b"link\nnested\nrun\nz\n", 0),
    (b"ls -dm z run", b"run, z\n", 0),
    (b"ls -dF link", b"link@\n", 0),
    (b"ls -H link", b"loop\n", 0),
    (b"ls -dHLp link", b"link/\n", 0),
    (b"ls /tree z", b"z\n\n/tree:\nlink\nnested\nrun\nz\n", 0),
    (b"ls -dS z run", b"z\nrun\n", 0),
    (b"ls -dSr z run", b"run\nz\n", 0),
    (b"ls -dtSc /blocks/two /blocks/one", b"/blocks/one\n/blocks/two\n", 0),
    (b"ls -i z", re.compile(rb"[1-9]\d* z\n"), 0),
    (b"ls -q /quirks", b"a?b\n", 0),
    (b"ls -l link", re.compile(rb"lrwxrwxrwx 1 root root \d+ Jan  1  1970 link -> nested\n"), 0),
    (b"ls -ln /dev/null", b"crw-rw-rw- 1 0 0 0,0 Jan  1  1970 /dev/null\n", 0),
    (b"ls -ln /dev/urandom", b"cr--r--r-- 1 0 0 1,1 Jan  1  1970 /dev/urandom\n", 0),
    (b"ls -n link", re.compile(rb"lrwxrwxrwx 1 0 0 \d+ Jan  1  1970 link -> nested\n"), 0),
    (b"ls -Cn1 link", re.compile(rb"lrwxrwxrwx 1 0 0 \d+ Jan  1  1970 link -> nested\n"), 0),
    (b"ls -ng /blocks/one", b"-rw-r--r-- 1 77 1 Jan  1  1970 /blocks/one\n", 0),
    (b"ls -no /blocks/one", b"-rw-r--r-- 1 42 1 Jan  1  1970 /blocks/one\n", 0),
    (b"ls -ngo /blocks/one", b"-rw-r--r-- 1 1 Jan  1  1970 /blocks/one\n", 0),
    (b"ls -s /blocks", b"total 4\n1 one\n3 two\n", 0),
    (b"ls -sk /blocks", b"total 2\n1 one\n2 two\n", 0),
    (b"COLUMNS=13 ls -sC /blocks", b"total 4\n1 one  3 two\n", 0),
    (b"ls -R /tree", b"/tree:\nlink\nnested\nrun\nz\n\n/tree/nested:\nloop\n", 0),
    (b"ls -R /tree/nested", b"/tree/nested:\nloop\n", 0),
    (b"ls -LR /tree/nested", b"/tree/nested:\nloop\nls: /tree/nested/loop: directory cycle\n", 1),
    (b"ls missing z", b"ls: missing: cannot access\nz\n", 1),
    (b"stty cols 14 && ls -C", b"link    run\nnested  z\n", 0),
    ("LANG=ru_RU.UTF-8 ls -dt /names/жук /names/ёж /names/е\u0308ж | cat".encode(),
     "/names/е\u0308ж\n/names/ёж\n/names/жук\n".encode(), 0),
    (b"stty cols 14 && COLUMNS=40 ls -C", b"link    nested  run     z\n", 0),
    (b"LC_COLLATE=ru_RU.UTF-8 ls /names | cat", "е\u0308ж\nёж\nжук\n".encode(), 0),
    (b"LC_ALL=C LC_COLLATE=ru_RU.UTF-8 ls /names | cat", "е\u0308ж\nжук\nёж\n".encode(), 0),
    (b"LC_COLLATE=ru_RU.UTF-8 ls -Sr /names | cat", "жук\nёж\nе\u0308ж\n".encode(), 0),
    (b"LC_CTYPE=C.UTF-8 ls -q /unicode-quirks", b"e?x\nx?y\n", 0),
    (b"LC_ALL=C LC_CTYPE=C.UTF-8 ls -q /unicode-quirks", b"e??x\nx?y\n", 0),
    (b"LC_CTYPE=C.UTF-8 ls /wide", "a\nb\u0301\nc\n界\n".encode(), 0),
    (b"LC_CTYPE=C.UTF-8 COLUMNS=6 ls -C /wide", "a   c\nb\u0301   界\n".encode(), 0),
    (b"LC_CTYPE=C.UTF-8 COLUMNS=6 ls -x /wide", "a   b\u0301\nc   界\n".encode(), 0),
    (b"LC_CTYPE=C.UTF-8 COLUMNS=6 ls -m /wide | cat", "a, b\u0301, \nc, 界\n".encode(), 0),
    (b"LC_CTYPE=C.UTF-8 ls /unicode-quirks | cat", b"e\xc2\x85x\nx\xffy\n", 0),
    (b"LC_TIME=ru_RU.UTF-8 ls -l link",
     re.compile(rb"lrwxrwxrwx 1 root root \d+ " + re.escape("янв.  1  1970 link -> nested\n".encode())), 0),
    (b"LC_ALL=C LC_TIME=ru_RU.UTF-8 ls -l link",
     re.compile(rb"lrwxrwxrwx 1 root root \d+ Jan  1  1970 link -> nested\n"), 0),
    (b"ls -ld /dates/recent /dates/old /dates/future",
     b"-rw-r--r-- 1 root root 0 Nov 15  2023 /dates/future\n"
     b"-rw-r--r-- 1 root root 0 May 14  2023 /dates/old\n"
     b"-rw-r--r-- 1 root root 0 May 17 22:13 /dates/recent\n", 0),
    (b"localedef -i /russian-time.src -f CP1251 /tmp/timefmt >/dev/null", b"", 0),
    (b"LOCPATH=/tmp LC_TIME=timefmt ls -l link | cat",
     re.compile(rb"lrwxrwxrwx 1 root root \d+ " + re.escape("янв.  1  1970 link -> nested\n".encode("cp1251"))), 0),
    (b"LC_TIME=ru_RU.UTF-8 date -u +%b", "нояб.\n".encode(), 0),
    (b"TZ=America/New_York ls -ln /blocks/one /dates/recent",
     b"-rw-r--r-- 1 42 77 1 Dec 31  1969 /blocks/one\n"
     b"-rw-r--r-- 1 0 0 0 May 17 17:13 /dates/recent\n", 0),
    (b"( . /ls-deep )", deep_listing * 2 + b"ls: " + deep_path + b"/loop: directory cycle\n", 1),
]

with TemporaryDirectory() as directory:
    temp = Path(directory)
    volume = temp / "files.ustar"
    events = temp / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        add(archive, "bin", 0o755)
        add(archive, "bin/ls", 0o755, data=binary.read_bytes())
        add(archive, "bin/printf", 0o755, data=binary.with_name("printf").read_bytes())
        add(archive, "bin/stty", 0o755, data=binary.with_name("stty").read_bytes())
        add(archive, "bin/cat", 0o755, data=binary.with_name("cat").read_bytes())
        add(archive, "bin/localedef", 0o755, data=binary.with_name("localedef").read_bytes())
        add(archive, "bin/date", 0o755, data=binary.with_name("date").read_bytes())
        add(archive, "bin/mkdir", 0o755, data=binary.with_name("mkdir").read_bytes())
        add(archive, "bin/ln", 0o755, data=binary.with_name("ln").read_bytes())
        add(archive, "ls-deep", 0o644, data=deep_script)
        for name in ("usr", "usr/share", "usr/share/zoneinfo", "usr/share/zoneinfo/America"):
            add(archive, name, 0o755)
        est = b"TZif" + bytes(16) + pack(">6I", 0, 0, 0, 0, 1, 4)
        est += pack(">iBB", -18000, 0, 0) + b"EST\0"
        add(archive, "usr/share/zoneinfo/America/New_York", 0o644, data=est)
        add(archive, "etc", 0o755)
        add(archive, "etc/passwd", 0o644, data=b"root:x:0:0:root:/:/bin/sh\n")
        add(archive, "etc/group", 0o644, data=b"root:x:0:\n")
        add(archive, "russian-time.src", 0o644, data=b'LC_TIME\ncopy "ru_RU.UTF-8"\nEND LC_TIME\n')
        add(archive, "dates", 0o755)
        add(archive, "dates/recent", 0o644, data=b"", mtime=1_684_361_600)
        add(archive, "dates/old", 0o644, data=b"", mtime=1_684_102_400)
        add(archive, "dates/future", 0o644, data=b"", mtime=1_700_086_400)
        add(archive, "blocks", 0o755)
        add(archive, "blocks/one", 0o644, data=b"1", uid=42, gid=77)
        add(archive, "blocks/two", 0o644, data=bytes(1025))
        add(archive, "quirks", 0o755)
        add(archive, "quirks/a\x01b", 0o644, data=b"")
        add(archive, "unicode-quirks", 0o755)
        add(archive, "unicode-quirks/e\u0085x", 0o644, data=b"")
        add(archive, "unicode-quirks/x\udcffy", 0o644, data=b"")
        add(archive, "wide", 0o755)
        for name in ("a", "b\u0301", "c", "界"):
            add(archive, "wide/" + name, 0o644, data=b"")
        add(archive, "names", 0o755)
        add(archive, "names/ёж", 0o644, data=b"")
        add(archive, "names/жук", 0o644, data=b"")
        add(archive, "names/е\u0308ж", 0o644, data=b"x")
        add(archive, "tree", 0o755)
        add(archive, "tree/z", 0o644, data=b"0123")
        add(archive, "tree/run", 0o755, data=b"1")
        add(archive, "tree/.hidden", 0o644, data=b"")
        add(archive, "tree/nested", 0o755)
        add(archive, "tree/link", 0o777, link="nested")
        add(archive, "tree/nested/loop", 0o777, link=".")
    for image in direct, ninep:
        for offset in range(0, len(cases), 3):
            # Each group must fit in the UART queue at boot.
            group = cases[offset:offset + 3]
            lines = [command + b"; printf 'status:%s\\n' \"$?\"" for command, _, _ in group]
            commands = b"\n".join([b"cd /tree", *lines, b"exit", b""])
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            result = subprocess.run(
                [emulator, "run", image, "160000000", "--ram-mib", "16", "--rtc-us", "1700000000000000",
                 "--disk-ro", str(volume), "--events", str(events)], capture_output=True,
            )
            assert result.returncode == 0, result
            assert result.stdout.startswith(b"$ cd /tree\n"), result
            remaining = result.stdout[len(b"$ cd /tree\n"):]
            for line, (_, contents, status) in zip(lines, group):
                prefix = b"$ " + line + b"\n"
                assert remaining.startswith(prefix), (image, line, remaining, result.stderr)
                output, separator, remaining = remaining[len(prefix):].partition(f"status:{status}\n".encode())
                assert separator, (image, line, result)
                correct = output == contents if isinstance(contents, bytes) else contents.fullmatch(output)
                assert correct, (image, line, output, contents)
            assert remaining == b"$ exit\nconsole: stopped\n", result
            assert b"Halted " in result.stderr, result
print("ls file selection, ordering, formatting and recursion passed in both filesystem profiles")
