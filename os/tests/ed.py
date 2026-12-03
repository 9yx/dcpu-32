"""Run native ed with diff scripts and POSIX file descriptors in both images."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = br"""cp /old /tmp/target
{ diff -e /old /new; printf 'w\nq\n'; } | ed -s /tmp/target
printf 'diff-ed:%s\n' "$?"
cmp /new /tmp/target; printf 'equal:%s\n' "$?"
cp /lines /tmp/linked
ln /tmp/linked /tmp/alias
printf '1c\nupdated\n.\nw\nq\n' | ed -s /tmp/linked
cmp /tmp/linked /tmp/alias; printf 'hard-link:%s\n' "$?"
ed -s /lines < /edit
printf 'edit:%s\n' "$?"
cat /tmp/edited
ed -s /lines < /global
printf 'global:%s\n' "$?"
printf 'g/beta/p\\\n' | ed -s /lines
printf 'incomplete-global:%s\n' "$?"
printf '1d\nq\nw\n' | ed -s /tmp/target
printf 'unsaved:%s\n' "$?"
cmp /new /tmp/target; printf 'preserved:%s\n' "$?"
cp /lines /tmp/empty
printf ',d\nw\nu\nq\n' | ed -s /tmp/empty
printf 'undo-after-write:%s\n' "$?"
printf 'w /tmp/new-empty\nq\n' | ed -s
test -f /tmp/new-empty; printf 'created-empty:%s\n' "$?"
"""
fixtures = {
    "checks": script,
    "old": b"remove\nsame\nwrong\nend\n",
    "new": b"same\n.\nright\nend\n.\n",
    "lines": b"alpha\nbeta\ngamma\nbeta\n",
    "global": br"""g/^beta/a\
added\
.\
-n
,p
u
,p
G/^beta/
s/beta/BETA/
&
,p
u
V/^beta/

s/gamma/GAMMA/
,p
u
g/^beta/1,$s/beta/seen/\
=
,p
u
g/^beta/t$\
=
,p
u
2s/beta/beta1/
$s/beta/beta2/
g/^beta/m$\
.p
,p
v/^beta/p
Q
""",
    "edit": br"""1ka
3m0
'an
g/^beta/d
,p
u
,n
?alpha?p
/beta/p
2s/^\(al\)pha$/\1&/p
1s-[a-z]-x-gp
w /tmp/edited
q
""",
}
expected = b"""$ sh /checks
diff-ed:0
equal:0
hard-link:0
2\talpha
gamma
alpha
1\tgamma
2\talpha
3\tbeta
4\tbeta
alpha
beta
alalpha
xxxxx
edit:0
xxxxx
alalpha
beta
beta
2\tbeta
5\tbeta
alpha
beta
added
gamma
beta
added
alpha
beta
gamma
beta
beta
beta
alpha
BETA
gamma
BETA
alpha
gamma
alpha
beta
GAMMA
beta
4
alpha
seen
gamma
seen
5
6
alpha
beta
gamma
beta
beta
beta
beta1
beta2
alpha
gamma
beta1
beta2
alpha
gamma
global:0
?
incomplete-global:1
?
unsaved:1
preserved:0
?
undo-after-write:1
created-empty:0
$ exit
console: stopped
"""


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "ed.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "ed", "diff", "cp", "cmp", "cat", "printf", "ln"):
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

print("POSIX ed passed diff round-trip, global commands, addressed editing and save checks in both profiles")
