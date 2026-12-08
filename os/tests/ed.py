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
ED_TEST=guest ed /lines < /shell-escape
printf 'shell-escape:%s\n' "$?"
cat /tmp/piped
printf 'r !cat /large\nw /tmp/captured\nq\n' | ed -s
cmp /large /tmp/captured; printf 'shell-capture:%s\n' "$?"
printf 'w !cat > /tmp/fed\nq\n' | ed -s /large
cmp /large /tmp/fed; printf 'shell-feed:%s\n' "$?"
printf 'w !exit 0\nq\n' | ed -s /large
printf 'shell-broken-pipe:%s\n' "$?"
cp /lines /tmp/launch-target
ed -s /tmp/launch-target < /launch-failure
printf 'shell-launch-failure:%s\n' "$?"
cmp /lines /tmp/launch-target; printf 'shell-launch-preserved:%s\n' "$?"
printf 'a\nchanged\n.\nw !cat > /tmp/changed\nq\n' | ed -s
printf 'shell-unsaved:%s\n' "$?"
ed -s /lines < /split
printf 'substitute-split:%s\n' "$?"
cmp /split-result /tmp/split-saved; printf 'substitute-saved:%s\n' "$?"
ed -s /lines < /split-incomplete
printf 'substitute-incomplete:%s\n' "$?"
ed -s /lines < /split-in-global
printf 'substitute-global-split:%s\n' "$?"
sh /hangup
sh /interrupt
ed -s /lines < /edit
printf 'edit:%s\n' "$?"
cat /tmp/edited
ed -s /lines < /join
printf 'join:%s\n' "$?"
printf 'j\n' | ed -s /lines
printf 'join-last:%s\n' "$?"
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
LC_ALL=C.UTF-8 ed -s /utf8 < /utf8-edit
printf 'utf8:%s\n' "$?"
LC_ALL=ru_RU.CP1251 ed -s /cp1251 < /cp1251-edit
printf 'cp1251:%s\n' "$?"
localedef -i /collation -f UTF-8 /tmp/ed-locale >/dev/null &&
    LOCPATH=/tmp LC_COLLATE=ed-locale ed -s /collated < /collated-edit
printf 'collation:%s\n' "$?"
LC_ALL=C.UTF-8 ed -s /list-utf8 < /list-all
printf 'list-utf8:%s\n' "$?"
LC_ALL=ru_RU.CP1251 ed -s /cp1251 < /list-last
printf 'list-cp1251:%s\n' "$?"
LC_ALL=C LC_CTYPE=ru_RU.CP1251 ed -s /cp1251 < /list-last
printf 'list-C:%s\n' "$?"
"""
fixtures = {
    "checks": script,
    "old": b"remove\nsame\nwrong\nend\n",
    "new": b"same\n.\nright\nend\n.\n",
    "lines": b"alpha\nbeta\ngamma\nbeta\n",
    "join": b"1j\n.=\n1,1j\n.=\n1\nj\n.=\n,p\nQ\n",
    "utf8": "start\nЖ🙂\né🙂\n".encode(),
    "utf8-edit": r"""/^[[:upper:]]/p
g🙂[🙂]🙂p
2s§^\([[:upper:]]\)\(.\)$§\2-\1§p
3s/x*/-/gp
1s§st§s\§t§p
Q
""".encode(),
    "cp1251": b"start\n\xc0\n",
    "cp1251-edit": b"/^[[:upper:]]$/p\nQ\n",
    "collated": b"c\nch\n",
    "collated-edit": b"g/^[[.ch.]]$/p\nQ\n",
    "collation": b'LC_COLLATE\ncollating-element <ch> from "ch"\n'
                 b'order_start\n<c>\n<h>\n<ch>\nUNDEFINED\norder_end\nEND LC_COLLATE\n',
    "list-utf8": "é$\t\n\u0085\n".encode() + ("界" * 36 + "\n").encode(),
    "list-all": b",l\nQ\n",
    "list-last": b"$l\nQ\n",
    "launch-failure": b"E !echo " + b"x" * 6000 + b"\nw\nq\n",
    "large": (b"x" * 511 + b"\n") * 18,
    "shell-escape": br"""!echo %
!!
!echo \%
!read value; echo "$value/$ED_TEST"
stdin
0r !echo first
1,2w !cat > /tmp/piped
E !echo replacement
f
,p
!exit 7
q
""",
    "hangup": br"""mkdir /tmp/here /tmp/home
mkfifo /tmp/hup-commands /tmp/hup-ready
cp /lines /tmp/hup-original
ln -s /tmp/hup-original /tmp/here/ed.hup
hangup() {
    ( cd "$1" && HOME=/tmp/home exec ed -s "${4:-/tmp/hup-original}" ) </tmp/hup-commands >/tmp/hup-ready &
    editor=$!
    exec 3>/tmp/hup-commands 4</tmp/hup-ready
    printf '%s\n' "$2" >&3
    read -r ready <&4
    printf '%s-ready:%s\n' "$3" "$ready"
    kill -HUP "$editor"
    wait "$editor"
    printf '%s-exit:%s\n' "$3" "$?"
    exec 3>&- 4<&-
}
hangup /tmp/here 'a
recover me
.
=' local-hup
cmp /hup-result /tmp/here/ed.hup; printf 'local-hup-saved:%s\n' "$?"
test ! -L /tmp/here/ed.hup; printf 'local-hup-replaced-link:%s\n' "$?"
cmp /lines /tmp/hup-original; printf 'local-hup-original:%s\n' "$?"
hangup /bin 'a
recover me
.
=' home-hup
cmp /hup-result /tmp/home/ed.hup; printf 'home-hup-saved:%s\n' "$?"
mkdir /tmp/same /tmp/clean
cp /lines /tmp/same/ed.hup
hangup /tmp/same 'a
recover again
.
=' same-hup ed.hup
cmp /lines /tmp/same/ed.hup; printf 'same-hup-original:%s\n' "$?"
cmp /hup-second-result /tmp/home/ed.hup; printf 'same-hup-saved:%s\n' "$?"
hangup /tmp/clean '=' clean-hup
test ! -e /tmp/clean/ed.hup; printf 'clean-hup-skipped:%s\n' "$?"
rm /tmp/hup-commands /tmp/hup-ready /tmp/hup-original /tmp/here/ed.hup /tmp/home/ed.hup /tmp/same/ed.hup
""",
    "interrupt": br"""mkfifo /tmp/int-commands /tmp/int-ready
ed -s /lines </tmp/int-commands >/tmp/int-ready &
editor=$!
exec 3>/tmp/int-commands 4</tmp/int-ready
printf '=\n' >&3
read -r signal_output <&4
printf 'int-ready:%s\n' "$signal_output"

kill -QUIT "$editor"
printf '=\n' >&3
read -r signal_output <&4
printf 'quit-ignored:%s\n' "$signal_output"

cat /interrupt-input >&3
kill -INT "$editor"
read -r signal_output <&4
printf 'interrupt-input:%s\n' "$signal_output"
printf '=\n' >&3
read -r signal_output <&4
printf 'interrupt-buffer:%s\n' "$signal_output"

printf 'G/^beta/\n' >&3
read -r signal_output <&4
printf 'interrupt-global-ready:%s\n' "$signal_output"
kill -INT "$editor"
read -r signal_output <&4
printf 'interrupt-global:%s\n' "$signal_output"

printf '!echo shell-ready; read held\n' >&3
read -r signal_output <&4
printf 'interrupt-shell-ready:%s\n' "$signal_output"
kill -INT "$editor"
read -r signal_output <&4
printf 'interrupt-shell:%s\n' "$signal_output"
printf 'w /tmp/int-saved\nq\n' >&3
wait "$editor"
printf 'interrupt-exit:%s\n' "$?"
exec 3>&- 4<&-
cmp /lines /tmp/int-saved; printf 'interrupt-saved:%s\n' "$?"
rm /tmp/int-commands /tmp/int-ready /tmp/int-saved
""",
    # More than a pipe buffer guarantees ed has entered text input mode.
    "interrupt-input": b"a\ndiscard me\n" + b" " * 4096,
    "hup-result": b"alpha\nbeta\ngamma\nbeta\nrecover me\n",
    "hup-second-result": b"alpha\nbeta\ngamma\nbeta\nrecover again\n",
    "split": br"""2ka
2,$s/\(beta\)/left \1\
right &/n
'an
,p
u
'an
,p
1s/alpha/\
/n
2s/^$/%/n
,p
4s/beta/after\\
4p
w /tmp/split-saved
q
""",
    "split-result": b"\n\n\nafter\\\ngamma\nbeta\n",
    "split-incomplete": b"1s/alpha/left\\\n",
    "split-in-global": br"""1s/alpha/split\
replacement/
g/^beta/s/beta/%/
Q
""",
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
22
echo /lines
/lines
!
echo /lines
/lines
!
%
!
stdin/guest
!
6
12
12
/lines
replacement
!
shell-escape:0
first
alpha
shell-capture:0
shell-feed:0
?
shell-broken-pipe:1
ed: cannot execute /bin/sh
?
shell-launch-failure:1
shell-launch-preserved:0
?
shell-unsaved:1
6\tright beta
2\tleft beta
alpha
left beta
right beta
gamma
left beta
right beta
2\tbeta
alpha
beta
gamma
beta
2\t
3\t



beta
gamma
beta
after\\
after\\
substitute-split:0
substitute-saved:0
?
substitute-incomplete:1
?
substitute-global-split:1
local-hup-ready:5
local-hup-exit:1
local-hup-saved:0
local-hup-replaced-link:0
local-hup-original:0
home-hup-ready:5
home-hup-exit:1
home-hup-saved:0
same-hup-ready:5
same-hup-exit:1
same-hup-original:0
same-hup-saved:0
clean-hup-ready:4
clean-hup-exit:1
clean-hup-skipped:0
int-ready:4
quit-ignored:4
interrupt-input:?
interrupt-buffer:4
interrupt-global-ready:beta
interrupt-global:?
interrupt-shell-ready:shell-ready
interrupt-shell:?
interrupt-exit:1
interrupt-saved:0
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
4
4
alpha
1
alphabeta
gamma
beta
join:0
?
join-last:1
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
""" + "Ж🙂\nЖ🙂\né🙂\n🙂-Ж\n-é-🙂-\ns§tart\nutf8:0\n".encode() + (
    b"\xc0\ncp1251:0\nch\ncollation:0\n"
    + ("é\\$\\t$\n\\302\\205$\n" + "界" * 35 + "\\\n界$\n").encode()
    + b"list-utf8:0\n\xc0$\nlist-cp1251:0\n\\300$\nlist-C:0\n$ exit\nconsole: stopped\n"
)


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
        for name in ("sh", "ed", "diff", "cp", "cmp", "cat", "printf", "ln", "echo", "mkfifo", "mkdir", "kill", "rm", "localedef"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name, data in fixtures.items():
            add(archive, name, data)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "900000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout)
        assert result.stdout == expected, (image, result.stdout, expected)

print("POSIX ed passed diff round-trip, global commands, shell I/O, line splitting, signal handling, addressed editing and saves in both profiles")
