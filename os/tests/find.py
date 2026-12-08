#!/usr/bin/env python3
"""Exercise find's expression and traversal from the guest shell."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory


def add(archive, name, *, data=None, link=None, mode=0o755, uid=0, gid=0):
    entry = tarfile.TarInfo(name)
    entry.mode = mode
    entry.uid = uid
    entry.gid = gid
    if data is not None:
        entry.size = len(data)
        archive.addfile(entry, BytesIO(data))
    else:
        entry.type = tarfile.DIRTYPE if link is None else tarfile.SYMTYPE
        entry.linkname = link or ""
        archive.addfile(entry)


emulator, direct, ninep, binary = sys.argv[1:]
binary = Path(binary)
cases = [
    (b"find /tree/sub/", b"/tree/sub/\n/tree/sub/b.txt\n/tree/sub/back\n", 0),
    (b"find /tree -iname '*.txt'", b"/tree/a.TXT\n/tree/sub/b.txt\n", 0),
    (b"LC_ALL=C.UTF-8 find /names -name '?.txt'", "/names/Ж.txt\n/names/é.txt\n".encode(), 0),
    (b"LC_ALL=C LC_CTYPE=C.UTF-8 find /names -name '?.txt'", b"", 0),
    (b"LC_ALL=C.UTF-8 find /names -name '[[:upper:]].txt'", "/names/Ж.txt\n".encode(), 0),
    ("LC_ALL=C.UTF-8 find /names -iname 'ж.TXT'".encode(), "/names/Ж.txt\n".encode(), 0),
    ("LC_ALL=C.UTF-8 find /names -iname '[ж].TXT'".encode(), "/names/Ж.txt\n".encode(), 0),
    (b"LC_ALL=C.UTF-8 find /names -path '/names/?.txt'", "/names/Ж.txt\n/names/é.txt\n".encode(), 0),
    (b"localedef -i /collation -f UTF-8 /tmp/find-locale >/dev/null && "
     b"LOCPATH=/tmp LC_CTYPE=C.UTF-8 LC_COLLATE=find-locale find /names -name '[[.ch.]].txt'",
     b"/names/ch.txt\n", 0),
    (b"find /tree -name sub -prune -o -iname '*.txt' -print", b"/tree/a.TXT\n", 0),
    (b"find /tree/sub -prune -a -depth -print", b"/tree/sub/b.txt\n/tree/sub/back\n/tree/sub\n", 0),
    (b"find -H /tree/alias -type f", b"/tree/alias/b.txt\n", 0),
    (b"find -L /tree/dangling -type l", b"/tree/dangling\n", 0),
    (b"find /tree -type f -size +1c -perm -u=r -user root -group root -links 1", b"/tree/a.TXT\n", 0),
    (b"umask 077; find /tree/a.TXT /tree/.hidden -perm '=r,u+w'", b"/tree/.hidden\n", 0),
    (b"umask 077; find /tree/a.TXT /tree/.hidden -perm '-+r'", b"/tree/a.TXT\n/tree/.hidden\n", 0),
    (b"umask 077; find /tree/a.TXT /tree/.hidden -perm 'a=r,u+w'", b"/tree/a.TXT\n", 0),
    (b"umask 077; find /tree/a.TXT /tree/.hidden -perm '-a+r'", b"/tree/a.TXT\n", 0),
    (b"umask 077; find /tree/a.TXT /tree/.hidden -perm 'a=r,-r,u=rw'", b"/tree/a.TXT\n", 0),
    (b"find /tree -nouser -nogroup", b"/tree/.hidden\n", 0),
    (b"find /tree -type f -size 1 -mtime +1 -path '*/b.txt' -print0", b"/tree/sub/b.txt\0", 0),
    (b"umask 027; find /tree/a.TXT -exec sh -c umask ';'", b"0027\n", 0),
    (b"find /tree/a.TXT ! -newer /tree/sub/b.txt", b"/tree/a.TXT\n", 0),
    (b"find /tree/a.TXT -exec printf '%s\\n' '{}' ';'", b"/tree/a.TXT\n", 0),
    (b"programs-probe --ignore-sigchld find /tree/a.TXT "
     b"-exec programs-probe --check-ignored-sigchld ';' -print", b"/tree/a.TXT\n", 0),
    (b"programs-probe --ignore-sigchld find /tree/a.TXT /tree/sub/b.txt "
     b"-exec programs-probe --check-ignored-sigchld '{}' +", b"", 0),
    (b"find /tree -iname '*.txt' -exec printf '<%s>\\n' '{}' +", b"</tree/a.TXT>\n</tree/sub/b.txt>\n", 0),
    (b"""find /tree -type f -exec sh -c 'printf "%s\\n" "$#"; exit 126' sh '{}' +""", b"3\n", 1),
    (b"find /tree/a.TXT -exec test x = '{}' '+'", b"", 1),
    (b"find /tree/a.TXT -exec test x = '{}' ';' -o -print", b"/tree/a.TXT\n", 0),
    (b"printf 'yes\\n' | find /tree/a.TXT -ok printf '%s\\n' '{}' ';'", b"printf /tree/a.TXT ? /tree/a.TXT\n", 0),
    (b"sh /find-confirmations",
     b"printf /tree/a.TXT ? \n"
     b"sh /tree/a.TXT ? sh /tree/sub/b.txt ? shared /tree/sub/b.txt\n"
     b"printf /tree/a.TXT ? /tree/a.TXT\n"
     b"printf /tree/a.TXT ? \n"
     b"printf /tree/a.TXT ? /tree/a.TXT\n", 0),
    (b"find -L /tree -path /tree/alias -prune -o -name b.txt -print",
     b"/tree/sub/b.txt\nfind: /tree/sub/back: directory cycle\n", 1),
    (b"find -L /tree -xdev \\( -name sub -o -name alias \\) -prune -o -name mount -print", b"/tree/mount\n", 0),
    (b"find -L /tree -mount \\( -name sub -o -name alias \\) -prune -o -name mount -print", b"", 0),
    (b"find /missing /tree/a.TXT", b"find: /missing: cannot walk\n/tree/a.TXT\n", 1),
    (b"find /tree -name", b"find: -name: invalid expression\n", 1),
    (b"programs-probe --unprivileged-directories",
     b"/locked\npruned:0\n/locked\nfind: /locked: cannot read directory\n"
     b"depth:1\nfind: /locked/child: cannot walk\ninaccessible:1\n", 0),
]
batch_names = [f"batch/{i:02d}-" + "a" * 89 for i in range(56)]
cases.append((b"find /batch -type f -exec printf '%s\\n' '{}' +",
              b"".join(f"/{name}\n".encode() for name in batch_names), 0))
script_parent = "scripts-" + "x" * 72
script_bin = script_parent + "/" + "y" * 80
cases.append((b"sh /find-batch-script", b"".join(f"/{name}\n".encode() for name in batch_names), 0))
component = b"x" * 220
setup = [b"component=" + component, b"mkdir /tmp/deep", b"cd /tmp/deep"]
deep = b"/tmp/deep"
descendants = [deep]
for _ in range(4):
    setup.extend((b'mkdir "$component"', b'cd "$component"'))
    deep += b"/" + component
    descendants.append(deep)
setup.extend((b'mkdir "$component"', b": > after"))
descendants.extend((deep + b"/after", deep + b"/" + component))
assert len(descendants[-1]) > 1024
cases.append((b"sh /find-setup && find /tmp/deep -depth", b"\n".join(reversed(descendants)) + b"\n", 0))
logical = descendants[:-2] + [deep + b"/via", *descendants[-2:]]
cases.append((b"sh /find-links && find -L /tmp/deep -depth", b"\n".join(reversed(logical)) + b"\n", 0))

with TemporaryDirectory() as directory:
    path = Path(directory)
    volume = path / "files.ustar"
    events = path / "events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        add(archive, "bin")
        for name in ("find", "ln", "localedef", "mkdir", "printf", "programs-probe", "sh", "test"):
            add(archive, f"bin/{name}", data=binary.with_name(name).read_bytes())
        add(archive, script_parent)
        add(archive, script_bin)
        add(archive, f"{script_bin}/runner", data=b"/bin/printf '%s\\n' \"$@\"\n")
        add(archive, "find-batch-script", mode=0o644,
            data=f"PATH=/{script_bin}:/bin /bin/find /batch -type f -exec runner '{{}}' +\n".encode())
        add(archive, "find-setup", data=b"\n".join(setup) + b"\n", mode=0o644)
        add(archive, "find-links", data=b"\n".join((*setup, b'ln -s "$component" via', b"")), mode=0o644)
        add(archive, "find-confirmations", mode=0o644, data=r"""
localedef -i /find-response -f UTF-8 /tmp/find-response >/dev/null || exit 98
localedef -i /collation -f UTF-8 /tmp/find-locale >/dev/null || exit 99
export LOCPATH=/tmp LC_CTYPE=C.UTF-8 LC_MESSAGES=find-response LC_COLLATE=find-locale
printf 'да! лишнее\n' | find /tree/a.TXT -ok printf '%s\n' '{}' ';'
printf '\n'
printf 'нет\nда!\nshared\n' | find /tree/a.TXT /tree/sub/b.txt -ok sh -c 'read tail; printf "%s %s\n" "$tail" "$1"' sh '{}' ';'
printf 'Accept\n' | find /tree/a.TXT -ok printf '%s\n' '{}' ';'
printf 'да!\000\n' | find /tree/a.TXT -ok printf '%s\n' '{}' ';'
printf '\n'
printf 'yes\n' | LC_ALL=C find /tree/a.TXT -ok printf '%s\n' '{}' ';'
""".encode())
        add(archive, "find-response", mode=0o644,
            data='LC_MESSAGES\nyesexpr "^(да!|[[=a=]]ccept)$"\nnoexpr "^нет$"\nEND LC_MESSAGES\n'.encode())
        add(archive, "locked", mode=0o700)
        add(archive, "locked/child", data=b"", mode=0o644)
        add(archive, "directories-work", mode=0o644, data=br"""
find /locked -prune -print
printf 'pruned:%s\n' "$?"
find /locked -depth -prune -print
printf 'depth:%s\n' "$?"
find /locked/child -prune -print
printf 'inaccessible:%s\n' "$?"
""")
        add(archive, "etc")
        add(archive, "etc/passwd", data=b"root:x:0:0:root:/:/bin/sh\n", mode=0o644)
        add(archive, "etc/group", data=b"root:x:0:\n", mode=0o644)
        add(archive, "tree")
        add(archive, "tree/a.TXT", data=b"abcd", mode=0o644)
        add(archive, "tree/.hidden", data=b"", mode=0o600, uid=42, gid=77)
        add(archive, "tree/sub")
        add(archive, "tree/sub/b.txt", data=b"x", mode=0o644)
        add(archive, "tree/sub/back", link="..")
        add(archive, "tree/alias", link="sub")
        add(archive, "tree/dangling", link="missing")
        add(archive, "tree/mount", link="/tmp")
        add(archive, "names")
        for name in ("Ж.txt", "é.txt", "ch.txt"):
            add(archive, f"names/{name}", data=b"", mode=0o644)
        add(archive, "collation", data=b'LC_COLLATE\ncollating-element <ch> from "ch"\n'
            b'order_start\n<a>\n<A> <a>\n<c>\n<h>\n<ch>\nUNDEFINED\norder_end\nEND LC_COLLATE\n', mode=0o644)
        add(archive, "batch")
        for name in batch_names:
            add(archive, name, data=b"", mode=0o644)
    for image in (direct, ninep):
        for command, output, status in cases:
            line = command + b"; printf 'status:%s\\n' \"$?\""
            data = line + b"\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in data))
            steps = {
                b"sh /find-batch-script": "400000000",
                b"sh /find-confirmations": "250000000",
            }.get(command, "120000000")
            run = subprocess.run(
                [emulator, "run", image, steps, "--ram-mib", "16", "--rtc-us", "1700000000000000",
                 "--disk-ro", str(volume), "--events", str(events)], capture_output=True,
            )
            expected = b"$ " + line + b"\n" + output + f"status:{status}\n".encode() + b"$ exit\nconsole: stopped\n"
            assert run.returncode == 0 and b"Halted " in run.stderr, (command, run)
            assert run.stdout == expected, (command, expected, run.stdout)

print("find passed traversal, locale patterns, predicates, pruning and command execution in both profiles")
