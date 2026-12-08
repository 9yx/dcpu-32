"""Exercise the native shell and utilities on a real DCPU-32 file service."""
import argparse
import hashlib
import io
import os
from pathlib import Path
import pty
import select
from struct import pack
import re
import subprocess
import tarfile
import tempfile
from time import perf_counter


def disk(path, programs, files, *, directories=(), links=(), private=None):
    with tarfile.open(path, "w", format=tarfile.USTAR_FORMAT) as archive:
        for directory in ("bin", "tools", *directories):
            entry = tarfile.TarInfo(directory)
            entry.type = tarfile.DIRTYPE
            entry.mode = 0o755
            archive.addfile(entry)
        for name, data in programs.items():
            add_file(archive, name, data, 0o755)
        for name, data in files.items():
            add_file(archive, name, data, 0o644)
        if private is not None:
            add_file(archive, "private", private, 0o600)
        for name, target in links:
            entry = tarfile.TarInfo(name)
            entry.type = tarfile.SYMTYPE
            entry.linkname = target
            archive.addfile(entry)


def add_file(archive, name, data, mode):
    entry = tarfile.TarInfo(name)
    entry.mode = mode
    entry.size = len(data)
    archive.addfile(entry, io.BytesIO(data))


def run(image, volume, limit, *flags, ram_mib=32):
    return subprocess.run(
        [args.emulator, "run", image, str(limit), "--ram-mib", str(ram_mib), "--disk-ro", volume, *flags],
        capture_output=True,
    )


def expect(result, stdout):
    assert result.returncode == 0, result
    assert result.stdout == stdout + b"console: stopped\n", result
    assert b"Halted " in result.stderr, result


def check_link(shell_images, volume, events, bins):
    programs = {f"bin/{name}": (bins / name).read_bytes() for name in ("link", "unlink", "cat")}
    script = b"""cd /tmp
pwd >saved
link saved alias || exit 3
link saved alias && exit 4
cat missing /tail >>saved && exit 6
cat alias /tail >>saved && exit 7
unlink saved || exit 5
cat alias
"""
    disk(volume, programs, {"checks": script, "tail": b"tail\n"})
    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    for image in shell_images:
        expect(run(image, volume, 45_000_000, "--events", events),
               b"$ . /checks\nlink: alias: file exists\ncat: missing: cannot read input\n"
               b"cat: alias: input is output file\n/tmp\ntail\ntail\n$ exit 0\n")


def check_file_confirmations(shell_images, volume, events, bins):
    programs = {f"bin/{name}": (bins / name).read_bytes()
                for name in ("sh", "test", "cat", "printf", "mkdir", "localedef", "cp", "mv", "rm")}
    script = r"""set -e
cd /tmp
localedef -i /file-confirmation.src -f UTF-8 /tmp/file-confirmation >/dev/null
export LOCPATH=/tmp LC_CTYPE=C.UTF-8 LC_MESSAGES=file-confirmation
printf 'before\n' > destination
printf 'copy\n' > source
printf 'да! лишнее\n' | cp -i source destination
cat destination
printf 'да!\n' | cp -i source destination
cat destination
printf 'move\n' > source
printf 'да!\n' | LC_ALL=C mv -i source destination
test -f source
cat destination
printf 'да!\n' | mv -i source destination
test ! -e source
cat destination
mkdir tree
printf 'present\n' > tree/file
printf 'да!\nнет\n' | rm -Ri tree
cat tree/file
printf 'да!\nда!\nда!\n' | rm -Ri tree
test ! -e tree
printf 'confirmations-ok\n'
""".encode()
    disk(volume, programs, {
        "file-confirmation": script,
        "file-confirmation.src": 'LC_MESSAGES\nyesexpr "^да!$"\nnoexpr "^нет$"\nEND LC_MESSAGES\n'.encode(),
    })
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /file-confirmation\nexit 0\n"))
    expected = (b"$ sh /file-confirmation\ncp: overwrite destination? before\n"
                b"cp: overwrite destination? copy\nmv: overwrite destination? copy\n"
                b"mv: overwrite destination? move\n"
                b"rm: descend into directory tree? rm: remove tree/file? present\n"
                b"rm: descend into directory tree? rm: remove tree/file? rm: remove directory tree? "
                b"confirmations-ok\n$ exit 0\n")
    for image in shell_images:
        expect(run(image, volume, 260_000_000, "--events", events), expected)


def check_redirection_order(shell_images, volume, events, bins):
    programs = {f"bin/{name}": (bins / name).read_bytes() for name in ("sh", "test", "cat", "echo")}
    script = br"""set -e
: >/tmp/first >"$(if test -f /tmp/first; then echo /tmp/second; else echo /tmp/early; fi)"
test -f /tmp/second
test ! -e /tmp/early
cat /data 3>/tmp/external >"$(if test -f /tmp/external; then echo /tmp/output; else echo /tmp/early; fi)"
cat /tmp/output
cat <<BODY >"$(if test -f /tmp/from-here; then echo /tmp/here-output; else echo /tmp/early; fi)"
$(echo here-document; : >/tmp/from-here)
BODY
cat /tmp/here-output
if pwd </missing >"$(echo side-effect >/tmp/ran; echo /tmp/unused)"; then
    exit 3
fi
test ! -e /tmp/ran
if >"$(echo /tmp/status; exit 7)"; then
    exit 4
else
    test "$?" -eq 7
fi
SAVED=kept >"${REDIRECT_PATH:=/tmp/isolated}" >>"$REDIRECT_PATH"
test "$SAVED" = kept
test "${REDIRECT_PATH-unset}" = unset || { echo redirection variable leaked; exit 6; }
test -f /tmp/isolated
SAVED=here <<SCOPE
${HERE_VALUE:=isolated}
SCOPE
test "$SAVED" = here
test "${HERE_VALUE-unset}" = unset
if SAVED=$(echo status; exit 9) >"$(echo /tmp/assignment-status; exit 7)"; then
    exit 5
else
    test "$?" -eq 7
fi
test "$SAVED" = status
set -o pipefail
if SAVED=pipeline >"$(echo /tmp/assignment-pipeline; exit 8)" | :; then
    exit 7
else
    test "$?" -eq 8
fi
test -f /tmp/assignment-pipeline
test "$SAVED" = status
echo redirections-ok
"""
    disk(volume, programs, {"redirection-order": script, "data": b"external data\n"})
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /redirection-order\nexit 0\n"))
    expected = (b"$ sh /redirection-order\nexternal data\nhere-document\nsh: /missing: cannot open input\n"
                b"redirections-ok\n$ exit 0\n")
    for image in shell_images:
        expect(run(image, volume, 120_000_000, "--events", events, ram_mib=32), expected)


def check_noclobber(shell_images, volume, events, bins):
    programs = {f"bin/{name}": (bins / name).read_bytes()
                for name in ("sh", "test", "cat", "echo", "ln", "mkfifo")}
    script = br"""set -e
echo preserved >/tmp/noclobber-target
ln -s /tmp/noclobber-target /tmp/noclobber-link
ln -s /tmp/noclobber-missing /tmp/noclobber-dangling
ln -s /dev/null /tmp/noclobber-null
mkfifo /tmp/noclobber-fifo
set -C
echo created >/tmp/noclobber-new
echo discarded >/tmp/noclobber-null
if pwd 2>/dev/null >/tmp/noclobber-link; then exit 8; fi
if pwd 2>/dev/null >/tmp/noclobber-dangling; then exit 9; fi
test "$(cat /tmp/noclobber-target)" = preserved
test ! -e /tmp/noclobber-missing
cat /tmp/noclobber-fifo >/tmp/noclobber-read &
receiver=$!
echo fifo >/tmp/noclobber-fifo
wait "$receiver"
test "$(cat /tmp/noclobber-read)" = fifo
echo noclobber-ok
"""
    disk(volume, programs, {"noclobber": script})
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /noclobber\nexit 0\n"))
    expected = b"$ sh /noclobber\nnoclobber-ok\n$ exit 0\n"
    for image in shell_images:
        expect(run(image, volume, 120_000_000, "--events", events, ram_mib=32), expected)


def check_alias_continuations(shell_images, volume, events, bins):
    programs = {f"bin/{name}": (bins / name).read_bytes() for name in ("sh", "echo")}
    script = br"""set -e
alias hello='echo expanded'
alias caller='he\
llo'
caller
alias say='echo first '
alias message='second'
alias nested='say me\
ssage'
nested
alias separated='say \
message'
separated
alias quoted="say 'message'"
quoted
self() { echo recursion-stopped; }
alias self='se\
lf'
self
unalias -a
"""
    disk(volume, programs, {"alias-continuations": script})
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /alias-continuations\nexit 0\n"))
    expected = (b"$ sh /alias-continuations\nexpanded\nfirst second\nfirst second\n"
                b"first message\nrecursion-stopped\n$ exit 0\n")
    for image in shell_images:
        expect(run(image, volume, 120_000_000, "--events", events, ram_mib=32), expected)


def check_adjacent_field_splitting(shell_images, volume, events, bins):
    programs = {f"bin/{name}": (bins / name).read_bytes() for name in ("sh", "printf")}
    script = br"""IFS=' :'
V='a '
report() { printf '%s <%s> <%s>\n' "$#" "$1" "$2"; }
report $V`printf :b`
report $V`printf ''`$(printf :b)
alias delegated='report $(printf "a ")\
$(printf :b)'
delegated
report $V\:
report $V":b"
"""
    disk(volume, programs, {"field-splitting": script})
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /field-splitting\nexit 0\n"))
    expected = (b"$ sh /field-splitting\n2 <a> <b>\n2 <a> <b>\n2 <a> <b>\n"
                b"2 <a> <:>\n2 <a> <:b>\n$ exit 0\n")
    for image in shell_images:
        expect(run(image, volume, 190_000_000, "--events", events, ram_mib=32), expected)


def check_shell_lineno(shell_images, volume, events, bins):
    programs = {f"bin/{name}": (bins / name).read_bytes() for name in ("sh", "printf", "cat")}
    script = br"""# Physical line numbers include comments and empty lines.

set -eu
printf 'script=%s\n' "$LINENO"
if :; then
    printf 'branch=%s\n' "${LINENO}"
fi
alias twice='printf "alias-first=%s\n" "$LINENO"
printf "alias-second=%s\n" "$LINENO"'
twice
printf 'continued=%s\n' \
    "$LINENO"
printf 'pipe=%s\n' "$LINENO" |
    cat
printf 'pipeline-child=%s\n' "$(printf %s "$LINENO")" |
    cat
printf 'arithmetic=%s\n' "$((LINENO))"
demo() {
    printf 'function=%s\n' "$LINENO"
}
demo
(
    printf 'subshell=%s\n' "$LINENO"
)
. /lineno-sourced
line=$LINENO
printf 'assignment=%s\n' "$line"
printf 'redirection\n' >"/tmp/line-$LINENO"
cat /tmp/line-28
printf 'capture=%s\n' "$(
    printf %s "$LINENO"
)"
printf 'after=%s\n' "$LINENO"
alias mark='printf "continued-alias=%s\n" "$LINENO"'
ma\
rk; printf 'after-alias=%s\n' "$LINENO"
printf 'pipe-first=%s\n' "$LINENO" |
    { cat; printf 'pipe-peer=%s\n' "$LINENO"; }
cat <<END
document=$LINENO
END
printf 'after-document=%s\n' "$LINENO"
alias wrap='printf "nested-alias=%s\n" "$(printf "%s," "$LINENO"
printf %s "$LINENO")"'
wrap
printf 'backquote=%s\n' "`printf '%s,' "$LINENO"
    printf %s "$LINENO"`"
set >/tmp/lineno-vars
while IFS= read -r variable; do
    case "$variable" in
        LINENO=*) printf '%s\n' "$variable"; break ;;
    esac
done </tmp/lineno-vars
"""
    sourced = br"""# Sourcing starts a new file.
printf 'sourced=%s\n' "$LINENO"
"""
    disk(volume, programs, {"lineno": script, "lineno-sourced": sourced})
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /lineno\nexit 0\n"))
    expected = (b"$ sh /lineno\nscript=4\nbranch=6\nalias-first=10\nalias-second=10\n"
                b"continued=11\npipe=13\npipeline-child=15\narithmetic=17\nfunction=19\n"
                b"subshell=23\nsourced=2\nassignment=26\nredirection\ncapture=31\nafter=33\n"
                b"continued-alias=35\nafter-alias=36\npipe-first=37\npipe-peer=38\n"
                b"document=39\nafter-document=42\nnested-alias=45,45\n"
                b"backquote=46,47\nLINENO='48'\n$ exit 0\n")
    for image in shell_images:
        expect(run(image, volume, 190_000_000, "--events", events, ram_mib=32), expected)


def check_shell_lineno_binding(shell_images, volume, events, bins):
    programs = {f"bin/{name}": (bins / name).read_bytes() for name in ("sh", "printf", "env")}
    script = br"""set -eu
export LINENO
env | while IFS= read -r entry; do
    case "$entry" in LINENO=*) printf 'exported=%s\n' "$entry"; break ;; esac
done
LINENO=temporary command eval 'printf "temporary=%s\n" "$LINENO"'
printf 'restored=%s\n' "$LINENO"
LINENO=41
printf 'assigned=%s:%s\n' "$LINENO" "$((LINENO + 1))"
env | while IFS= read -r entry; do
    case "$entry" in LINENO=*) printf 'manual-export=%s\n' "$entry"; break ;; esac
done
(unset LINENO; printf 'subshell=%s\n' "${LINENO-unset}")
printf 'parent=%s\n' "$LINENO"
unset LINENO
export LINENO
printf 'unset=%s\n' "${LINENO-unset}"
read -r LINENO <<END
72
END
printf 'ordinary=%s\n' "$LINENO"
sh -c 'readonly LINENO
readonly -p
printf "fresh=%s\n" "$LINENO"'
"""
    disk(volume, programs, {"lineno-binding": script})
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /lineno-binding\nexit 0\n"))
    expected = (b"$ sh /lineno-binding\nexported=LINENO=3\ntemporary=temporary\nrestored=7\n"
                b"assigned=41:42\nmanual-export=LINENO=41\nsubshell=unset\nparent=41\n"
                b"unset=unset\nordinary=72\nreadonly LINENO='2'\nfresh=3\n$ exit 0\n")
    for image in shell_images:
        expect(run(image, volume, 190_000_000, "--events", events, ram_mib=32), expected)


def check_cd_logical_permissions(shell_images, volume, events, bins):
    programs = {f"bin/{name}": (bins / name).read_bytes() for name in ("printf", "id")}
    script = br"""set -eu
printf 'uid=%s\n' "$(id -u)"
cd -L /locked/../tools
printf 'logical=%s old=%s\n' "$PWD" "$OLDPWD"
if cd -P /locked/../tools; then exit 7; fi
if cd -L /locked/child/../..; then exit 8; fi
if cd -L /tools/../locked; then exit 9; fi
printf 'kept=%s old=%s\n' "$PWD" "$OLDPWD"
cd -L /link/../bin
printf 'symlink=%s old=%s\n' "$PWD" "$OLDPWD"
CDPATH=/ cd tools
"""
    disk(volume, programs, {"cd-permissions": script}, links=(("link", "/locked"),))
    with tarfile.open(volume, "a", format=tarfile.USTAR_FORMAT) as archive:
        for name, mode in (("locked", 0), ("locked/child", 0o755)):
            directory = tarfile.TarInfo(name)
            directory.type = tarfile.DIRTYPE
            directory.mode = mode
            archive.addfile(directory)
        shell = (bins / "sh").read_bytes()
        entry = tarfile.TarInfo("bin/sh-euid")
        entry.size, entry.mode, entry.uid = len(shell), 0o4755, 1001
        archive.addfile(entry, io.BytesIO(shell))
    commands = b"/bin/sh-euid /cd-permissions\nexit 0\n"
    events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
    expected = (b"$ /bin/sh-euid /cd-permissions\nuid=1001\nlogical=/tools old=/\n"
                b"cd: /locked/../tools: cannot change directory\n"
                b"cd: /locked/child/../..: cannot change directory\n"
                b"cd: /tools/../locked: cannot change directory\n"
                b"kept=/tools old=/\nsymlink=/bin old=/tools\n/tools\n$ exit 0\n")
    for image in shell_images:
        expect(run(image, volume, 140_000_000, "--events", events, ram_mib=32), expected)


def check_newgrp(shell_images, volume, events, bins):
    programs = {f"bin/{name}": (bins / name).read_bytes() for name in ("sh", "id", "printf")}
    programs["bin/check-cwd"] = (bins / "programs-probe").read_bytes()
    default_group = (b"old:x:7:\nextra:x:8:\nusers:x:10:\nstaff:x:30:alice\n"
                     b"30:abJnggxhB/yWI:35:alice\nprivate:*:99:\n")
    account = b"alice:x:1000:10::/home/alice:/bin/sh\n"
    binary = (bins / "newgrp").read_bytes()

    def fixture(group_mode, script, group=default_group):
        disk(volume, programs, {"newgrp-main": script, "etc/passwd": account},
             directories=("etc", "home", "home/alice"))
        with tarfile.open(volume, "a", format=tarfile.USTAR_FORMAT) as archive:
            add_file(archive, "etc/group", group, group_mode)
            add_file(archive, "bin/newgrp", binary, 0o4755)

    command = b"check-cwd --newgrp-user"
    events.write_text("".join(f"0 rx {byte}\n" for byte in command + b"\nexit 0\n"))
    fixture(0o644, br"""
printf '%s\n' 'check-cwd --newgrp-check-uid || exit 9; id -G; pwd; umask; printf "%s\n" "$MARK"; exit 17' |
    MARK=retained newgrp staff
check-cwd --arguments "$?"
printf '%s\n' 'id -G' | newgrp 30
printf '%s\n' 'id -G' | newgrp
printf '%s\n' 'check-cwd --newgrp-check-uid; id -G' | newgrp private
printf '%s\n' 'pwd; printf "login=%s/%s/%s\n" "$HOME" "$USER" "${MARK-unset}"; id -G' |
    MARK=old newgrp -l staff
id -G
""")
    expected = (b"$ " + command + b"\n30 8 7\n/tmp\n0027\nretained\n[17]\n"
                b"35 8 30 7\n10 30 35\nnewgrp: private: not authorized to change group\n7 8 30\n"
                b"/home/alice\nlogin=/home/alice/alice/unset\n30 8 7\n7 8 30\n$ exit 0\n")
    for image in shell_images:
        expect(run(image, volume, 230_000_000, "--events", events, ram_mib=32), expected)

    fixture(0o644, b"""printf '%s\n' 'check-cwd --newgrp-check-uid; id -G' | newgrp 30\n""")
    listed = command + b" listed"
    events.write_text("".join(f"0 rx {byte}\n" for byte in listed + b"\nexit 0\n"))
    expected = b"$ " + listed + b"\n35 7 8 30\n$ exit 0\n"
    for image in shell_images:
        expect(run(image, volume, 115_000_000, "--events", events, ram_mib=32), expected)

    fixture(0o666, b"""printf '%s\n' 'check-cwd --newgrp-check-uid; id -G' | newgrp staff\n""")
    events.write_text("".join(f"0 rx {byte}\n" for byte in command + b"\nexit 0\n"))
    expected = (b"$ " + command + b"\nnewgrp: staff: cannot change group\n7 8 30\n$ exit 0\n")
    for image in shell_images:
        expect(run(image, volume, 115_000_000, "--events", events, ram_mib=32), expected)

    fixture(0o644, br"""printf '%s\n' 'check-cwd --newgrp-check-uid || exit 9; id -G' | newgrp protected
""", default_group + b"protected:abJnggxhB/yWI:80:\n")
    for image in shell_images:
        check_newgrp_password(image, volume, command)


def check_newgrp_password(image, volume, command):
    master, slave = pty.openpty()

    def receive(marker):
        data = bytearray()
        deadline = perf_counter() + 10
        while marker not in data:
            ready, _, _ = select.select([master], [], [], max(0, deadline - perf_counter()))
            assert ready, data
            chunk = os.read(master, 1024)
            assert chunk, data
            data.extend(chunk)
        return data

    try:
        with subprocess.Popen([args.emulator, "run", image, "350000000", "--ram-mib", "32",
                               "--console", "--disk-ro", volume], stdin=slave, stdout=slave,
                              stderr=subprocess.PIPE) as guest:
            try:
                receive(b"$ ")
                attempts = ((b"password", b"80 8 30 7"), (b"wrong", b"7 8 30"),
                            (b"passwordx", b"7 8 30"))
                for password, groups in attempts:
                    os.write(master, command + b"\n")
                    receive(b"Password: ")
                    os.write(master, password + b"\n")
                    result = receive(b"$ ")
                    assert password not in result and b"\r\n" + groups + b"\r\n" in result, result
                os.write(master, command + b"\n")
                receive(b"Password: ")
                os.write(master, b"\x03")
                receive(b"$ ")
                query = br"""printf 'status=%s\n' "$?"; pwd"""
                os.write(master, query + b"\n")
                result = receive(b"$ ")
                assert query + b"\r\nstatus=130\r\n/\r\n" in result, result
                os.write(master, b"exit 0\n")
                assert guest.wait(timeout=5) == 0, guest.stderr.read()
            finally:
                if guest.poll() is None:
                    guest.kill()
                    guest.wait()
    finally:
        os.close(slave)
        os.close(master)


def check_tty(shell_images, volume, events):
    script = b"""
tty || exit 1
tty -- </dev/tty || exit 2
tty </dev/null
test "$?" -eq 1 || exit 3
cat /tty-input | (tty; test "$?" -eq 1 || exit 1; cat) || exit 4
tty operand >/tmp/tty-out 2>/tmp/tty-error
test "$?" -eq 2 && test ! -s /tmp/tty-out && test -s /tmp/tty-error || exit 5
tty 0<&- >/tmp/tty-out 2>/tmp/tty-error
test "$?" -eq 1 && test ! -s /tmp/tty-error || exit 6
cat /tmp/tty-out || exit 6
tty 1>&- 2>/tmp/tty-error
test "$?" -eq 2 && test -s /tmp/tty-error || exit 7
cat /tty-success
"""
    tools = {name: programs[name] for name in ("bin/sh", "bin/cat")}
    tools["bin/tty"] = (args.bins / "tty").read_bytes()
    disk(volume, tools, {
        "tty-main": script, "tty-input": b"pipe data\n", "tty-success": b"tty ok\n",
    })
    commands = b"sh /tty-main\nexit\n"
    events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
    expected = (b"$ sh /tty-main\n/dev/tty\n/dev/tty\nnot a tty\nnot a tty\n"
                b"pipe data\nnot a tty\ntty ok\n$ exit\n")
    for image in shell_images:
        expect(run(image, volume, 45_000_000, "--events", events), expected)
    print("POSIX tty passed with a terminal, redirected stdin, pipe data and descriptor errors")


def check_stty(shell_images, volume, events):
    script = b"""
initial=$(stty -g </dev/tty) || exit 1
test -n "$initial" || exit 2
stty -echo -echoctl -icanon -icrnl -iexten onlcr ixoff min 0 time 3 intr ^X quit undef werase ^K lnext ^Y || exit 3
changed=$(stty -g) || exit 4
test "$initial" != "$changed" || exit 5
stty -a > /tmp/modes || exit 6
cat /tmp/modes
stty rows 31 cols 96 size || exit 7
stty cols 65536 echo > /tmp/out 2> /tmp/error && exit 8
test ! -s /tmp/out && test -s /tmp/error || exit 9
stty echo min 256 > /tmp/out 2> /tmp/error && exit 10
stty echo "$initial" > /tmp/out 2> /tmp/error && exit 11
stty "$initial:00" > /tmp/out 2> /tmp/error && exit 12
test "$(stty -g)" = "$changed" || exit 13
test "$(stty size)" = '31 96' || exit 14
stty -- "$initial" || exit 15
test "$(stty -g)" = "$initial" || exit 16
test "$(stty size)" = '31 96' || exit 17
stty "$changed" || exit 18
test "$(stty -g)" = "$changed" || exit 19
stty sane rows 24 cols 80 || exit 20
test "$(stty -g)" = "$initial" && test "$(stty size)" = '24 80' || exit 21
stty -g </dev/null > /tmp/out 2> /tmp/error && exit 22
test ! -s /tmp/out && test -s /tmp/error || exit 23
stty -g 1>&- 2> /tmp/error && exit 24
test -s /tmp/error || exit 25
stty -iexten werase ^K lnext ^Y || exit 26
extended=$(stty -g) || exit 27
stty -echo -icanon -icrnl || exit 28
stty dcpu32-v1:1:0:f:04:7f:15:00:01:00:03:1a:1c:11:13 || exit 29
test "$(stty -g)" = "$extended" || exit 30
stty iexten -echoctl || exit 31
extended=$(stty -g) || exit 32
stty -iexten werase undef -echo || exit 33
stty dcpu32-v2:1:0:20f:04:7f:15:00:01:00:03:1a:1c:11:13:0b || exit 34
test "$(stty -g)" = "$extended" || exit 35
stty -echo || exit 36
stty dcpu32-v3:1:0:20f:04:7f:15:00:01:00:03:1a:1c:11:13:0b:19 || exit 37
test "$(stty -g)" = "$extended" || exit 38
stty "$initial" || exit 39
test "$(stty speed)" = 38400 || exit 40
stty 115200 ispeed 9600 || exit 41
test "$(stty speed)" = 115200 || exit 42
stty -a > /tmp/baud || exit 43
cat /tmp/baud
speeds=$(stty -g) || exit 44
stty speed 19200 || exit 45
test "$(stty speed)" = 19200 || exit 46
stty "$speeds" || exit 47
test "$(stty -g)" = "$speeds" || exit 48
stty ospeed 12345 > /tmp/out 2> /tmp/error && exit 49
test "$(stty -g)" = "$speeds" || exit 50
stty dcpu32-v4:1:0:60f:04:7f:15:00:01:00:03:1a:1c:11:13:17:16 || exit 51
test "$(stty -g)" = "$speeds" || exit 52
stty "$initial" || exit 53
stty -g
"""
    tools = {name: programs[name] for name in ("bin/sh", "bin/cat")}
    tools["bin/stty"] = (args.bins / "stty").read_bytes()
    disk(volume, tools, {"stty-main": script})
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /stty-main\nexit\n"))
    for image in shell_images:
        result = run(image, volume, 120_000_000, "--events", events)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        for line in (b"rows 24 columns 80", b"min = 0;", b"time = 3;", b"intr = ^X;",
                     b"quit = <undef>;", b"werase = ^K;", b"lnext = ^Y;", b"-iexten", b"-echo", b"-icanon",
                     b"-icrnl", b"-echoctl", b"onlcr", b"ixoff", b"31 96", b"ispeed 9600 baud, ospeed 115200 baud"):
            assert b"\n" + line + b"\n" in result.stdout, result
        assert re.search(rb"\ndcpu32-v5:[0-9a-f:]+\n\$ exit\nconsole: stopped\n\Z", result.stdout), result
    print("POSIX stty passed with saved settings, window size and rejected changes")


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("emulator")
parser.add_argument("image")
parser.add_argument("bins", type=Path)
parser.add_argument("--shell-image")
parser.add_argument("--shell-9p-image")
parser.add_argument("--large", action="store_true")
parser.add_argument("--programs-9p-image", help="9P boot image for the large-file benchmark")
parser.add_argument("--compare-virtio-blk", action="store_true", help="time the same read on PIO and VirtIO block storage")
parser.add_argument("--large-mib", type=int, default=8, help="size of the large read workload (default: 8 MiB)")
args = parser.parse_args()
if args.compare_virtio_blk and not args.large:
    parser.error("--compare-virtio-blk requires --large")
if args.large_mib <= 0:
    parser.error("--large-mib must be positive")
programs = {
    f"bin/{name}": (args.bins / name).read_bytes() for name in ("sh", "cat", "wc")
}
programs["tools/count"] = programs["bin/wc"]

with tempfile.TemporaryDirectory() as directory:
    temp = Path(directory)
    volume = temp / "test.ustar"
    if args.large:
        lines = args.large_mib * 131_072
        payload = b"abcdefg\n" * lines
        verification = b""
        files = {"data": payload, "script": b"wc -l /data\n"}
        if args.compare_virtio_blk:
            # Exercise mixed sector contents, full pages and an unaligned EOF.
            verification = bytes(33 + (i * 73 + i // 257) % 93 for i in range(8195)) + b"\n"
            files.update({"verify": verification, "script": b"cat /verify\nwc -l /data\n"})
        disk(volume, programs, files)
        digest = hashlib.sha256(volume.read_bytes()).hexdigest()
        profiles = [("direct", args.image)]
        if args.programs_9p_image is not None:
            profiles.append(("9P2000.L", args.programs_9p_image))
        print(f"wc -l: {lines} expected LF from {len(payload)} bytes")
        print("wc and dcpu32-user 0.1.0; static no_std Rust; file buffer 4096 bytes; disk sector 512 bytes")
        print(f"ustar sha256 {digest}")
        print(f"wc ELF sha256 {hashlib.sha256(programs['bin/wc']).hexdigest()}")
        transports = [("PIO", [])]
        if args.compare_virtio_blk:
            transports.append(("VirtIO-blk", ["--virtio-blk"]))
        for profile, image in profiles:
            print(f"RAM image sha256 {hashlib.sha256(Path(image).read_bytes()).hexdigest()}")
            for transport, flags in transports:
                before = perf_counter()
                cpu_before = os.times()
                result = run(image, volume, 4_000_000_000, *flags,
                             ram_mib=64 if args.compare_virtio_blk else 32)
                duration = perf_counter() - before
                cpu_after = os.times()
                cpu = (cpu_after.children_user - cpu_before.children_user
                       + cpu_after.children_system - cpu_before.children_system)
                expect(result, verification + f"{lines} /data\nshell status 0\n".encode())
                print(f"{profile}, {transport}: {lines} LF, guest exit 0")
                halted = re.search(rb"Halted steps=\d+ retired=(\d+)", result.stderr)
                retired = int(halted[1])
                print(f"{halted[0].decode()}, {retired / args.large_mib:,.1f} retired/MiB of wc input")
                print(f"whole emulator run: {duration:.3f} s elapsed, {cpu:.3f} s CPU, "
                      f"{len(payload) / (1 << 20) / duration:.3f} MiB/s", flush=True)
    else:
        programs["bin/unlink"] = (args.bins / "unlink").read_bytes()
        programs["bin/touch"] = (args.bins / "touch").read_bytes()
        programs["bin/date"] = (args.bins / "date").read_bytes()
        programs["bin/test"] = programs["bin/["] = (args.bins / "test").read_bytes()
        programs["tools/check-cwd"] = (args.bins / "programs-probe").read_bytes()
        files = {"sample": b"one two\nlast", "empty": b"", "data file": b"abcdefg\n" * 1600,
                 "tools/note": b"hello", "line\nbreak": b"quoted\n",
                 "raw\\\nname": b"raw\n", "join": b"joined\n"}
        cases = [
            ("script", b"""
# The stream exceeds the pipe capacity and traverses two pipes.
cat "data file" | cat | wc -l
count -lw < 'sample'
wc -l /sample /empty
wc -m < /sample
exit $?
""", b"1600\n1 3\n1 /sample\n0 /empty\n1 total\n12\nshell status 0\n", 75_000_000),
            ("command", b"cat /sample|/bin/wc -l\n:|missing\nexit $?",
             b"1\nsh: missing: not found\nshell status 127\n"),
            ("script", b"missing | :\nexit $?\n",
             b"sh: missing: not found\nshell status 0\n"),
            ("script", b"cat 'data file' | :\nexit $?\n",
             b"shell status 0\n"),
            ("command", b"/sample\nexit $?", b"sh: /sample: cannot execute\nshell status 126\n"),
            ("script", b"cat &\ncd /tmp &\nexit 42 &\npwd\nexit $?\n",
             b"/\nshell status 0\n"),
            ("script", b"""
pwd >/tmp/0
pwd >/tmp/37
pwd >/tmp/127
exit 37 &
pwd
: | wait $!
wc -c /tmp/$?
wait 2147483647 $!
wc -c /tmp/$?
wait $!
wc -c /tmp/$?
exit 37 &
wait
wc -c /tmp/$?
wait $!
wc -c /tmp/$?
exit 0
""", b"/\n2 /tmp/127\n2 /tmp/37\n2 /tmp/127\n2 /tmp/0\n2 /tmp/127\nshell status 0\n"),
            ("script", b"""
: || pwd >/tmp/guard && pwd
missing && pwd >/tmp/guard || pwd
set -C; pwd >/tmp/guard; cat /tmp/guard
pwd | wc -c && pwd
sh -c 'exit 148' || pwd
sh -c 'exit 37'; pwd >/tmp/$?; wc -c /tmp/37
cd /tools && pwd >/tmp/and-or & wait $!; pwd; cat /tmp/and-or
sh -c 'exit 9' || sh -c 'exit 37' & wait $!; wc -c /tmp/$?
exit 0; missing
""", b"/\nsh: missing: not found\n/\n/\n2\n/\n/\n2 /tmp/37\n/\n/tools\n2 /tmp/37\nshell status 0\n"),
            ("script", b"pwd | # break\\\n\nwc -c\n"
             b": && # keep reading\n# still reading\npwd\n"
             b": |\\\n| missing\n"
             b"sh -c 'exit 37'\npwd > /tmp/$\\\n?\nwc -c /tmp/37\n"
             b"cat 'line\nbreak' \"line\nbreak\" 'raw\\\nname' \"jo\\\nin\"\n"
             b"sh -c 'pwd &&\npwd'\n",
             b"2\n/\n2 /tmp/37\nquoted\nquoted\nraw\njoined\n/\n/\nshell status 0\n"),
            ("command", b"pwd; : &&\n# still incomplete",
             b"sh: syntax error: unexpected end of input\nshell status 2\n"),
            ("command", b"pwd\\\n", b"/\nshell status 0\n"),
            ("command", b"if test ''; then pwd; elif :; then sh -c 'exit 37'; fi\n"
             b"pwd >/tmp/$?; wc -c /tmp/37",
             b"2 /tmp/37\nshell status 0\n"),
            ("command", b"pwd; if :; then pwd; else cat | ; fi\n",
             b"sh: syntax error\nshell status 2\n"),
            ("command", b"pwd; (pwd; cat | )\n",
             b"sh: syntax error\nshell status 2\n"),
            ("command", b"{ pwd\n",
             b"sh: syntax error: unexpected end of input\nshell status 2\n"),
            ("command", b"{ exit 45; }; pwd\n", b"shell status 45\n"),
            ("command", b"pwd; for item in x; do cat | ; done\n",
             b"sh: syntax error\nshell status 2\n"),
            ("command", b"for item in x; do pwd\n",
             b"sh: syntax error: unexpected end of input\nshell status 2\n"),
            ("command", b"for item in x; do exit 49; done; pwd\n", b"shell status 49\n"),
            ("command", b"pwd; case y in y) pwd;; n) cat | ;; esac\n",
             b"sh: syntax error\nshell status 2\n"),
            ("command", b"case y in y) pwd;;\n",
             b"sh: syntax error: unexpected end of input\nshell status 2\n"),
            ("command", b"case y in y) exit 48;; esac; pwd\n", b"shell status 48\n"),
            ("command", b"pwd; while test ''; do cat | ; done\n",
             b"sh: syntax error\nshell status 2\n"),
            ("command", b"until :; do pwd\n",
             b"sh: syntax error: unexpected end of input\nshell status 2\n"),
            ("command", b"while :; do exit 39; done; pwd\n", b"shell status 39\n"),
            ("command", b"while :; do break 0; exit $?; done\n",
             b"break: 0: expected one positive loop count\nshell status 2\n"),
            ("command", b"if :; then exit 43; fi; pwd\n", b"shell status 43\n"),
            ("command", b"if :; then pwd\n",
             b"sh: syntax error: unexpected end of input\nshell status 2\n"),
            ("command", b"pwd >\n/tmp/invalid",
             b"sh: syntax error\nshell status 2\n"),
            ("command", b"cat | | wc\nwc -l /sample",
             b"sh: syntax error\nshell status 2\n"),
            ("script", b"""
pwd
cd tools
pwd -P
./count -c note
check-cwd --cwd-environment
cd missing/..
pwd
cd / | :
pwd | /bin/wc -l
pwd
cd -
pwd
cd
pwd
cd ../..
pwd
exit $?
""", b"/\n/tools\n/tools\n5 note\nPWD=/tools\nOLDPWD=/\n"
     b"cd: missing/..: cannot change directory\n/tools\n1\n/tools\n"
     b"/\n/\n/tools\n/\nshell status 0\n"),
            ("script", b"""
pwd >/tmp/path
pwd >>/tmp/path
cat </tmp/path
> /tmp/no-command
wc -c /tmp/no-command
wc -c 3</sample <&3
wc -c 3<>/tmp/new <&3
cat <&3
cat /sample >/tmp/pipe | wc -c
wc -c </tmp/pipe
exit $?
""", b"/\n/\n0 /tmp/no-command\n12\n0\nsh: 3: cannot redirect descriptor\n"
     b"0\n12\nshell status 0\n"),
            ("script", b"""
missing >/tmp/combined 2>&1 | wc -l
cat /tmp/combined
missing 2>&1 >/tmp/empty | wc -l
wc -c /tmp/empty
exit $?
""", b"0\nsh: missing: not found\n1\n0 /tmp/empty\nshell status 0\n"),
            ("script", b"""
pwd >/tmp/path
set -C
pwd >/tmp/path
wc -c /tmp/path
cd /tools >|/tmp/path
pwd >|/tmp/path 2>/tmp/errors 1>&9
pwd
cat /tmp/errors
wc -c /tmp/path
pwd 9>/tmp/last 1>&9
pwd >&9
cat /tmp/last
set +o noclobber
pwd >/tmp/path
cat /tmp/path
exit $?
""", b"sh: /tmp/path: cannot open output\n2 /tmp/path\n"
     b"/tools\nsh: 9: cannot redirect descriptor\n0 /tmp/path\n"
     b"sh: 9: cannot redirect descriptor\n/tools\n/tools\nshell status 0\n"),
            ("script", b": >/sample\npwd\n",
             b"sh: /sample: cannot open output\nshell status 1\n"),
            ("command", b"@detached\ncd /tmp\npwd\nexit $?\n",
             b"/tmp\nshell status 0\n"),
            ("script", b"""
cd /tmp
pwd >saved
unlink saved
set -C
pwd >saved
cat saved
unlink saved
unlink saved
exit $?
""", b"/tmp\nunlink: saved: file not found\nshell status 1\n"),
        ]
        def check_case(entry, command, expected, limit=45_000_000):
            disk(volume, programs, files | {entry: command})
            for cache in ([], ["--no-cache"]):
                expect(run(args.image, volume, limit, *cache), expected)

        for case in cases:
            check_case(*case)
        if args.shell_image:
            disk(volume, programs, files)
            events = temp / "uart.events"
            commands = b": >/sample\npwd >/tmp/path\ncat /tmp/path\nwc -l /sample\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expect(run(args.shell_image, volume, 12_000_000, "--events", events),
                   b"$ : >/sample\nsh: /sample: cannot open output\n$ pwd >/tmp/path\n"
                   b"$ cat /tmp/path\n/\n$ wc -l /sample\n1 /sample\n$ exit\n")
        shell_images = [image for image in (args.shell_image, args.shell_9p_image) if image]
        if shell_images:
            check_tty(shell_images, volume, temp / "tty.events")
            check_stty(shell_images, volume, temp / "stty.events")
            check_link(shell_images, volume, temp / "link.events", args.bins)
            check_file_confirmations(shell_images, volume, temp / "confirmations.events", args.bins)
            check_redirection_order(shell_images, volume, temp / "redirections.events", args.bins)
            check_noclobber(shell_images, volume, temp / "noclobber.events", args.bins)
            check_alias_continuations(shell_images, volume, temp / "alias-continuations.events", args.bins)
            check_adjacent_field_splitting(shell_images, volume, temp / "field-splitting.events", args.bins)
            check_shell_lineno(shell_images, volume, temp / "lineno.events", args.bins)
            check_shell_lineno_binding(shell_images, volume, temp / "lineno-binding.events", args.bins)
            check_cd_logical_permissions(shell_images, volume, temp / "cd-permissions.events", args.bins)
            nice_script = b"""
test "$(nice check-cwd --nice-value)" = 10 || exit 1
test "$(nice -n -7 -- check-cwd --nice-value)" = -7 || exit 2
test "$(nice -n999999999999999999999999999 check-cwd --nice-value)" = 19 || exit 3
test "$(nice -n -999999999999999999999999999 check-cwd --nice-value)" = -20 || exit 4
test "$(PATH=/tools /bin/nice -n +3 check-cwd --nice-value)" = 3 || exit 5
observed=$(check-cwd --unprivileged-nice) && test "$observed" = 4 || exit 6
test "$(check-cwd --nice-value)" = 0 || exit 7
VALUE=kept nice sh -c 'test "$VALUE" = kept || exit 38; exit 37'
test "$?" -eq 37 || exit 8
nice missing >/tmp/nice-diagnostics 2>&1
test "$?" -eq 127 || exit 9
nice /not-executable >/tmp/nice-diagnostics 2>&1
test "$?" -eq 126 || exit 10
nice -n 99999999999999999999999999x sh -c 'exit 0' >/tmp/nice-diagnostics 2>&1
test "$?" -eq 2 || exit 11
cat /nice-success
"""
            nice_programs = {
                "bin/nice": (args.bins / "nice").read_bytes(),
                "bin/check-cwd": programs["tools/check-cwd"],
                **{name: programs[name] for name in ("bin/sh", "bin/cat", "bin/test", "tools/check-cwd")},
            }
            disk(volume, nice_programs, {
                "nice-script": nice_script, "nice-success": b"nice ok\n", "not-executable": b"exit 0\n",
            })
            commands = b"sh /nice-script\ncheck-cwd --arguments \"$?\"\nexit\n"
            nice_events = temp / "nice.events"
            nice_events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            for image in shell_images:
                expect(run(image, volume, 130_000_000, "--events", nice_events),
                       b'$ sh /nice-script\nnice ok\n$ check-cwd --arguments "$?"\n[0]\n$ exit\n')
            print("POSIX nice passed with inherited priority, denied changes, PATH and exit status")
            renice_script = b"""
check-cwd --renice-check 2>/tmp/renice-diagnostics || exit 1
renice -p -n 1 999999 2>/tmp/renice-diagnostics
test "$?" -eq 1 || exit 2
renice -u -n 1 no-such-user 2>/tmp/renice-diagnostics
test "$?" -eq 1 || exit 3
renice -n -xyz 1 2>/tmp/renice-diagnostics
test "$?" -eq 2 || exit 4
cat /renice-success
"""
            renice_programs = {
                "bin/renice": (args.bins / "renice").read_bytes(),
                **{name: nice_programs[name] for name in ("bin/sh", "bin/cat", "bin/test", "bin/check-cwd")},
            }
            disk(volume, renice_programs, {
                "renice-script": renice_script, "renice-success": b"renice ok\n",
                "etc/passwd": b"operator:x:1000:1000::/home/operator:/bin/sh\n",
            }, directories=("etc",))
            commands = b"sh /renice-script\ncheck-cwd --arguments \"$?\"\nexit\n"
            renice_events = temp / "renice.events"
            renice_events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            for image in shell_images:
                expect(run(image, volume, 130_000_000, "--events", renice_events),
                       b'$ sh /renice-script\nrenice ok\n$ check-cwd --arguments "$?"\n[0]\n$ exit\n')
            print("POSIX renice passed with per-process increments, groups, users and denied changes")
            id_script = """
id
id alice
id -G alice
id -Gn alice
id -un -- alice
id -g alice
id -G wide
LC_ALL=C.UTF-8 id ирина
LC_ALL=C.UTF-8 id -Gn ирина
LC_ALL=C.UTF-8 id -un ирина
LC_ALL=C id ирина
check-cwd --id-live || exit 1
id unknown 2>/tmp/id-error
test "$?" -eq 1 || exit 2
id -uG 2>/tmp/id-error
test "$?" -eq 2 || exit 3
cat /id-success
""".encode()
            id_programs = {
                "bin/id": (args.bins / "id").read_bytes(),
                **{name: nice_programs[name] for name in ("bin/sh", "bin/cat", "bin/test", "bin/check-cwd")},
            }
            disk(volume, id_programs, {
                "id-main": id_script, "id-success": b"id ok\n",
                "id-live": b"id\nid -u\nid -ur\nid -gn\nid -gr\nid -G\nid -Gn\n",
                "etc/passwd": b"root:x:0:0::/root:/bin/sh\nalice:x:1000:10::/home/alice:/bin/sh\n"
                              b"wide:x:1001:10::/home/wide:/bin/sh\n"
                              + "ирина:x:1002:55::/home/irina:/bin/sh\n".encode(),
                "etc/group": b"root:x:0:\nactive:x:7:\nextra:x:8:\nusers:x:10:alice\n"
                             b"staff:x:30:bob,alice\nother:x:31:not-alice\nduplicate:x:30:alice\n"
                             + "редакторы:x:55:\n".encode() + b"bad\xc3:x:56:" + "ирина\n".encode()
                             + b"".join(f"wide{gid}:x:{gid}:wide\n".encode() for gid in range(40, 51)),
            }, directories=("etc",))
            commands = b"sh /id-main\ncheck-cwd --arguments \"$?\"\nexit\n"
            id_events = temp / "id.events"
            id_events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /id-main\nuid=0(root) gid=0(root)\n"
                        b"uid=1000(alice) gid=10(users) groups=30(staff)\n10 30\nusers staff\nalice\n10\n"
                        b"10 40 41 42 43 44 45 46 47 48 49 50\n"
                        + "uid=1002(ирина) gid=55(редакторы) groups=56\nредакторы 56\nирина\n".encode()
                        + b"uid=1002 gid=55 groups=56\n"
                        b"uid=0(root) gid=0(root) euid=1000(alice) egid=7(active) groups=0(root),7(active),8(extra),999\n"
                        b"1000\n0\nactive\n0\n7 0 8 999\nactive root extra 999\n"
                        b'id ok\n$ check-cwd --arguments "$?"\n[0]\n$ exit\n')
            for image in shell_images:
                expect(run(image, volume, 180_000_000, "--events", id_events, ram_mib=32), expected)
            print("POSIX id passed with real and effective identities, account membership and distinct groups")
            check_newgrp(shell_images, volume, id_events, args.bins)
            print("POSIX newgrp passed with group selection, login environment and permanent UID drop")
            ps_script = b"""
test "$(ps -p "$$" -o comm=)" = sh || exit 1
test "$(ps -p "$$" -o pid=)" = "$$" || exit 2
test "$(ps -A -o comm= | wc -l)" -ge 3 || exit 3
test "$(ps -t tty -p "$$" -o pid= | wc -l)" -ge 3 || exit 4
test "$(ps -p "$$" -o 'comm=Custom Command')" = 'Custom Command
sh' || exit 5
ps -p 999999 -o comm= && exit 6
check-cwd --ps-snapshot || exit 7
test "$(check-cwd --ps-groups 7)" = '7 8 staff active' || exit 8
check-cwd --ps-groups 8 && exit 9
size=$(ps -p "$$" -o vsz=) && test "$size" -gt 0 && test "$((size % 4))" -eq 0 || exit 10
test "$(ps -p "$$" -o args=)" = 'sh /ps-main spaced argument' || exit 11
test "$(ps -p 1 -o args=)" = '[sh]' || exit 12
test "$(ps -fp "$$" -o comm=)" = sh || exit 13
set -- $(TZ=UTC0 ps -fp "$$")
test "$1 $2 $3 $4 $5 $6 $7 $8" = 'UID PID PPID C STIME TTY TIME CMD' || exit 14
shift 8
test "$1 $2 $3" = "root $$ $(ps -p "$$" -o ppid=)" || exit 15
started=$5
shift 7
test "$*" = 'sh /ps-main spaced argument' || exit 16
date -u 010100002024 >/tmp/date-ignored || exit 17
set -- $(TZ=UTC0 ps -fp "$$")
shift 8
test "$5" = "$started" || exit 18
set -- $(TZ=EET-2 ps -fp 1)
shift 8
test "$8" = '[sh]' || exit 19
case "$5" in *+0200) ;; *) exit 19 ;; esac
set -- $(TZ=Asia/Kathmandu ps -fp 1)
shift 8
case "$5" in *+0545) ;; *) exit 30 ;; esac
TZ=UTC0 sh -c 'set -- $(ps -fp "$$"); shift 8
case "$5" in 2024-01-01T00:*+0000) ;; *) exit 20 ;; esac' || exit 20
set -- $(ps -lp 1)
test "$1 $2 $3 $4 $5 $6 $7 $8 $9 ${10} ${11} ${12} ${13} ${14}" = 'F S UID PID PPID C PRI NI ADDR SZ WCHAN TTY TIME CMD' || exit 21
shift 14
test "$1 $2 $3 $4 $5 $7 $8 $9 ${11}" = '0 S 0 1 0 20 0 - child' || exit 22
test "$(( $(ps -p 1 -o vsz=) / 4 ))" -eq "${10}" || exit 23
long_full=$(TZ=UTC0 ps -lfp "$$")
case "$long_full" in *WCHAN*STIME*CMD*"sh /ps-main spaced argument") ;; *) exit 24 ;; esac
test "$(ps -lfp "$$" -o comm=)" = sh || exit 25
set -- $(ps -ln /etc/ps-names -p 1)
shift 14
test "${11}" = waitchild || exit 26
test "$(ps -n/etc/ps-limit -p 1 -o comm=)" = sh || exit 27
for path in /etc/ps-absent /etc/ps-duplicate /etc/ps-control /etc/ps-big; do
    ps -ln "$path" -p 1 >/tmp/ps-names-out 2>/tmp/ps-names-error && exit 28
    test "$?" -eq 1 && test ! -s /tmp/ps-names-out || exit 29
done
cat /ps-success
"""
            ps_programs = {
                "bin/ps": (args.bins / "ps").read_bytes(),
                "bin/date": (args.bins / "date").read_bytes(),
                "bin/wc": programs["bin/wc"],
                **{name: nice_programs[name] for name in ("bin/sh", "bin/cat", "bin/test", "bin/check-cwd")},
            }
            kathmandu = b"TZif" + bytes(16) + pack(">6I", 0, 0, 0, 0, 1, 6)
            kathmandu += pack(">iBB", 20700, 0, 0) + b"+0545\0"
            disk(volume, ps_programs, {
                "ps-main": ps_script, "ps-success": b"ps ok\n",
                "usr/share/zoneinfo/Asia/Kathmandu": kathmandu,
                "etc/passwd": b"root:x:0:0:root:/:/bin/sh\n",
                "etc/group": b"staff:x:7:\nactive:x:8:\n",
                "etc/ps-names": b"# Waiting for a child\nchild\twaitchild # comment\ntimer deadline",
                "etc/ps-limit": b"#" + b" " * 1023,
                "etc/ps-big": b"#" + b" " * 1024,
                "etc/ps-duplicate": b"child waitchild\nchild other\n",
                "etc/ps-control": b"child \x1b[31m\n",
            }, directories=("etc", "usr", "usr/share", "usr/share/zoneinfo", "usr/share/zoneinfo/Asia"))
            commands = b"ARGV_ENV_ONLY=secret sh /ps-main 'spaced argument'\ncheck-cwd --arguments \"$?\"\nexit\n"
            ps_events = temp / "ps.events"
            ps_events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            for image in shell_images:
                expect(run(image, volume, 180_000_000, "--events", ps_events),
                       b"$ ARGV_ENV_ONLY=secret sh /ps-main 'spaced argument'\n"
                       b'ps ok\n$ check-cwd --arguments "$?"\n[0]\n$ exit\n')
            print("POSIX ps passed with selectors, full and long formats, alternate namelists and stable start times")
            getconf_script = b"""
test "$(getconf PATH)" = /bin:/usr/bin || exit 1
test "$(getconf ARG_MAX)" = 5128 || exit 2
test "$(getconf _POSIX_ARG_MAX)" = 4096 || exit 3
test "$(getconf RE_DUP_MAX)" = 255 || exit 26
test "$(getconf POSIX2_LINE_MAX)" = 2048 || exit 4
test "$(getconf NPROCESSORS_ONLN)" = 1 || exit 5
test "$(getconf NAME_MAX /tmp)" = 255 || exit 6
test "$(getconf NAME_MAX /)" = 100 || exit 7
test "$(getconf _POSIX_PRIO_IO /)" = undefined || exit 32
test "$(getconf PRIO_IO /tmp)" = undefined || exit 33
test "$(getconf _POSIX2_SYMLINKS /tmp)" = 1 || exit 8
test "$(getconf LINK_MAX /tmp)" = 18 || exit 21
test "$(getconf SYMLINK_MAX /)" = 100 || exit 22
test "$(getconf FILESIZEBITS /tmp)" = 18 || exit 23
test "$(getconf _POSIX_TIMESTAMP_RESOLUTION /)" = 1000000000 || exit 24
test "$(getconf _POSIX_FSYNC)" = 202405 || exit 25
test "$(getconf _POSIX_SYNCHRONIZED_IO)" = 202405 || exit 34
test "$(getconf SYNCHRONIZED_IO)" = 202405 || exit 35
test "$(getconf SYNC_IO /bin/sh)" = 1 || exit 36
test "$(getconf SYNC_IO /tmp)" = undefined || exit 37
test "$(getconf _POSIX_CLOCK_SELECTION)" = 202405 || exit 38
test "$(getconf _POSIX_TIMERS)" = 202405 || exit 39
test "$(getconf _POSIX_TIMEOUTS)" = 202405 || exit 40
test "$(getconf _POSIX_MAPPED_FILES)" = 202405 || exit 41
test "$(getconf _POSIX_MEMORY_PROTECTION)" = 202405 || exit 42
test "$(getconf _POSIX_REGEXP)" -gt 0 || exit 43
test "$(getconf _POSIX2_LOCALEDEF)" = 202405 || exit 27
test "$(getconf POSIX2_LOCALEDEF)" = 202405 || exit 28
test "$(getconf _POSIX_SPAWN)" = 202405 || exit 29
test "$(getconf _POSIX_MESSAGE_PASSING)" = 202405 || exit 30
test "$(getconf MQ_PRIO_MAX)" = 32 || exit 31
test "$(getconf _POSIX_THREADS)" = undefined || exit 9
test "$(getconf _POSIX_V8_ILP32_OFFBIG)" = undefined || exit 10
test "$(getconf POSIX_V8_ILP32_OFFBIG_CFLAGS)" = undefined || exit 11
test "$(getconf -v DCPU32_ILP32_OFFBIG -- OPEN_MAX)" -ge 20 || exit 12
ulimit -n 9 || exit 13
test "$(getconf OPEN_MAX)" = 9 || exit 14
for name in UNKNOWN_VARIABLE NAME_MAX; do
    getconf "$name" >/tmp/conf-out 2>/tmp/conf-err && exit 15
    test ! -s /tmp/conf-out || exit 16
done
getconf NAME_MAX /missing >/tmp/conf-out 2>/tmp/conf-err && exit 17
test ! -s /tmp/conf-out || exit 18
getconf -v POSIX_V8_ILP32_OFFBIG PATH >/tmp/conf-out 2>/tmp/conf-err && exit 19
test ! -s /tmp/conf-out || exit 20
cat /getconf-success
"""
            getconf_programs = {
                "bin/getconf": (args.bins / "getconf").read_bytes(),
                **{name: nice_programs[name] for name in ("bin/sh", "bin/cat", "bin/test", "bin/check-cwd")},
            }
            disk(volume, getconf_programs, {
                "getconf-main": getconf_script, "getconf-success": b"getconf ok\n",
            })
            events = temp / "getconf.events"
            commands = b"sh /getconf-main\ncheck-cwd --arguments \"$?\"\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            for image in shell_images:
                expect(run(image, volume, 180_000_000, "--events", events),
                       b'$ sh /getconf-main\ngetconf ok\n$ check-cwd --arguments "$?"\n[0]\n$ exit\n')
            print("POSIX getconf passed with runtime numeric, path, string and undefined values")
            limits = b"""
test "$(ulimit)" = unlimited || exit 1
ulimit -f 3 || exit 2
test "$(ulimit -H -f)" = 3 || exit 3
ulimit -S -f 1 || exit 4
ulimit -S -f unlimited 2>/tmp/limit-error && exit 5
ulimit -S -f 8388608 2>/tmp/limit-error && exit 6
ulimit -H -f 0 2>/tmp/limit-error && exit 7
test "$(ulimit -H)" = 3 || exit 8
test "$(ulimit --)" = 1 || exit 9
(ulimit -Sf 2 && sh -c 'test "$(ulimit)" = 2') || exit 10
ulimit -S -f 2 | :
test "$(ulimit)" = 1 || exit 11
ulimit -S -n 12 || exit 12
test "$(ulimit -n)" = 12 || exit 13
test "$(ulimit -H -n)" = 32 || exit 14
ulimit -t 120 || exit 15
test "$(ulimit -v)" = unlimited || exit 21
ulimit -v 65536 || exit 22
test "$(ulimit -H -v)" = 65536 || exit 23
test "$(ulimit -a)" = 'file size (512-byte blocks) (-f) 1
open files (-n) 12
CPU time (seconds) (-t) 120
address space (KiB) (-v) 65536' || exit 16
cat /limit-input >/tmp/limit-output
test "$?" -eq 151 || exit 17
test "$(wc -c </tmp/limit-output)" = 512 || exit 18
test "$(ulimit -t)" = 120 || exit 19
test "$(ulimit -H -t)" = 120 || exit 20
cat /limit-success
"""
            predicates = b"""
test -- && pwd
[ ! = ! ] && pwd
/bin/[ -n x ] && pwd
test -000 -eq +0 && pwd
/bin/test -10000000000000000000000000000 -gt -10000000000000000000000000001 && pwd
test aa '<' ab && pwd
LC_COLLATE=ru_RU.UTF-8 test '\xd1\x91' '<' '\xd0\xb6' && pwd
LC_COLLATE=ru_RU.UTF-8 [ '\xd0\xb6' '>' '\xd1\x91' ] && pwd
LC_COLLATE=ru_RU.UTF-8 /bin/test '\xd1\x91' '<' '\xd0\xb6' && pwd
LC_COLLATE=ru_RU.UTF-8 /bin/[ '\xd0\xb6' '>' '\xd1\x91' ] && pwd
LC_ALL=C LC_COLLATE=ru_RU.UTF-8 test '\xd0\xb6' '<' '\xd1\x91' && pwd
LC_ALL=C LC_COLLATE=ru_RU.UTF-8 /bin/test '\xd0\xb6' '<' '\xd1\x91' && pwd
LC_ALL=ru_RU.CP1251 test '\xe5' '<' '\xb8' && pwd
test -d / && test -h /dangling && test ! -e /dangling && pwd
test -f /sample-link && test /sample -ef /sample-link && pwd
test /sample -nt /missing && test /missing -ot /sample && pwd
test -s /sample && test ! -s /empty && pwd
test -r /sample && test ! -w /sample && test -x /bin/test && pwd
check-cwd --effective-test
test "$?" -eq 1 && pwd
test -t 0 && test ! -t 0 </sample && pwd
/bin/[ -n x
test "$?" -eq 2 && pwd
test invalid -eq 0
test "$?" -eq 2 && pwd
"""
            programs["bin/check-cwd"] = programs["tools/check-cwd"]
            branches = b"""
if test ''; then missing
elif test "$?" -eq 1; then
    if :; then cd /tools; fi
else missing
fi
pwd
if test ''; then missing; fi && pwd
if :; then cat; fi </sample >/tmp/if-out
wc -c /tmp/if-out
if :; then cat /sample; fi | wc -c
cat /sample | if :; then wc -c; fi
if :; then cd /tmp; fi & wait $!
pwd
if if :; then :; fi then if :; then if :; then if :; then cat /sample | wc -c; fi fi fi fi
if :; then if :; then if :; then if :; then pwd; fi & wait $!; fi & wait $!; fi & wait $!; fi
if : & then wait $! && pwd; fi
if :; then if :; then :; fi fi && pwd
"""
            loops = b"""
while test . -ef /; do
    cd /tools
    test ''
done
test "$?" -eq 1 && pwd
until test . -ef /; do cd /; pwd; done
while test ''; do missing; done && pwd
until :; do missing; done && pwd
while test . -ef /; do
    cd /tools
    if :; then continue; fi
    missing
done
pwd
while test . -ef /tools; do
    until test ''; do
        cd /
        continue 2
        missing
    done
    missing
done
pwd
while :; do
    until test ''; do
        if :; then while :; do cat /sample | wc -c; break 999999999999999999; done; fi
        missing
    done
    missing
done
pwd
while break; do missing; done && pwd
while if test . -ef /; then cd /tools; continue; fi; test ''; do missing; done
pwd
while if test . -ef /tools; then cd /; else break; fi; do test ''; done
test "$?" -eq 1 && pwd
while :; do break | cat; break & wait $!; pwd; break; done
while :; do cat; break; done </sample | wc -c
while :; do :; break; done >/tmp/loop & wait $!; wc -c /tmp/loop
"""
            patterns = br"""
case $! in '') pwd;; esac
case abc9 in xx|ab?[[:digit:]]) pwd;; *) missing;; esac
case foobar in f*o*b?r) pwd;; esac
case 'literal*' in literal\*) pwd;; *) missing;; esac
case * in '*') pwd;; esac
case '[' in [) pwd;; esac
case ] in []]) pwd;; esac
case - in [a\-z]) pwd;; esac
case z in [!0-9]) pwd;; esac
case esac in x|esac) pwd;; esac
case esac in (esac) pwd;; esac
case title in
    title) cd /tools; test '' ;&
    not-matching) test "$?" -eq 1 && pwd ;;
    *) missing ;;
esac
pwd
case x in x) test '' ;& y) ;; esac
test "$?" -eq 0 && pwd
case no-match in unmatched) missing;; esac && pwd
case empty in esac && pwd
sh -c 'exit 37'
case $? in 37) pwd; esac
case x in x) cd /; pwd;; esac >/tmp/case-result
cat /tmp/case-result
case x in x) cat /sample;; esac | wc -c
while :; do case y in y) break;; esac; missing; done
case a in a) if :; then while :; do case b in b) cat /sample | wc -c;; esac; break; done; fi esac
"""
            parameters = br"""
test "$0" = /parameters && test "$#" -eq 10 || exit 60
check-cwd --arguments "$1" "$2" "$3" "${010}" "$10"
shift 7
shift 4
test "$?" -eq 1 || exit 61
shift 0
check-cwd --arguments "$#" "$@"
set -- ' a b ' '' tail
check-cwd --arguments pre"$@"post "$*"
check-cwd --arguments $@
set -- "$@"
if :; then shift 3; test "$#" -eq 0 && pwd; fi | cat
check-cwd --arguments "$#" "$1"
set --
check-cwd --arguments "$@" "$*" '' pre"$@"post
set -- 'a*'
case abc in "$1") missing;; $1) pwd;; esac
sh -c -- 'check-cwd --arguments "$0" "$#" "$@"' label red ''
sh -c 'check-cwd --arguments "$0"' ''
sh -s -- 'stdin argument' '' </parameter-stdin
test "$$" -gt 0 && pwd >"/tmp/$$"
if :; then test -s "/tmp/$$" && pwd; fi | cat
set -C new value
check-cwd --arguments "$-" "$@"
"""
            stdin_script = b'check-cwd --arguments "$0" "$#" "$@"\n'
            variables = br"""
U='two words'
A=$U B=$A
check-cwd --arguments "$A" "$B"
check-cwd --environment A U
export A C=$A
check-cwd --environment A C
A=prefix check-cwd --arguments "$A"
A=prefix check-cwd --environment A
check-cwd --environment A
D=special :
D=background : & wait $!
check-cwd --arguments "$D"
check-cwd --environment D
HOME=/
HOME=/tools cd
check-cwd --arguments "$HOME" "$PWD" "$OLDPWD"
check-cwd --environment PWD OLDPWD
cd /
PATH=/tools count -c /sample
test "$PATH" = /bin && pwd
PATH=/tools
count -c /sample
PATH=/bin
M=' a , ,b , '
IFS=' ,'
check-cwd --arguments $M
set -- a b
IFS=,
check-cwd --arguments "$*" "$@"
unset IFS
check-cwd --arguments $C
IFS=''
check-cwd --arguments $C "$*"
unset IFS
unset -v A
check-cwd --environment A
export UNBOUND
UNBOUND=late
export QUOTE="a'b"
export -p >/tmp/replay
unset QUOTE UNBOUND
cat /export-check >>/tmp/replay
sh /tmp/replay
"""
            substring = br"""
FILE=/one/two/file.tar.gz
STAR='*head'
RBRACE='a}b'
PREFIX='pre-*'
ITEM=pre-value
set -- first 'two words'
check-cwd --arguments "${#FILE}" "${FILE#*/}" "${FILE##*/}" "${FILE%.*}" "${FILE%%.*}" "${#2}" "${#UNSET}"
check-cwd --arguments "${STAR#*}" "${STAR#"*"}" "${STAR##*}" "${RBRACE#*\}}" "${ITEM#${PREFIX%?}}"
FIELDS=prefix:a::b
IFS=:
check-cwd --arguments ${FIELDS#*:}
OUT=${FILE##*/}
case $OUT in ${FILE##*/}) check-cwd --arguments "$OUT";; esac
"""
            defaults = br"""
EMPTY=
SET=green
unset U
set -- '' 'two words'
check-cwd --arguments "${U-f}" "${EMPTY-f}" "${EMPTY:-f}" "${SET:-f}" "${1-word}" "${1:-word}"
check-cwd --arguments "${U+other}" "${EMPTY+other}" "${EMPTY:+other}" "${2:+other}"
check-cwd --arguments "${SET:-$(printf '%s' '}')}" "${U:+$((1+2))}" "x${U:-${SET}}y" "${U:-a\}b}"
IFS=' ,'
check-cwd --arguments pre${U:-left , right}post ${U:-"keep,as one"} ${U:-''} "${U:-$@}"
set --
check-cwd --arguments before ${U:-${V:-"$@"}} after
STR='*suffix'
OUT=${STR#${U:-"*"}}
case "$OUT" in suffix) check-cwd --arguments "$OUT";; esac
"""
            pipeline_status = br"""
(exit 4) | :
DEFAULT=$?
! : | :
NEGATED=$?
! (exit 4) | :
NEGATED_DEFAULT=$?
! VALUE=kept
ASSIGNMENT=$?
if ! test ''; then :; else exit 99; fi
! : && exit 99
! test '' || exit 99
set -o pipefail
(:) | :
ALL_OK=$?
! : | :
NEGATED_ALL_OK=$?
(exit 4) | (exit 7) | :
RIGHTMOST=$?
! (exit 4) | :
NEGATED_FAILURE=$?
! test "$(cat /capture-word)" = one | :
NEGATED_EXPANSION=$?
CAPTURE=$( (exit 12) | : )
INHERITED=$?
(exit 6) | set +o pipefail
AT_START=$?
(exit 9) | : &
STARTED=$?
PID=$!
set +o pipefail
wait "$PID"
WAITED=$?
! : &
PID=$!
wait "$PID"
WAITED_NEGATED=$?
! : && exit 99 &
wait "$!"
WAITED_CHAIN=$?
(exit 4) | :
DISABLED=$?
sh -o pipefail -c '(exit 13) | :'
OPTION=$?
check-cwd --arguments "$DEFAULT" "$NEGATED" "$NEGATED_DEFAULT" "$VALUE" "$ASSIGNMENT"
check-cwd --arguments "$ALL_OK" "$NEGATED_ALL_OK" "$RIGHTMOST" "$NEGATED_FAILURE" "$NEGATED_EXPANSION" "$INHERITED" "$AT_START"
check-cwd --arguments "$STARTED" "$WAITED" "$WAITED_NEGATED" "$WAITED_CHAIN" "$DISABLED" "$OPTION"
"""
            dot_main = br"""
cd /tools
set -- first 'two words'
(exit 7)
TAG=kept PATH=/bin:/wrong:/sources/ . profile >/tmp/dot-output </dot-input
SOURCED=$?
check-cwd --arguments "$SOURCED" "$TAG" "$DOT_VALUE" "$1" "$2"
pwd
cat /tmp/dot-output
cat /dot-input
(exit 4)
. /dot-empty
check-cwd --arguments "$?"
(exit 6)
. /dot-return
check-cwd --arguments "$?"
: | . /sources/isolated
CAPTURE=$(. /sources/isolated)
check-cwd --arguments "$DOT_VALUE" "$CAPTURE"
"""
            dot_profile = br"""
check-cwd --arguments "$?" "$0" "$#" "$1" "$TAG"
IFS= read -r VALUE
. /sources/nested
check-cwd --arguments "$?" "$VALUE" "$INNER"
CAPTURED=$(return 31)
check-cwd --arguments "$?" "$CAPTURED"
cd /
set -- 'changed arguments' "$2"
export DOT_VALUE=changed
if :; then { return 17; }; fi
check-cwd --arguments unreachable
"""
            dot_errors = br"""
sh -c 'PATH=/bin:/sources; cd /tools; . no-fallback; pwd'
check-cwd --arguments "$?"
sh -c '. /dot-bad; pwd'
check-cwd --arguments "$?"
sh -c '. /dot-exit; pwd'
check-cwd --arguments "$?"
sh -c '. /dot-depth; pwd'
check-cwd --arguments "$?"
. /dot-level-one
check-cwd --arguments "$?"
"""
            exec_main = br"""
exec 3</exec-payload
cat <&3
exec 3<&-
{ read -r X <&3; } 2>/tmp/closed
check-cwd --arguments "$?"
exec 4>/tmp/exec-output
pwd >&4
exec 4>&-
cat /tmp/exec-output
exec 5<<END
exec document
END
cat <&5
exec 5<&-
(exec check-cwd --arguments subshell)
exec cat /exec-payload | wc -l
sh -c 'cd /tools; LOCAL=hidden; export SENT=passed; OVER=prefix exec check-cwd --exec-state "$$" "two words" "" 3</exec-payload; exit 99'
check-cwd --arguments "$?"
sh -c 'exec -- /tools/exec-text payload; exit 99'
check-cwd --arguments "$?"
sh -c 'exec /exec-payload; exit 99'
check-cwd --arguments "$?"
sh -c 'exec missing-exec; exit 99'
check-cwd --arguments "$?"
"""
            exec_commands = br"""cat /exec-payload
cd /tools
export SENT=passed
LOCAL=hidden
OVER=prefix exec check-cwd --exec-state "$$" 'two words' '' 3</exec-payload
"""
            eval_main = br"""
set -- caller 'tail word'
eval 'check-cwd --arguments "' '' 'spaced"'
PREFIX=kept eval 'STATE=changed;' 'check-cwd --arguments "$PREFIX" "$STATE"'
check-cwd --arguments "$PREFIX" "$STATE"
(exit 13)
eval 'check-cwd --arguments "$?"'
eval 'test ""'
check-cwd --arguments "$?"
(exit 5)
eval
check-cwd --arguments "$?"
(exit 5)
eval '' ''
check-cwd --arguments "$?"
eval 'i\
f :; then
cat <<DOC
$STATE
DOC
fi'
eval 'IFS= read -r INPUT' <<DATA
from stdin
DATA
check-cwd --arguments "$INPUT"
worker() { eval 'set -- temporary; return 23'; exit 99; }
worker called
check-cwd --arguments "$?" "$1" "$2"
for item in skip keep; do
    eval 'test "$item" = skip && continue'
    check-cwd --arguments "$item"
    eval 'break'
    exit 99
done
VALUE=$(eval 'check-cwd --arguments "$STATE"')
check-cwd --arguments "$VALUE"
N=5
STEP='N=$((N - 1)); test "$N" -eq 0 || eval "$STEP" <<DOC
ignored
DOC'
eval "$STEP"
check-cwd --arguments "$?" "$N"
"""
            eval_bad = br"""eval 'pwd
)'
pwd
"""
            eval_depth = br"""STEP='eval "$STEP"'
eval "$STEP"
pwd
"""
            readonly_main = br"""
readonly FIXED='one two' UNSET EMPTY=''
WORDS='left right'
readonly TOKENS=$WORDS SINGLE="a'b"
readonly FIXED
export FIXED UNSET
check-cwd --arguments "$FIXED" "${UNSET-unset}" "$EMPTY" "$TOKENS" "$SINGLE"
check-cwd --environment FIXED UNSET EMPTY
readonly -p -- >/tmp/readonly-list
cat /tmp/readonly-list
sh -c '. /tmp/readonly-list; check-cwd --arguments "$FIXED" "${UNSET-unset}" "$SINGLE"; FIXED=bad; pwd'
check-cwd --arguments "$?"
read -r FIXED <<DATA
input
DATA
check-cwd --arguments "$?" "$FIXED"
(readonly PWD; cd /tools; check-cwd --arguments "$?"; pwd)
(FIXED=bad pwd; pwd)
check-cwd --arguments "$?"
(FIXED=bad /bin/check-cwd --arguments unreachable; pwd)
check-cwd --arguments "$?"
FIXED=bad check-cwd --arguments unreachable | cat
check-cwd --arguments "$FIXED"
CAPTURE=$(FIXED=bad; pwd)
check-cwd --arguments "$?" "$CAPTURE"
(: "$((FIXED=4))"; pwd)
check-cwd --arguments "$?"
(: "${UNSET:=bad}"; pwd)
check-cwd --arguments "$?"
(for FIXED in bad; do pwd; done; pwd)
check-cwd --arguments "$?"
(export FIXED=bad; pwd)
check-cwd --arguments "$?"
(readonly FIXED=bad; pwd)
check-cwd --arguments "$?"
(unset FIXED; pwd)
check-cwd --arguments "$?"
"""
            getopts_main = br"""
check-cwd --arguments "$OPTIND"
report() { check-cwd --arguments "$1" "$OPTION" "$OPTIND" "${OPTARG-unset}"; }
set -- -abvalue -c '' -- -a tail
while getopts ab:c: OPTION; do report "$?"; done
getopts ab:c: OPTION
report "$?"
shift "$((OPTIND - 1))"
check-cwd --arguments "$@"

OPTIND=1
getopts o: OPTION -o -- operand
report "$?"
getopts o: OPTION -o -- operand
report "$?"

set -- -ab
OPTIND=1
getopts ab OPTION
report "$?"
OPTIND=1
getopts ab OPTION
report "$?"
(getopts ab OPTION; report "$?")
CAPTURE=$(getopts ab OPTION; check-cwd --arguments "$OPTION")
check-cwd --arguments "$CAPTURE" "$OPTION" "$OPTIND"
getopts ab OPTION
report "$?"

OPTIND=1
parse() { getopts ab OPTION -ab; }
parse
report "$?"
getopts ab OPTION -ab
report "$?"

OPTIND=1
getopts :ab: OPTION -x -b
report "$?"
getopts :ab: OPTION -x -b
report "$?"
OPTIND=1
getopts ab: OPTION -x -b
report "$?"
getopts ab: OPTION -x -b
report "$?"

OPTIND=1
getopts a OPTION - -a
report "$?"
readonly LOCKED=old
OPTIND=1
getopts a LOCKED -a
check-cwd --arguments "$?" "$OPTIND" "$LOCKED"
(readonly OPTARG=immutable; getopts a OPTION -a; check-cwd --arguments "$?" "$OPTIND" "$OPTARG")
getopts b: OPTION -bactual
report "$?"
check-cwd --environment OPTIND OPTARG
OPTIND=9 sh -c 'check-cwd --arguments "$OPTIND"'
"""
            functions = br"""
set -- caller 'tail word'
STATE=initial
worker() {
    check-cwd --arguments "$0" "$#" "$1" "$2" "$STATE"
    set -- replaced
    STATE=changed
    return 17
    exit 99
}
STATE=assigned worker alpha 'two words'
check-cwd --arguments "$?" "$#" "$1" "$2" "$STATE"
outer ()
if :; then
    inner "$1"
    check-cwd --arguments "$?" "$1"
    return 23
fi
inner() { return "$1"; }
outer 11
check-cwd --arguments "$?"
out() { check-cwd --arguments "$1"; } >"${OUTPUT:?at call}"
OUTPUT=/tmp/fout
test -e "$OUTPUT" && exit 99
out data
cat "$OUTPUT"
show() { cat; } <<'ONE'; cat <<TWO
$STATE
ONE
sibling $STATE
TWO
unset -f out
show
show_inside() {
    cat <<END
hello $1
END
}
show_inside inside
change() { change() { check-cwd --arguments new; }; check-cwd --arguments old; }
hold() { :; }
change
change
hold
pwd() { check-cwd --arguments override; }
pwd
unset -f pwd
pwd
STATE() { check-cwd --arguments "$STATE"; }
unset -v STATE
STATE
unset -f STATE
STATE=parent
subfunc() ( STATE=child; return 29 )
subfunc
check-cwd --arguments "$?" "$STATE"
emit() { check-cwd --arguments "$1"; STATE=child; }
emit piped | cat
CAPTURE=$(emit captured)
check-cwd --arguments "$CAPTURE" "$STATE"
. /function-source
from_source answer
check-cwd --arguments "$?"
recurse() { test "$1" -eq 0 && return; recurse "$(($1 - 1))"; }
recurse 3
check-cwd --arguments "$?"
recurse 4
check-cwd --arguments "$?"
doc_recurse() { test "$1" -eq 0 && return; doc_recurse "$(($1 - 1))"; } <<'UNUSED'
text
UNUSED
doc_recurse 3
check-cwd --arguments "$?"
"""
            heredocs = br"""
VALUE='two words'
cat <<END
$VALUE "$VALUE" \$VALUE
$(cat /capture-word) $((1 + 2))
line\
joined
END
cat <<'END'
$VALUE ${ABSENT:?literal} $(missing) \
END
cat <<-TABS
@TAB@@TAB@tabbed $VALUE
@TAB@TABS
cat <<ONE; cat <<TWO
first
ONE
second
TWO
cat <<LEFT <<RIGHT
ignored
LEFT
right
RIGHT
test '' && cat <<SKIP
${ABSENT:?unreachable}
SKIP
if :; then cat <<'COND'
inside
COND
fi
IFS= read -r LINE <<READ
read value
READ
check-cwd --arguments "$LINE"
cat 3<<THREE <&3 | wc -c
abc
THREE
check-cwd --arguments "$(cat <<INNER
inside substitution
INNER
)"
cat <<$DELIM
$VALUE
$DELIM
VALUE=changed; cat <<DEFERRED
$VALUE
DEFERRED
wc -c <<LONG
@LONG@
LONG
""".replace(b"@TAB@", b"\t").replace(b"@LONG@", b"x" * 900)
            command_substitutions = br"""
LOCAL=parent
PARENT=$$
set -- 'two words'
check-cwd --arguments "$(cat /capture-words)" $(cat /capture-words) "$(cat /empty)"
check-cwd --arguments "`cat /capture-word`" "$(case x in x) cat /capture-word;; esac)"
check-cwd --arguments "$(cd /tools; pwd)" "$(check-cwd --arguments "$LOCAL" "$1")" "$(test "$$" -eq "$PARENT" && cat /capture-word)"
check-cwd --arguments "$(LOCAL=child; check-cwd --arguments "$LOCAL")" "$LOCAL"
check-cwd --arguments "$(check-cwd --arguments "$(cat /capture-word)")"
check-cwd --arguments "`check-cwd --arguments \`cat /capture-word\``"
check-cwd --arguments "$((1 + $(cat /capture-number)))" "$(cat /capture-newlines)"
check-cwd --arguments "${LOCAL:-$(case x in x) missing;; esac)}" "$( )"
check-cwd --arguments $(cat /capture-pattern) "$(cat /capture-pattern)"
DEEP=$(X=$(Y=$(Z=$(pwd); check-cwd --arguments "$?" "$Z"); check-cwd --arguments "$?" "$Y"); check-cwd --arguments "$?" "$X")
check-cwd --arguments "$?" "$DEEP"
A=$(exit 5) B=$(exit 12)
check-cwd --arguments "$?" "$A" "$B"
$(exit 17)
check-cwd --arguments "$?"
: "$(exit 8)"
check-cwd --arguments "$?"
"""
            capture_error = br"""
VALUE=$(cat /capture-long)
check-cwd --arguments unreachable
"""
            arithmetic_cases = br"""
BASE=010
set -- -2
check-cwd --arguments "$((2 + 3 * 4))" "$((0x1f + BASE + $1))" "$((($BASE + 2) << 1))"
check-cwd --arguments "$((total = subtotal = 5))" "$((total *= 4))" "$total" "$subtotal"
check-cwd --arguments "$((1 || (total = 0) / 0))" "$((0 && bad))" "$((0 ? 1 / 0 : (total -= 2)))" "$total"
check-cwd --arguments "$((1 + $((2 * 3)) + ${MISSING:-2}))" "$((0 && ${EXPANDED:=4}))" "$EXPANDED"
check-cwd --arguments "$((-2147483648 >> 31))" "$((~2))" "$((2 *
    (3 + 4)))"
test '' && check-cwd --arguments "$((1 +))"
check-cwd --arguments "${BASE:-$((1 +))}"
( : "$((GROUPED = 6))"; check-cwd --arguments "$GROUPED" )
: "$((PIPEVALUE = 7))" | check-cwd --arguments "$((PIPEVALUE = 8))" "$PIPEVALUE"
: "$((BGVALUE = 9))" & wait "$!"
check-cwd --arguments "${GROUPED-unset}" "${PIPEVALUE-unset}" "${BGVALUE-unset}"
"""
            arithmetic_error = br"""
check-cwd --arguments "$((1 / 0))"
check-cwd --arguments unreachable
"""
            tilde_cases = br"""
HOME='/glob/*/'
check-cwd --arguments ~ ~/leaf '~' "~" \~ x~ ~"" ~"builder" ~builder\/quoted
HOME=/glob/
check-cwd --arguments ~/A* PREFIX=~:~ ~builder/cache ~unknown ~late
PATHS=~:~builder/cache:~unknown:prefix\:~:"~"
export EXPORTED=~:~builder
check-cwd --arguments "$PATHS"
check-cwd --environment EXPORTED
HOME=/space
check-cwd --arguments ${ABSENT:-~} "${ABSENT:-~}" ${ABSENT:-~/sub}
HOME=
check-cwd --arguments before ~ ~/leaf after
unset HOME
check-cwd --arguments ~ ~/leaf
"""
            passwd = (b"ignored:x:2:2::/ignored:/bin/sh\n"
                      b"builder:x:42:42:" + b"comment" * 439 + b":/account space/*/:/bin/sh\n"
                      b"late:x:43:43::/last:/bin/sh")
            parameter_assign = br"""
EMPTY=
SET=kept
check-cwd --arguments "${NEW=left right}" "$NEW" "${EMPTY=ignored}" "${EMPTY:=filled}" "${SET:=$(unsupported)}"
OUT="${OUTER:=before ${INNER:=inside}}"
check-cwd --arguments "$OUT" "$OUTER" "$INNER" "${EMPTY}" "${NULL=}" "${NULL+defined}"
IFS=:
check-cwd --arguments ${PAIR:="p:q"} "$PAIR"
unset IFS
cat <"${INPUT:=/default-data}"
check-cwd --arguments ${FILES:="/default-*"} "$FILES" "$INPUT"
export SHARE
: "${SHARE:=exported}"
check-cwd --environment SHARE
VALUE= NEXT="${VALUE:=child}" check-cwd --environment VALUE NEXT
IFS= EXTRA="${IFS:=:}" read -r ONE TWO </default-data
check-cwd --arguments "${VALUE-unset}" "${NEXT-unset}" "${IFS-unset}" "${EXTRA-unset}" "$ONE" "$TWO"
case "${SUBJECT:=match}" in "${PATTERN:=match}") check-cwd --arguments "$SUBJECT" "$PATTERN";; esac
for item in "${ITEM:=one}" "$ITEM"; do check-cwd --arguments "$item"; done
test '' && : "${SKIP:=unreachable}"
( : "${GROUPED:=group}"; check-cwd --arguments "$GROUPED" )
: "${PIPEVAR:=left}" | check-cwd --arguments "${PIPEVAR:=right}" "$PIPEVAR"
: "${BACK:=child}" & wait "$!"
check-cwd --arguments "${SKIP-unset}" "${GROUPED-unset}" "${PIPEVAR-unset}" "${BACK-unset}"
"""
            parameter_error = br"""
EMPTY=
VALUE=payload
test '' && check-cwd --arguments "${MISSING:?skipped}"
check-cwd --arguments "${EMPTY?unexpected}" "${VALUE:?$(unsupported)}"
check-cwd --arguments "${MISSING:?in pipeline}" | wc -c
: | check-cwd --arguments "${MISSING:?last stage}"
check-cwd --arguments "$?"
check-cwd --arguments "${MISSING:?in background}" &
wait "$!"
check-cwd --arguments "$?"
check-cwd --arguments "${MISSING:?in background list}" && check-cwd --arguments unreachable &
wait "$!"
check-cwd --arguments "$?"
IFS=:
check-cwd --arguments ${MISSING:?value:$VALUE has spaces}
check-cwd --arguments unreachable
"""
            parameter_empty = br"""
EMPTY=
A=${EMPTY:?}
check-cwd --arguments unreachable
"""
            export_check = b'check-cwd --environment QUOTE UNBOUND U\n'
            for_cases = br"""
set -- first '' 'two words'
for item do
    check-cwd --arguments "$item"
    set -- replaced
done
check-cwd --arguments "$#" "$1" "$item"
LIST='a,b,,c'
IFS=,
for item in prefix $LIST "$@" "x y" ''; do
    check-cwd --arguments "$item"
    LIST=mutated
    IFS=
    set -- gone
done
unset IFS
for item in; do missing; done && pwd
for item in $NOT_SET; do missing; done && pwd
test "$item" = '' && pwd
for item in selected; do test ''; done
test "$?" -eq 1 && pwd
export ITEM
for ITEM in exported; do check-cwd --environment ITEM; done
for outer in a b; do
    for inner in x y; do
        check-cwd --arguments "$outer" "$inner"
        continue 2
    done
    missing
done
for outer in outer; do for inner in inner; do break 2; done; missing; done
for item in chosen; do check-cwd --arguments "$item"; done >/tmp/for
cat /tmp/for
for item in x y; do cat /sample; done | wc -c
A=initial
for item in child; do A=$item; done & wait $!
test "$A" = initial && pwd
for a in a; do for b in b; do for c in c; do for d in d; do cat /sample | wc -c; done; done; done; done
for a in a; do for b in b; do for c in c; do for d in d; do pwd; done & wait $!; done; done; done
"""
            groups = br"""
STATE=parent
set -- one two
{ STATE=brace; shift; cd /tools; }
check-cwd --arguments "$STATE" "$1" "$PWD"
(STATE=sub; set -- other; cd /; check-cwd --arguments "$STATE" "$1" "$PWD"; exit 46)
test "$?" -eq 46 && pwd
check-cwd --arguments "$STATE" "$1" "$PWD"
{ pwd; } >/tmp/group
cat /tmp/group
(cat /sample) | { wc -c; }
{ cat /sample; } | (wc -c)
{ STATE=async; } & wait $!
test "$STATE" = brace && pwd
for item in a b; do (break); check-cwd --arguments "$item"; done
for item in first second; do { check-cwd --arguments "$item"; break; }; missing; done
case yes in yes) (pwd);; esac
( { { { cat /sample | wc -c; }; }; } )
"""
            read_cases = br"""
{ read first rest; check-cwd --arguments "$first" "$rest"; cat; } </read-default
{ IFS=' 	,' read first second rest; check-cwd --arguments "$first" "$second" "$rest"; } </read-delimited
{ IFS=, read -r whole; check-cwd --arguments "$whole"; } </read-single
{ IFS=, read -r whole; check-cwd --arguments "$whole"; } </read-trailing
{ IFS=' ,' read -r first last; check-cwd --arguments "$first" "$last"; } </read-trailing-fields
{ IFS=, read -r whole; check-cwd --arguments "$whole"; } </read-delimiter-only
IFS=" "
{ IFS= read -r first second; check-cwd --arguments "$first" "$second"; } </read-default
{ IFS= read first second; check-cwd --arguments "$?" "$first" "$second"; } </read-unsplit-escapes
{ IFS= read first second; check-cwd --arguments "$?" "$first" "$second"; } </read-unsplit-eof
test "$IFS" = " " && pwd
unset IFS
{ read -rd: -- first; check-cwd --arguments "$first"; read -r -d '' second; check-cwd --arguments "$second"; cat; } </read-binary
{ while IFS= read -r item; do check-cwd --arguments "$item"; done; check-cwd --arguments "$item"; } </read-loop
{ read first; check-cwd --arguments "$first"; read -d : first; check-cwd --arguments "$first"; } </read-continued
{ read -d : first; check-cwd --arguments "$first"; read -d : second; check-cwd --arguments "$second"; } </read-custom-continued
sh -s </read-stdin
{ IFS= read -r value; check-cwd --arguments "$?" "${#value}"; read tail; check-cwd --arguments "$tail"; } </read-limit
{ read value; check-cwd --arguments "$?" "$value"; read tail; check-cwd --arguments "$tail"; } </read-trim-long
first=parent
cat /read-single | { IFS= read -r first; check-cwd --arguments "$first"; }
check-cwd --arguments "$first"
{ read bad-name; test "$?" -eq 2 && cat; } </read-single
{ read -r first; check-cwd --arguments "$?" "${#first}"; read -r tail; check-cwd --arguments "$tail"; } </read-long
first=scope command . /read-overlay
check-cwd --arguments "${#first}" "${#added}"
cd /tools
check-cwd --arguments "$PWD" "$OLDPWD"
cd -
"""
            read_data = {
                "read-default": b"  left\\ part  middle  tail \t\\ \t\nfollowing record\n",
                "read-unsplit-escapes": b"left\\ part\\\\tail\\\nnext\n",
                "read-unsplit-eof": b"trailing\\",
                "read-delimited": b" \t, \ta\\,b , , c , \t\n",
                "read-single": b",one,\n",
                "read-trailing": b"one,\n",
                "read-trailing-fields": b"head,  tail ,  \n",
                "read-delimiter-only": b",\n",
                "read-binary": b"left\\:a:b\nc\0tail\n",
                "read-loop": b"  first \\\n\nlast with no newline",
                "read-continued": b"ab\\\ncd\nx\\:y:",
                "read-custom-continued": b"left\\\nline\\:continued:tail:",
                "read-stdin": b'IFS= read -r item\na line of data\ncheck-cwd --arguments "$item"\n',
                "read-limit": b"x" * 2049 + b"\nend\n",
                "read-trim-long": b" " * 4608 + b"value\\  \nend\n",
                "read-long": b"x" * 4097 + b"\nnext\n",
                "read-overlay": b'check-cwd --arguments "$first"\nIFS= read -r added </read-long\n',
            }
            glob_cases = br"""
cd /glob
check-cwd --arguments *.txt ?.[t]xt [[:upper:]].txt
check-cwd --arguments .*.txt missing? '[' br[*
check-cwd --arguments "star*"* star\**
pattern='star\**'
check-cwd --arguments $pattern "$pattern"
pattern='*.txt'
check-cwd --arguments $pattern "$pattern"
check-cwd --arguments /glob/*/sub/file */s*/f?le *//
(
    ulimit -S -n 4
    set -- /glob/[ab]*/s*/f?le
    ulimit -S -n 16
    check-cwd --arguments "$@"
)
check-cwd --arguments broken* [ab]/sub/*
cat <literal*.data | wc -c
cat ?.[t]xt | wc -c
for name in *[ABb].txt 'literal*.data'; do check-cwd --arguments "$name"; done
set -f
check-cwd --arguments *.txt "$-"
set +f
set -o noglob
check-cwd --arguments $pattern
set +o noglob
sh -f -c 'check-cwd --arguments *.txt "$-"'
( { { { check-cwd --arguments *.txt; }; }; } )
"""
            glob_files = {f"glob/{name}": b"x" for name in (
                "b.txt", "a space.txt", "A.txt", ".secret.txt", "star*x", "star*name",
                "br[ok", "literal-1.data", "b/sub/file", "a/sub/file",
            )}
            glob_files["glob/literal*.data"] = b"abc"
            glob_directories = ("glob", "glob/b", "glob/b/sub", "glob/a", "glob/a/sub")
            too_many = b"check-cwd --arguments" + b" *.txt" * 24
            glob_cases += (b": || " + too_many + b"\nsh -c '" + too_many + b"'\n"
                           b'test "$?" -eq 2 && pwd\n')
            touch_ops = b"""
cd /tmp
touch -c missing
test ! -e missing && pwd
touch first second
/tools/check-cwd --file-times first
/tools/check-cwd --file-times second
touch -d "2020-12-31 23:59:59,1234567897Z" reference
TZ=EST5EDT,M3.2.0,M11.1.0 touch -mt202407011200.00 first
touch -ar reference first
/tools/check-cwd --file-times first
touch -d 1970-01-01T00:00:01Z /touch-dangling
/tools/check-cwd --file-times dangling-touch-target
touch -d 1970-01-01T00:00:02Z /touch-link
/tools/check-cwd --file-times reference
touch -- -dash
test -f ./-dash && pwd
cat /sample >preserved
touch preserved
cat preserved
touch -d 1900-02-29T00:00:00Z invalid
test "$?" -eq 1 && test ! -e invalid && pwd
touch /sample succeeded
test "$?" -eq 1 && test -f succeeded && pwd
exit 0
"""
            date_ops = b"""
date -u
TZ=EST5 date '+%F %T %G-W%V-%u %z %Z'
TZ=EST5 date 010100002021
date -u +%T
date -u 031007002024
TZ=EST5EDT,M3.2.0,M11.1.0 date '+%F %T %z %Z'
/tools/check-cwd --unprivileged-date
test "$?" -eq 1 && pwd
date -u +%s
date -u +
date -u 130100002024
test "$?" -eq 1 && pwd
exit 0
"""
            disk(volume, programs, files | {"predicates": predicates, "branches": branches,
                                            "limits": limits, "limit-input": b"x" * 513,
                                            "limit-success": b"ulimit ok\n",
                                            "loops": loops, "patterns": patterns, "parameters": parameters,
                                            "parameter-stdin": stdin_script, "variables": variables, "substring": substring, "defaults": defaults,
                                            "pipeline-status": pipeline_status,
                                            "dot-main": dot_main, "sources/profile": dot_profile,
                                            "dot-errors": dot_errors,
                                            "functions": functions,
                                            "function-source": b"from_source() { check-cwd --arguments \"$1\"; . /dot-level-four; return; }\n",
                                            "sources/nested": b"INNER=inside\nreturn 23\nexit 99\n",
                                            "sources/isolated": b"DOT_VALUE=child\n: \n",
                                            "dot-empty": b"# << comment\n\n",
                                            "dot-return": b"return\nexit 99\n",
                                            "dot-input": b"from stdin\n",
                                            "dot-bad": b"if :\n",
                                            "dot-exit": b"exit 19\n",
                                            "dot-depth": b"{ { { { . /dot-depth; }; }; }; }\n",
                                            "dot-level-one": b". /dot-level-two\n",
                                            "dot-level-two": b". /dot-level-three\n",
                                            "dot-level-three": b". /dot-level-four\n",
                                            "dot-level-four": b"return 24\n",
                                            "tools/no-fallback": b"pwd\n",
                                            "heredocs": heredocs, "missing-here": b"cat <<END\nmissing terminator\n",
                                            "command-substitutions": command_substitutions, "capture-error": capture_error,
                                            "capture-words": b"first word\nsecond\n\n", "capture-word": b"one\n",
                                            "capture-number": b"8\n", "capture-pattern": b"/glob/A*\n",
                                            "capture-newlines": b"x" + b"\n" * 5000, "capture-long": b"x" * 8192,
                                            "arithmetic-cases": arithmetic_cases, "arithmetic-error": arithmetic_error,
                                            "tilde-cases": tilde_cases, "etc/passwd": passwd,
                                            "parameter-assign": parameter_assign, "default-data": b"one:two\n",
                                            "parameter-error": parameter_error, "parameter-empty": parameter_empty,
                                            "export-check": export_check, "for-cases": for_cases,
                                            "groups": groups, "read-cases": read_cases,
                                            "glob-cases": glob_cases, "touch-ops": touch_ops, "date-ops": date_ops} | read_data | glob_files,
                 directories=(*glob_directories, "etc", "sources", "wrong", "wrong/profile"),
                 links=(("sample-link", "sample"), ("dangling", "missing"),
                                                     ("glob/broken-link", "missing"), ("glob/sym", "b"),
                                                     ("touch-link", "/tmp/reference"),
                                                     ("touch-dangling", "/tmp/dangling-touch-target")),
                 private=b"secret")
            events = temp / "uart.events"
            commands = b"sh /limits\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            for image in shell_images:
                expect(run(image, volume, 60_000_000, "--events", events),
                       b"$ sh /limits\nulimit ok\n$ exit\n")
            print("POSIX ulimit passed with soft and hard limits, shell inheritance and file growth")
            commands = b"sh /predicates\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /predicates\n" + b"/\n" * 20 + b"[: invalid expression\n/\n"
                        + b"test: invalid expression\n/\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 45_000_000, "--events", events), expected)
            print("POSIX test and [ passed with native ELF, effective permissions and file predicates")
            commands = b"sh /touch-ops\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /touch-ops\n/tmp\n" + b"1700000000.000123000\n" * 4
                        + b"1609459199.123456789\n1719849600.000000000\n"
                        + b"1.000000000\n1.000000000\n2.000000000\n2.000000000\n"
                        + b"/tmp\none two\nlast"
                        + b"touch: 1900-02-29T00:00:00Z: invalid time or timezone\n/tmp\n"
                        + b"touch: /sample: cannot set times\n/tmp\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 90_000_000, "--rtc-us", "1700000000000123", "--events", events),
                       expected)
            print("POSIX touch passed with RTC, reference and parsed times, symlinks and creation policy")
            commands = b"sh /date-ops\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /date-ops\nFri Jan  1 00:00:00 UTC 2021\n"
                        b"2020-12-31 19:00:00 2020-W53-4 -0500 EST\n"
                        b"Fri Jan  1 00:00:00 EST 2021\n05:00:00\n"
                        b"Sun Mar 10 07:00:00 UTC 2024\n2024-03-10 03:00:00 -0400 EDT\n"
                        b"date: permission denied\n/\n1710054000\n\n"
                        b"date: invalid date or timezone\n/\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 90_000_000, "--rtc-us", "1609459200000000", "--events", events),
                       expected)
            print("POSIX date passed with ISO week, timezone transitions and privileged clock setting")
            commands = b"sh /branches\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /branches\n/tools\n/tools\n12 /tmp/if-out\n12\n12\n/tools\n"
                        b"12\n/tools\n/tools\n/tools\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 55_000_000, "--events", events), expected)
            print("POSIX if passed with skipped branches, nested lists, redirections, pipelines and background jobs")
            commands = b"sh /loops\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /loops\n/tools\n/\n/\n/\n/tools\n/\n12\n/\n/\n/tools\n/\n/\n"
                        b"12\n0 /tmp/loop\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 90_000_000, "--events", events), expected)
            print("POSIX loops passed with body status, nested break and continue, pipeline and background isolation")
            commands = b"sh /patterns\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /patterns\n" + b"/\n" * 11 + b"/tools\n" * 6
                        + b"/\n12\n12\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 90_000_000, "--events", events), expected)
            print("POSIX case passed with quoted patterns, status, fall-through, nesting and pipelines")
            invocation = b"sh /parameters first '' 'two words' four five six seven eight nine ten\n"
            commands = invocation + b"exit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ " + invocation
                        + b"[first]\n[]\n[two words]\n[ten]\n[first0]\n"
                        + b"shift: 4: invalid shift count\n[3]\n[eight]\n[nine]\n[ten]\n"
                        + b"[pre a b ]\n[]\n[tailpost]\n[ a b   tail]\n[a]\n[b]\n[tail]\n"
                        + b"/\n[3]\n[ a b ]\n[]\n[]\n[prepost]\n/\n"
                        + b"[label]\n[2]\n[red]\n[]\n[]\n[sh]\n[2]\n[stdin argument]\n[]\n/\n[C]\n[new]\n[value]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 140_000_000, "--events", events), expected)
            print("POSIX positional parameters passed in script, command string, stdin, exec and subshell")
            commands = b"sh /variables\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /variables\n[two words]\n[two words]\nA=<unset>\nU=<unset>\n"
                        b"A=two words\nC=two words\n[two words]\nA=prefix\nA=two words\n"
                        b"[special]\nD=<unset>\n[/]\n[/tools]\n[/]\nPWD=/tools\nOLDPWD=/\n"
                        b"12 /sample\n/\n12 /sample\n[a]\n[]\n[b]\n[a,b]\n[a]\n[b]\n"
                        b"[two]\n[words]\n[two words]\n[ab]\nA=<unset>\n"
                        b"QUOTE=a'b\nUNBOUND=late\nU=<unset>\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 190_000_000, "--events", events), expected)
            print("POSIX variables passed with assignments, scoped environments, export, unset and IFS")
            commands = b"sh /substring\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /substring\n[20]\n[one/two/file.tar.gz]\n[file.tar.gz]\n"
                        b"[/one/two/file.tar]\n[/one/two/file]\n[9]\n[0]\n"
                        b"[*head]\n[head]\n[]\n[b]\n[value]\n[a]\n[]\n[b]\n[file.tar.gz]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 80_000_000, "--events", events), expected)
            print("POSIX substring expansions passed with byte length, quoting, nested patterns and IFS")
            commands = b"sh /defaults\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /defaults\n[f]\n[]\n[f]\n[green]\n[]\n[word]\n"
                        b"[]\n[other]\n[]\n[other]\n[green]\n[]\n[xgreeny]\n[a}b]\n"
                        b"[preleft]\n[rightpost]\n[keep,as one]\n[]\n[]\n[two words]\n"
                        b"[before]\n[after]\n[suffix]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 95_000_000, "--events", events), expected)
            print("POSIX default and alternative expansions passed with lazy operands, quotes, IFS and positional fields")
            commands = (b"sh /pipeline-status\nset -o pipefail\n"
                        b"(exit 8) | :\ncheck-cwd --arguments \"$?\"\n"
                        b"! (exit 9) | :\ncheck-cwd --arguments \"$?\"\nexit\n")
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /pipeline-status\n[0]\n[1]\n[1]\n[kept]\n[1]\n"
                        b"[0]\n[1]\n[7]\n[0]\n[1]\n[12]\n[6]\n[0]\n[9]\n[1]\n[1]\n[0]\n[13]\n"
                        b"$ set -o pipefail\n$ (exit 8) | :\n$ check-cwd --arguments \"$?\"\n[8]\n"
                        b"$ ! (exit 9) | :\n$ check-cwd --arguments \"$?\"\n[0]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 160_000_000, "--events", events), expected)
            print("POSIX pipeline status passed with negation, pipefail, wait and subshell inheritance")
            commands = (b"sh /dot-main\nsh /dot-errors\n"
                        b". -- /dot-bad\ncheck-cwd --arguments \"$?\"\n"
                        b". /not-there\ncheck-cwd --arguments \"$?\"\nexit\n")
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /dot-main\n[17]\n[kept]\n[changed]\n[changed arguments]\n[two words]\n/\n"
                        b"[7]\n[/dot-main]\n[2]\n[first]\n[kept]\n[23]\n[from stdin]\n[inside]\n"
                        b"[31]\n[]\n"
                        b"from stdin\n[0]\n[6]\n[changed]\n[]\n"
                        b"$ sh /dot-errors\n.: no-fallback: cannot open source file\n[1]\n"
                        b"sh: syntax error: unexpected end of input\n[2]\n[19]\n"
                        b".: /dot-depth: source nesting limit exceeded\n[2]\n[24]\n"
                        b"$ . -- /dot-bad\nsh: syntax error: unexpected end of input\n"
                        b"$ check-cwd --arguments \"$?\"\n[2]\n"
                        b"$ . /not-there\n.: /not-there: cannot open source file\n"
                        b"$ check-cwd --arguments \"$?\"\n[1]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 130_000_000, "--events", events), expected)
            print("POSIX dot and return passed with PATH search, shared state, redirections and nested sources")
            commands = (b"sh /functions\nsh -c 'return() { :; }; pwd'\n"
                        b"check-cwd --arguments \"$?\"\nexit\n")
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /functions\n[/functions]\n[2]\n[alpha]\n[two words]\n[assigned]\n"
                        b"[17]\n[2]\n[caller]\n[tail word]\n[changed]\n[11]\n[11]\n[23]\n"
                        b"[data]\nsibling changed\n$STATE\nhello inside\n[old]\n[new]\n[override]\n/\n[]\n"
                        b"[29]\n[parent]\n[piped]\n[[captured]]\n[parent]\n[answer]\n[24]\n[0]\n"
                        b"sh: recurse: function nesting limit exceeded\n[2]\n[0]\n"
                        b"$ sh -c 'return() { :; }; pwd'\nsh: return: special built-in cannot be redefined\n"
                        b"$ check-cwd --arguments \"$?\"\n[2]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 180_000_000, "--events", events), expected)
            print("POSIX shell functions passed with positionals, deferred redirections, return and subshells")
            exec_volume = temp / "exec.ustar"
            exec_programs = {name: programs[name] for name in ("bin/sh", "bin/cat", "bin/wc", "bin/check-cwd")}
            exec_programs["tools/exec-text"] = b'check-cwd --arguments "$1"\nexit 28\n'
            disk(exec_volume, exec_programs, {"exec-main": exec_main, "exec-commands": exec_commands,
                                              "exec-payload": b"guest input\n"})
            commands = (b"sh /exec-main\nexec missing-exec 3</exec-payload\ncat <&3\n"
                        b"exec 4>/tmp/partial 5</missing\npwd >&4\nexec 4>&-\ncat /tmp/partial\n"
                        b"exec </exec-commands\n")
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /exec-main\nguest input\n[1]\n/\nexec document\n[subshell]\n1\n"
                        b"exec state preserved\n[31]\n[payload]\n[28]\n"
                        b"sh: /exec-payload: cannot execute\n[126]\nsh: missing-exec: not found\n[127]\n"
                        b"$ exec missing-exec 3</exec-payload\nsh: missing-exec: not found\n"
                        b"$ cat <&3\nguest input\n$ exec 4>/tmp/partial 5</missing\nsh: /missing: cannot open input\n"
                        b"$ pwd >&4\n$ exec 4>&-\n$ cat /tmp/partial\n/\n"
                        b"$ exec </exec-commands\n$ guest input\n$ $ $ $ exec state preserved\n")
            for image in shell_images:
                expect(run(image, exec_volume, 155_000_000, "--events", events), expected)
            print("POSIX exec passed with replacement PID, environment, descriptor lifetime and interactive failure")
            eval_volume = temp / "eval.ustar"
            eval_programs = {name: programs[name] for name in ("bin/sh", "bin/cat", "bin/check-cwd")}
            disk(eval_volume, eval_programs, {"eval-main": eval_main, "eval-bad": eval_bad,
                                              "eval-depth": eval_depth})
            commands = (b"sh /eval-main\nsh /eval-bad\ncheck-cwd --arguments \"$?\"\n"
                        b"sh /eval-depth\ncheck-cwd --arguments \"$?\"\n"
                        b"STATE=clean\neval 'STATE=bad; )' || check-cwd --arguments \"$?\" \"$STATE\"\nexit\n")
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /eval-main\n[  spaced]\n[kept]\n[changed]\n[kept]\n[changed]\n[13]\n"
                        b"[1]\n[0]\n[0]\nchanged\n[from stdin]\n[23]\n[caller]\n[tail word]\n[keep]\n[[changed]]\n[0]\n[0]\n"
                        b"$ sh /eval-bad\nsh: syntax error\n$ check-cwd --arguments \"$?\"\n[2]\n"
                        b"$ sh /eval-depth\nsh: command exceeds shell limits\n$ check-cwd --arguments \"$?\"\n[2]\n"
                        b"$ STATE=clean\n$ eval 'STATE=bad; )' || check-cwd --arguments \"$?\" \"$STATE\"\n"
                        b"sh: syntax error\n[2]\n[clean]\n$ exit\n")
            for image in shell_images:
                expect(run(image, eval_volume, 155_000_000, "--events", events), expected)
            print("POSIX eval passed with preflight syntax, continuations, control flow and recursion limits")
            readonly_volume = temp / "readonly.ustar"
            readonly_programs = {name: programs[name] for name in ("bin/sh", "bin/cat", "bin/check-cwd")}
            disk(readonly_volume, readonly_programs, {"readonly-main": readonly_main})
            commands = (b"sh /readonly-main\nreadonly TOP=kept\neval 'TOP=bad; pwd'\n"
                        b"check-cwd --arguments \"$?\" \"$TOP\"\nexit\n")
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /readonly-main\n[one two]\n[unset]\n[]\n[left right]\n[a'b]\n"
                        b"FIXED=one two\nUNSET=<unset>\nEMPTY=<unset>\n"
                        b"readonly FIXED='one two'\nreadonly UNSET\nreadonly EMPTY=''\n"
                        b"readonly TOKENS='left right'\nreadonly SINGLE='a'\\''b'\n"
                        b"[one two]\n[unset]\n[a'b]\nsh: readonly variable\n[2]\n"
                        b"read: FIXED: readonly variable\n[2]\n[one two]\n"
                        b"cd: PWD: readonly variable\n[1]\n/\n"
                        b"sh: readonly variable\n[2]\nsh: readonly variable\n[2]\n"
                        b"sh: readonly variable\n[one two]\nsh: readonly variable\n[2]\n[]\n"
                        b"sh: readonly variable\n[2]\nsh: readonly variable\n[2]\nsh: readonly variable\n[2]\n"
                        b"export: FIXED: readonly variable\n[1]\nreadonly: FIXED: readonly variable\n[1]\n"
                        b"unset: FIXED: readonly variable\n[1]\n$ readonly TOP=kept\n$ eval 'TOP=bad; pwd'\n"
                        b"sh: readonly variable\n$ check-cwd --arguments \"$?\" \"$TOP\"\n[2]\n[kept]\n$ exit\n")
            for image in shell_images:
                expect(run(image, readonly_volume, 155_000_000, "--events", events), expected)
            print("POSIX readonly passed with declaration replay, protected writes and execution scope")
            getopts_volume = temp / "getopts.ustar"
            getopts_programs = {name: programs[name] for name in ("bin/sh", "bin/check-cwd")}
            disk(getopts_volume, getopts_programs, {"getopts-main": getopts_main})
            commands = b"sh /getopts-main\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /getopts-main\n[1]\n"
                        b"[0]\n[a]\n[1]\n[unset]\n[0]\n[b]\n[2]\n[value]\n[0]\n[c]\n[4]\n[]\n"
                        b"[1]\n[?]\n[5]\n[unset]\n[-a]\n[tail]\n"
                        b"[0]\n[o]\n[3]\n[--]\n[1]\n[?]\n[3]\n[unset]\n"
                        b"[0]\n[a]\n[1]\n[unset]\n[0]\n[a]\n[1]\n[unset]\n"
                        b"[0]\n[b]\n[2]\n[unset]\n[[b]]\n[a]\n[1]\n[0]\n[b]\n[2]\n[unset]\n"
                        b"[0]\n[a]\n[1]\n[unset]\n[0]\n[b]\n[2]\n[unset]\n"
                        b"[0]\n[?]\n[2]\n[x]\n[0]\n[:]\n[3]\n[b]\n"
                        b"/getopts-main: x: illegal option\n[0]\n[?]\n[2]\n[unset]\n"
                        b"/getopts-main: b: option requires an argument\n[0]\n[?]\n[3]\n[unset]\n"
                        b"[1]\n[?]\n[1]\n[unset]\ngetopts: LOCKED: readonly variable\n[2]\n[1]\n[old]\n"
                        b"getopts: OPTARG: readonly variable\n[2]\n[1]\n[immutable]\n"
                        b"[0]\n[b]\n[2]\n[actual]\nOPTIND=<unset>\nOPTARG=<unset>\n[1]\n$ exit\n")
            for image in shell_images:
                expect(run(image, getopts_volume, 155_000_000, "--events", events), expected)
            print("POSIX getopts passed with clusters, reset, diagnostics, readonly and subshell scope")
            umask_main = br"""
umask 027
umask
umask -S
saved=$(umask -S)
umask a=rx,ug+w
umask
umask "$saved"
(umask 077; umask)
sh -c umask
umask
touch /tmp/masked
check-cwd --file-mode /tmp/masked
umask a+r,g+q
check-cwd --arguments "$?"
umask
umask -- -w
umask -S
umask -S 000
touch /tmp/unmasked
check-cwd --file-mode /tmp/unmasked
"""
            umask_volume = temp / "umask.ustar"
            umask_programs = {name: programs[name] for name in ("bin/sh", "bin/touch", "bin/check-cwd")}
            disk(umask_volume, umask_programs, {"umask-main": umask_main})
            commands = b"sh /umask-main\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /umask-main\n0027\nu=rwx,g=rx,o=\n0002\n0077\n0027\n0027\n640\n"
                        b"umask: a+r,g+q: invalid mask\n[2]\n0027\nu=rx,g=rx,o=\n666\n$ exit\n")
            for image in shell_images:
                expect(run(image, umask_volume, 155_000_000, "--events", events), expected)
            print("POSIX umask passed with operand round-trip, subshell scope, inheritance and file creation")
            chmod_main = br"""
check-cwd --chmod-fixture
chmod g=u,o=g-w /tmp/tree/nested/plain
check-cwd --file-mode /tmp/tree/nested/plain
umask 027
chmod +x /tmp/tree/nested/plain
check-cwd --file-mode /tmp/tree/nested/plain
chmod -- -w /tmp/tree/nested/plain
check-cwd --file-mode /tmp/tree/nested/plain
chmod a-x /tmp/tree/nested/plain
chmod -R a+X /tmp/tree
check-cwd --file-mode /tmp/tree/nested
check-cwd --file-mode /tmp/tree/nested/plain
chmod -R g+r /tmp/tree
check-cwd --file-mode /tmp/outside
chmod 0640 /tmp/tree/external
check-cwd --file-mode /tmp/outside
check-cwd --unprivileged-chmod
check-cwd --arguments "$?"
check-cwd --file-mode /tmp/tree/nested
check-cwd --file-mode /tmp/tree/nested/plain
chmod 0604 /tmp/missing /tmp/outside
check-cwd --arguments "$?"
chmod u+x,g+q /tmp/outside
check-cwd --arguments "$?"
check-cwd --file-mode /tmp/outside
"""
            chmod_volume = temp / "chmod.ustar"
            chmod_programs = {name: programs[name] for name in ("bin/sh", "bin/check-cwd")}
            chmod_programs["bin/chmod"] = (args.bins / "chmod").read_bytes()
            disk(chmod_volume, chmod_programs, {"chmod-main": chmod_main})
            commands = b"sh /chmod-main\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /chmod-main\n664\n774\n574\n711\n464\n600\n640\n[0]\n000\n000\n"
                        b"chmod: /tmp/missing: cannot change mode or traverse directory\n[1]\n"
                        b"chmod: u+x,g+q: invalid mode\n[2]\n604\n$ exit\n")
            for image in shell_images:
                expect(run(image, chmod_volume, 155_000_000, "--events", events), expected)
            print("POSIX chmod passed with symbolic modes, umask, recursive links and unprivileged post-order traversal")
            directories_main = br"""
check-cwd --unprivileged-directories
cd /tmp
mkdir -p mount-boundary/leaf after-boundary/leaf
rmdir -p /tmp/mount-boundary/leaf after-boundary/leaf
check-cwd --arguments "$?"
test -d /tmp && test ! -e mount-boundary && test ! -e after-boundary && pwd
rmdir /bin
check-cwd --arguments "$?"
"""
            directories_work = br"""
umask 777
mkdir -pm u=rx,g=x,o= clean//deep///
check-cwd --file-mode clean
check-cwd --file-mode clean/deep
mkdir -p -m 000 clean/deep
check-cwd --file-mode clean/deep
rmdir -p clean//deep///
check-cwd --arguments "$?"
mkdir -m 0750 numeric
mkdir -m -w symbolic
mkdir -m a-w explicit
check-cwd --file-mode numeric
check-cwd --file-mode symbolic
check-cwd --file-mode explicit
mkdir -- -dash
rmdir -- -dash
check-cwd --arguments "$?"
mkdir -p blocked/remove
touch blocked/keep
mkdir -p link
check-cwd --arguments "$?"
rmdir link/
check-cwd --arguments "$?"
mkdir -p blocked/keep/sub good/last
check-cwd --arguments "$?"
check-cwd --file-mode good/last
rmdir -p blocked/remove good/last
check-cwd --arguments "$?"
rmdir blocked/remove good
check-cwd --arguments "$?"
check-cwd --file-mode blocked/keep
umask
umask 027
mkdir -m g+w plus
mkdir -m a-w minus
mkdir -m a=rwx assigned
mkdir -m =rwx masked
mkdir -p -m g+w parent/leaf
check-cwd --file-mode plus
check-cwd --file-mode minus
check-cwd --file-mode assigned
check-cwd --file-mode masked
check-cwd --file-mode parent
check-cwd --file-mode parent/leaf
umask
mkdir link/child
rmdir -p link/child
check-cwd --arguments "$?"
test -L link && test ! -e blocked/child && pwd
mkdir -m 000 no-search
rmdir no-search/missing
check-cwd --arguments "$?"
"""
            directories_volume = temp / "directories.ustar"
            directory_programs = {name: programs[name] for name in ("bin/sh", "bin/touch", "bin/check-cwd")}
            for name in ("mkdir", "rmdir"):
                directory_programs[f"bin/{name}"] = (args.bins / name).read_bytes()
            disk(directories_volume, directory_programs, {
                "directories-main": directories_main, "directories-work": directories_work,
            })
            commands = b"sh /directories-main\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /directories-main\n300\n510\n510\n[0]\n750\n777\n555\n[0]\n[0]\n"
                        b"rmdir: link/: path component is not a directory\n[1]\n"
                        b"mkdir: blocked/keep/sub: path component is not a directory\n[1]\n000\n"
                        b"rmdir: blocked: directory not empty\n[1]\n"
                        b"rmdir: blocked/remove: directory does not exist\n"
                        b"rmdir: good: directory does not exist\n[1]\n000\n0777\n"
                        b"777\n555\n777\n750\n750\n777\n0027\n"
                        b"rmdir: link: path component is not a directory\n[1]\n/tmp/dirs\n"
                        b"rmdir: no-search/missing: permission denied\n[1]\n"
                        b"rmdir: /tmp: directory is busy\n[1]\n/tmp\n"
                        b"rmdir: /bin: read-only file system\n[1]\n$ exit\n")
            for image in shell_images:
                expect(run(image, directories_volume, 350_000_000, "--events", events), expected)
            print("POSIX mkdir and rmdir passed with restrictive umask, symlinks and partial ancestor removal")
            deep_cwd_main = b"component=" + b"x" * 220 + b"\nalias=" + b"a" * 220 + br"""
cd /tmp || exit 1
mkdir "$component" && ln -s "$component" "$alias" && cd "$alias" || exit 2
physical=/tmp/$component
logical=/tmp/$alias
for depth in 2 3 4; do
    mkdir "$component" && cd "$component" || exit 2
    physical=$physical/$component
    logical=$logical/$component
done
mkdir "./$component" && : > "./$component/marker" || exit 3
cd "./$component" && test -f marker && test "$PWD" = "$logical/$component" || exit 4
test "$(pwd -L)" = "$logical/$component" && test "$(/bin/pwd -PL)" = "$logical/$component" || exit 5
test "$(pwd -P)" = "$physical/$component" && test "$(/bin/pwd -LP)" = "$physical/$component" || exit 6
cd .. && test -f "./$component/marker" && test "$OLDPWD" = "$logical/$component" || exit 7
cat /deep-cwd-ok
"""
            deep_cwd_programs = {name: programs[name] for name in ("bin/sh", "bin/cat", "bin/test")}
            deep_cwd_programs["bin/mkdir"] = directory_programs["bin/mkdir"]
            for name in ("ln", "pwd"):
                deep_cwd_programs[f"bin/{name}"] = (args.bins / name).read_bytes()
            deep_cwd_volume = temp / "deep-cwd.ustar"
            disk(deep_cwd_volume, deep_cwd_programs, {
                "deep-cwd-main": deep_cwd_main, "deep-cwd-ok": b"deep cd ok\n",
            })
            events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /deep-cwd-main\nexit\n"))
            for image in shell_images:
                expect(run(image, deep_cwd_volume, 180_000_000, "--events", events, ram_mib=32),
                       b"$ sh /deep-cwd-main\ndeep cd ok\n$ exit\n")
            link_main = br"""
cd /tmp
pwd >real
mkdir out
ln real hard
test real -ef hard && pwd
ln -s real sym
ln -PL sym logical
ln -LP sym physical
test real -ef logical && test -L physical && check-cwd --same-link-inode sym physical && pwd
ln -s missing dangling
test -L dangling && test ! -e dangling && pwd
ln -s out out-alias
ln real hard out-alias
test out/real -ef out/hard && pwd
ln -f real ./real
check-cwd --arguments "$?"
ln -sf real ./real
check-cwd --arguments "$?"
ln -f /bin/sh hard
check-cwd --arguments "$?"
test real -ef hard && pwd
ln -fL sym real
check-cwd --arguments "$?"
umask 777
ln -sf real hard
test -L hard && test -f real && pwd
ln -sf absent out/hard
test -L out/hard && test ! -e out/hard && pwd
for entry in .ln-* out/.ln-*; do test ! -e "$entry" && pwd; done
"""
            link_volume = temp / "ln.ustar"
            link_programs = {name: programs[name] for name in ("bin/sh", "bin/test", "bin/check-cwd")}
            for name in ("ln", "mkdir"):
                link_programs[f"bin/{name}"] = (args.bins / name).read_bytes()
            disk(link_volume, link_programs, {"link-main": link_main})
            commands = b"sh /link-main\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /link-main\n/tmp\n/tmp\n/tmp\n/tmp\n"
                        b"ln: ./real: destination already exists\n[1]\n"
                        b"ln: ./real: destination already exists\n[1]\n"
                        b"ln: hard: cannot link across file systems\n[1]\n/tmp\n[0]\n"
                        b"/tmp\n/tmp\n/tmp\n/tmp\n$ exit\n")
            for image in shell_images:
                expect(run(image, link_volume, 175_000_000, "--events", events), expected)
            print("POSIX ln passed with hard and symbolic links, source aliases and safe forced replacement")
            remove_main = br"""
cd /tmp
mkdir -p tree/nest empty
pwd >outside
pwd >tree/first
pwd >tree/nest/final
pwd >tree/last
ln -s .. tree/nest/up
ln -s ../outside tree/out
ln -s tree tree-link
rm -r tree-link/
check-cwd --arguments "$?"
test -L tree-link && pwd
rm -v tree-link
rm empty
check-cwd --arguments "$?"
rm -dv empty
rm -f
check-cwd --arguments "$?"
rm -fr no-such
check-cwd --arguments "$?"
rm -fr / . ..
check-cwd --arguments "$?"
rm -R tree
test ! -e tree && test -f outside && pwd
mkdir ask
pwd >ask/child
rm -ri ask </deny
test -f ask/child && pwd
rm -ri ask </answers
test -d ask && test ! -e ask/child && pwd
rm -d ask
rm -i outside </deny
test -f outside && pwd
rm -fi missing
check-cwd --arguments "$?"
rm -if missing
check-cwd --arguments "$?"
mkdir -p single/one
rm -rv single
check-cwd --deep-rm
check-cwd --arguments "$?"
test ! -e deep && pwd
"""
            remove_volume = temp / "rm.ustar"
            remove_programs = {name: programs[name] for name in ("bin/sh", "bin/test", "bin/check-cwd")}
            for name in ("rm", "mkdir", "ln"):
                remove_programs[f"bin/{name}"] = (args.bins / name).read_bytes()
            disk(remove_volume, remove_programs, {
                "remove-main": remove_main, "deny": b"no\n", "answers": b"Y\nyes\nno\n",
            })
            commands = b"sh /remove-main\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /remove-main\nrm: tree-link/: path component is not a directory\n[1]\n/tmp\n"
                        b"tree-link\nrm: empty: is a directory\n[1]\nempty\n[0]\n[0]\n"
                        b"rm: /: refusing to remove root directory\nrm: .: refusing to remove dot or dot-dot\n"
                        b"rm: ..: refusing to remove dot or dot-dot\n[1]\n/tmp\n"
                        b"rm: descend into directory ask? /tmp\n"
                        b"rm: descend into directory ask? rm: remove ask/child? rm: remove directory ask? /tmp\n"
                        b"rm: remove outside? /tmp\nrm: missing: no such file or directory\n[1]\n[0]\n"
                        b"single/one\nsingle\n[0]\n/tmp\n$ exit\n")
            for image in shell_images:
                expect(run(image, remove_volume, 275_000_000, "--events", events), expected)
            print("POSIX rm passed with physical traversal, prompts, root guards, and paths past PATH_MAX using two descriptors")
            copy_main = br"""
cd /tmp
check-cwd --deep-cp
check-cwd --arguments "$?"
rm -R deep-src deep-dst
check-cwd --copy-socket
check-cwd --arguments "$?"
rm -R socket-src socket-dst
check-cwd --copy-symlink
check-cwd --arguments "$?"
rm mode-link mode-copy
check-cwd --copy-device
check-cwd --arguments "$?"
rm character-copy block-device block-copy
rm -R replace-src replace-dst
mkdir -p link-source/sub external
cp /short external/file
ln -s ../../external link-source/sub/alias
cp /short link-source/sub/sibling
cp -RL link-source link-copy
check-cwd --same-file-bytes /short link-copy/sub/alias/file && check-cwd --same-file-bytes /short link-copy/sub/sibling && pwd
rm -R link-source link-copy external
cp /large regular
check-cwd --same-file-bytes /large regular && pwd
cp /short /dev/null
check-cwd --arguments "$?"
mkfifo channel
cat channel >streamed &
receiver=$!
cp /large channel
copied=$?
if test "$copied" -ne 0; then kill "$receiver"; fi
wait "$receiver"
check-cwd --arguments "$copied" "$?"
check-cwd --same-file-bytes /large streamed && pwd
cp /short empty
cp /dev/null empty
test -f empty && test ! -s empty && pwd
cp -R channel channel-copy
test -p channel-copy && pwd
ln -s channel channel-link
cat /large >channel &
sender=$!
cp channel-link received
copied=$?
if test "$copied" -ne 0; then kill "$sender"; fi
wait "$sender"
check-cwd --arguments "$copied" "$?"
check-cwd --same-file-bytes /large received && pwd
rm -f channel channel-copy channel-link streamed empty received
ln regular alias
cp regular alias
check-cwd --arguments "$?"
check-cwd --same-file-bytes /large regular && pwd
chmod 0641 regular
touch -t 202401010000 regular
umask 077
cp -p regular preserved
check-cwd --file-mode preserved
check-cwd --file-times preserved
cp /large old
check-cwd --file-mode old
cp -i /short old </deny
check-cwd --same-file-bytes /large old && pwd
cp -i /short old </allow
check-cwd --same-file-bytes /short old && pwd
ln -s dangling-data pending
cp /short pending
test -L pending && check-cwd --same-file-bytes /short dangling-data && pwd
rm pending dangling-data
ln -s forced-loop forced-loop
cp /short forced-loop 2>/dev/null
check-cwd --arguments "$?"
test -L forced-loop && pwd
cp -f /short forced-loop
test ! -L forced-loop && check-cwd --same-file-bytes /short forced-loop && pwd
ln -s absent-parent/item broken
cp -fi /short broken </deny
test -L broken && pwd
cp -fi /short broken </allow
test ! -L broken && check-cwd --same-file-bytes /short broken && pwd
ln -s regular/item bad-component
cp -f /short bad-component
test ! -L bad-component && check-cwd --same-file-bytes /short bad-component && pwd
rm -f forced-loop broken bad-component
mkdir -p source/sub
cp /short source/sub/file
ln -s sub/file source/symlink
ln -s source source-link
cp -P source/symlink single-link
test -L single-link && pwd
cp -RH source-link physical
test -L physical/symlink && check-cwd --same-file-bytes /short physical/sub/file && pwd
cp -RL source logical
test ! -L logical/symlink && check-cwd --same-file-bytes /short logical/symlink && pwd
cp -R source source/within
check-cwd --arguments "$?"
test ! -e source/within && pwd
ln -s . source/back
cp -RL source cycle
check-cwd --arguments "$?"
test ! -e cycle/back && check-cwd --same-file-bytes /short cycle/sub/file && pwd
"""
            copy_volume = temp / "cp.ustar"
            copy_programs = {name: programs[name] for name in ("bin/sh", "bin/cat", "bin/test", "bin/touch", "bin/check-cwd")}
            for name in ("cp", "chmod", "ln", "mkdir", "mkfifo", "rm"):
                copy_programs[f"bin/{name}"] = (args.bins / name).read_bytes()
            disk(copy_volume, copy_programs, {
                "copy-main": copy_main, "large": bytes(range(256)) * 40, "short": b"short\x00\xff\n",
                "deny": b"no\n", "allow": b"yes\n",
            })
            commands = b"sh /copy-main\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /copy-main\n[0]\n[0]\n[0]\n[0]\n/tmp\n/tmp\n[0]\n[0]\n[0]\n/tmp\n/tmp\n/tmp\n[0]\n[0]\n/tmp\n"
                        b"cp: regular: source and destination are the same file\n[1]\n/tmp\n"
                        b"641\n1704067200.000000000\n1704067200.000000000\n600\n"
                        b"cp: overwrite old? /tmp\ncp: overwrite old? /tmp\n/tmp\n"
                        b"[1]\n/tmp\n/tmp\ncp: overwrite broken? /tmp\ncp: overwrite broken? /tmp\n/tmp\n"
                        b"/tmp\n/tmp\n/tmp\n"
                        b"cp: source: cannot copy a directory into itself\n[1]\n/tmp\n"
                        b"cp: back: directory cycle\n[1]\n/tmp\n$ exit\n")
            for image in shell_images:
                expect(run(image, copy_volume, 1_000_000_000, "--events", events), expected)
            print("POSIX cp passed with streaming, metadata, safe overwrites, deep trees, sockets, device nodes, and logical links")
            printf_main = br"""
printf '%3$s:%1$03d:%%\n' 7 unused three 2
printf '%s|%.2s|%02d\n' one words 0x10 tail
printf -- '-%s\n' value
printf '\101\045\000[%8b]ignored' 'a\0000\0377\cstop' later >/tmp/bytes
check-cwd --same-file-bytes /expected /tmp/bytes && printf 'binary output matched\n'
printf '|%600s|' X >/tmp/wide
check-cwd --same-file-bytes /wide /tmp/wide && printf 'wide output matched\n'
printf '%d|%#06X|%u|%c\n' 12bad 42 -1 AZ >/tmp/numeric
check-cwd --arguments "$?"
cat /tmp/numeric
check-cwd --arguments "$(printf '%s\n' inner)"
utf8=$(printf '\303\251')
cp1251=$(printf '\300')
LC_ALL=C.UTF-8 printf '%d|%x\n' "'$utf8" "\"$utf8"
LC_ALL=C printf '%d\n' "'$utf8"
LC_ALL=ru_RU.CP1251 printf '%d\n' "'$cp1251"
LC_ALL=C.UTF-8 printf '%c%.1s' "$utf8" "$utf8" >/tmp/locale-bytes
check-cwd --same-file-bytes /locale-bytes /tmp/locale-bytes && printf 'locale byte fields matched\n'
partial=$(printf '\303')
LC_ALL=C.UTF-8 printf '%d|%d\n' "'$partial" 7 2>/tmp/locale-error
check-cwd --arguments "$?"
"""
            printf_volume = temp / "printf.ustar"
            printf_programs = {name: programs[name] for name in ("bin/sh", "bin/cat", "bin/check-cwd")}
            printf_programs["bin/printf"] = (args.bins / "printf").read_bytes()
            disk(printf_volume, printf_programs, {
                "printf-main": printf_main, "expected": b"A%\0[     a\0\xff", "wide": b"|" + b" " * 599 + b"X|",
                "locale-bytes": b"\xc3\xc3",
            })
            commands = b"sh /printf-main\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /printf-main\nthree:007:%\n:002:%\none|wo|16\ntail||00\n-value\n"
                        b"binary output matched\nwide output matched\nprintf: 12bad: invalid number\n[1]\n"
                        b"12|0X002A|18446744073709551615|A\n[inner]\n233|e9\n195\n192\n"
                        b"locale byte fields matched\n0|7\n[1]\n$ exit\n")
            for image in shell_images:
                expect(run(image, printf_volume, 155_000_000, "--events", events), expected)
            print("POSIX printf passed with numbered formats, binary output, wide fields and numeric diagnostics")
            fifo_main = br"""
cd /tmp
mkdir source
umask 027
mkfifo source/default
test -p source/default && check-cwd --fifo-dir-entry source default && pwd
check-cwd --file-mode source/default
umask 077
mkfifo -m 0644 source/exact
mkfifo -mo=,g=r,u=rw source/symbolic
check-cwd --file-mode source/exact
check-cwd --file-mode source/symbolic
mkfifo source/exact source/after
check-cwd --arguments "$?"
test -p source/after && pwd
mkfifo source/missing/pipe
check-cwd --arguments "$?"
cp -Rp source copied
check-cwd --arguments "$?"
test -p copied/exact && check-cwd --fifo-dir-entry copied exact && pwd
check-cwd --file-mode copied/exact
rm -r source copied
test ! -e source && test ! -e copied && pwd
"""
            fifo_volume = temp / "fifo.ustar"
            fifo_programs = {name: programs[name] for name in ("bin/sh", "bin/test", "bin/check-cwd")}
            for name in ("mkfifo", "mkdir", "cp", "rm"):
                fifo_programs[f"bin/{name}"] = (args.bins / name).read_bytes()
            disk(fifo_volume, fifo_programs, {"fifo-main": fifo_main})
            commands = b"sh /fifo-main\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /fifo-main\n/tmp\n640\n644\n640\nmkfifo: source/exact: already exists\n[1]\n/tmp\n"
                        b"mkfifo: source/missing/pipe: parent directory does not exist\n[1]\n[0]\n"
                        b"/tmp\n644\n/tmp\n$ exit\n")
            for image in shell_images:
                expect(run(image, fifo_volume, 190_000_000, "--events", events), expected)
            print("POSIX FIFO nodes passed with mkfifo, permissions, directory type, cp and rm")
            mv_main = br"""
cd /tmp
mkdir into
printf 'plain\n' > plain
ln plain alias
mv plain alias
test -f plain && cat alias
mv plain moved
test ! -e plain && cat moved
ln -s missing link
mv link into
test -L into/link && printf 'dangling link moved\n'
mv moved alias into
test ! -e moved && test ! -e alias && cat into/moved
printf 'old\n' > dest
printf 'new\n' > src
printf 'n\n' | mv -fi src dest
cat dest src
mv -if src dest
test ! -e src && cat dest
mv -f /readonly /tmp/other
printf 'read-only removal status %s\n' "$?"
cat /readonly /tmp/other
mv -f /too-big dest
printf 'copy failure status %s\n' "$?"
test -f /too-big && test ! -e .mv-* && cat dest
check-cwd --move-descriptor-limit
printf 'descriptor limit status %s\n' "$?"
test -f /readonly && test ! -e /tmp/limited-move && test ! -e .mv-* && pwd
"""
            mv_volume = temp / "mv.ustar"
            mv_programs = {name: programs[name] for name in ("bin/sh", "bin/cat", "bin/test", "bin/check-cwd")}
            for name in ("mv", "mkdir", "ln", "printf"):
                mv_programs[f"bin/{name}"] = (args.bins / name).read_bytes()
            disk(mv_volume, mv_programs, {
                "mv-main": mv_main, "readonly": b"from archive\n", "too-big": bytes(65537),
            })
            commands = b"sh /mv-main\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /mv-main\nplain\nplain\ndangling link moved\nplain\n"
                        b"mv: overwrite dest? old\nnew\nnew\n"
                        b"mv: /readonly: cannot remove entry\nread-only removal status 1\n"
                        b"from archive\nfrom archive\n"
                        b"mv: /too-big: destination file exceeds file size limit\ncopy failure status 1\nnew\n"
                        b"mv: /readonly: cannot move entry\ndescriptor limit status 1\n/tmp\n"
                        b"$ exit\n")
            for image in shell_images:
                expect(run(image, mv_volume, 250_000_000, "--events", events), expected)
            print("POSIX mv passed with hard-link identity, symbolic links, option order and failed cross-mount copy")
            commands = (b"sh /heredocs\nsh /missing-here\n"
                        b"check-cwd --arguments \"$?\" live\nexit\n")
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /heredocs\ntwo words \"two words\" $VALUE\none 3\nlinejoined\n"
                        b"$VALUE ${ABSENT:?literal} $(missing) \\\n"
                        b"tabbed two words\nfirst\nsecond\nright\ninside\n[read value]\n4\n"
                        b"[inside substitution]\ntwo words\nchanged\n901\n"
                        b"$ sh /missing-here\nsh: syntax error: unexpected end of input\n"
                        b"$ check-cwd --arguments \"$?\" live\n[2]\n[live]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 155_000_000, "--events", events), expected)
            print("POSIX here-documents passed with source ordering, quoting, tabs, pipelines and substitutions")
            commands = (b"sh /command-substitutions\nsh /capture-error\n"
                        b"check-cwd --arguments \"$?\" live\nexit\n")
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /command-substitutions\n[first word\nsecond]\n[first]\n[word]\n[second]\n[]\n"
                        b"[one]\n[one]\n[/tools]\n[[parent]\n[two words]]\n[one]\n"
                        b"[[child]]\n[parent]\n[[one]]\n[[one]]\n[9]\n[x]\n[parent]\n[]\n"
                        b"[/glob/A.txt]\n[/glob/A*]\n[0]\n[[0]\n[[0]\n[[0]\n[/]]]]\n[12]\n[]\n[]\n[17]\n[0]\n"
                        b"$ sh /capture-error\nsh: command exceeds shell limits\n"
                        b"$ check-cwd --arguments \"$?\" live\n[2]\n[live]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 200_000_000, "--events", events), expected)
            print("POSIX command substitution passed with nested shell state, stdout, status and bounded pipes")
            commands = (b"sh /arithmetic-cases\nsh /arithmetic-error\n"
                        b"check-cwd --arguments \"$?\"\n"
                        b"ARITH_BAD=bad\ncheck-cwd --arguments \"$((ARITH_BAD + 1))\"\n"
                        b"check-cwd --arguments \"$?\" live\nexit\n")
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /arithmetic-cases\n[14]\n[37]\n[20]\n[5]\n[20]\n[20]\n[5]\n"
                        b"[1]\n[0]\n[18]\n[18]\n[9]\n[0]\n[4]\n[-1]\n[-3]\n[14]\n[010]\n"
                        b"[6]\n[8]\n[8]\n[unset]\n[unset]\n[unset]\n"
                        b"$ sh /arithmetic-error\nsh: invalid arithmetic expression\n"
                        b"$ check-cwd --arguments \"$?\"\n[2]\n"
                        b"$ ARITH_BAD=bad\n$ check-cwd --arguments \"$((ARITH_BAD + 1))\"\n"
                        b"sh: invalid arithmetic expression\n$ check-cwd --arguments \"$?\" live\n[2]\n[live]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 160_000_000, "--events", events), expected)
            print("POSIX arithmetic substitution passed with nested expansion, short circuit and process scope")
            commands = b"sh /tilde-cases\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /tilde-cases\n[/glob/*/]\n[/glob/*/leaf]\n[~]\n[~]\n"
                        b"[~]\n[x~]\n[~]\n[~builder]\n[~builder/quoted]\n"
                        b"[/glob/A.txt]\n[PREFIX=~:~]\n[/account space/*/cache]\n[~unknown]\n[/last]\n"
                        b"[/glob/:/account space/*/cache:~unknown:prefix:~:~]\n"
                        b"EXPORTED=/glob/:/account space/*/\n[/space]\n[~]\n[/space/sub]\n"
                        b"[before]\n[]\n[/leaf]\n[after]\n[~]\n[~/leaf]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 145_000_000, "--events", events), expected)
            print("POSIX tilde expansion passed with guest accounts, quoting, assignments and glob suffixes")
            commands = (b"sh /parameter-assign\n"
                        b"check-cwd --arguments \"$?\"\n"
                        b"check-cwd --arguments \"${8:=invalid}\"\n"
                        b"check-cwd --arguments \"$?\"\n"
                        b": \"${KEEP:=first}\" \"${FAILED:?missing}\" \"${LATE:=unreachable}\"\n"
                        b"check-cwd --arguments \"$?\" \"$KEEP\" \"${LATE-unset}\"\nexit\n")
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /parameter-assign\n[left right]\n[left right]\n[]\n[filled]\n[kept]\n"
                        b"[before inside]\n[before inside]\n[inside]\n[filled]\n[]\n[defined]\n"
                        b"[p]\n[q]\n[p:q]\none:two\n[/default-data]\n[/default-*]\n[/default-data]\n"
                        b"SHARE=exported\nVALUE=child\nNEXT=child\n"
                        b"[unset]\n[unset]\n[unset]\n[unset]\n[one]\n[two]\n"
                        b"[match]\n[match]\n[one]\n[one]\n[group]\n[right]\n[right]\n"
                        b"[unset]\n[unset]\n[unset]\n[unset]\n"
                        b"$ check-cwd --arguments \"$?\"\n[0]\n"
                        b"$ check-cwd --arguments \"${8:=invalid}\"\nsh: 8: cannot assign to this parameter\n"
                        b"$ check-cwd --arguments \"$?\"\n[2]\n"
                        b"$ : \"${KEEP:=first}\" \"${FAILED:?missing}\" \"${LATE:=unreachable}\"\nsh: FAILED: missing\n"
                        b"$ check-cwd --arguments \"$?\" \"$KEEP\" \"${LATE-unset}\"\n[2]\n[first]\n[unset]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 170_000_000, "--events", events), expected)
            print("POSIX default assignments passed with nested expansion, export, IFS and process scope")
            commands = (b"sh /parameter-error\ncheck-cwd --arguments \"$?\"\n"
                        b"sh /parameter-empty\ncheck-cwd --arguments \"$?\"\n"
                        b"check-cwd --arguments \"${MISSING:?interactive}\"\n"
                        b"check-cwd --arguments \"$?\" live\nexit\n")
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /parameter-error\n[]\n[payload]\nsh: MISSING: in pipeline\n0\n"
                        b"sh: MISSING: last stage\n[2]\nsh: MISSING: in background\n[2]\n"
                        b"sh: MISSING: in background list\n[2]\nsh: MISSING: value:payload has spaces\n"
                        b"$ check-cwd --arguments \"$?\"\n[2]\n"
                        b"$ sh /parameter-empty\nsh: EMPTY: parameter is unset or null\n"
                        b"$ check-cwd --arguments \"$?\"\n[2]\n"
                        b"$ check-cwd --arguments \"${MISSING:?interactive}\"\n"
                        b"sh: MISSING: interactive\n$ check-cwd --arguments \"$?\" live\n[2]\n[live]\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 120_000_000, "--events", events), expected)
            print("POSIX required parameters passed in script, interactive shell, pipelines and background jobs")
            commands = b"sh /for-cases\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /for-cases\n[first]\n[]\n[two words]\n[1]\n[replaced]\n[two words]\n"
                        b"[prefix]\n[a]\n[b]\n[]\n[c]\n[replaced]\n[x y]\n[]\n"
                        b"/\n/\n/\n/\nITEM=exported\n[a]\n[x]\n[b]\n[x]\n[chosen]\n24\n/\n12\n/\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 170_000_000, "--events", events), expected)
            print("POSIX for passed with frozen arguments, field splitting, loop control, pipelines and jobs")
            commands = b"sh /groups\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /groups\n[brace]\n[two]\n[/tools]\n[sub]\n[other]\n[/]\n"
                        b"/tools\n[brace]\n[two]\n[/tools]\n/tools\n12\n12\n/tools\n"
                        b"[a]\n[b]\n[first]\n/tools\n12\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 150_000_000, "--events", events), expected)
            print("POSIX groups passed with shell state, subshell isolation, redirections and pipelines")
            commands = b"sh /read-cases\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /read-cases\n[left part]\n[middle  tail \t ]\nfollowing record\n"
                        b"[]\n[a,b]\n[, c ,]\n[,one,]\n"
                        b"[one,]\n[head]\n[tail ,]\n[,]\n"
                        b"[  left\\ part  middle  tail \t\\ \t]\n[]\n"
                        b"[0]\n[left\\ part\\\\tailnext]\n[]\n[1]\n[trailing\\]\n[]\n/\n"
                        b"[left\\]\n[a:b\nc]\ntail\n[  first \\]\n[]\n[last with no newline]\n[abcd]\n[xy]\n"
                        b"[left\nlinecontinued]\n[tail]\n[a line of data]\n"
                        b"[0]\n[2049]\n[end]\n[0]\n[value ]\n[end]\n[,one,]\n[parent]\n"
                        b"read: bad-name: invalid variable name or too many operands\n,one,\n"
                        b"[0]\n[4097]\n[next]\n[scope]\n[4097]\n[4097]\n[/tools]\n[/]\n/\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 600_000_000, "--events", events), expected)
            print("POSIX read passed with shared stdin, IFS, delimiters, backslashes, EOF and limits")
            commands = b"sh /glob-cases\nexit\n"
            events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
            expected = (b"$ sh /glob-cases\n[A.txt]\n[a space.txt]\n[b.txt]\n[A.txt]\n[b.txt]\n[A.txt]\n"
                        b"[.secret.txt]\n[missing?]\n[[]\n[br[ok]\n"
                        b"[star*name]\n[star*x]\n[star*name]\n[star*x]\n"
                        b"[star*name]\n[star*x]\n[star\\**]\n"
                        b"[A.txt]\n[a space.txt]\n[b.txt]\n[*.txt]\n"
                        b"[/glob/a/sub/file]\n[/glob/b/sub/file]\n[/glob/sym/sub/file]\n"
                        b"[a/sub/file]\n[b/sub/file]\n[sym/sub/file]\n[a//]\n[b//]\n[sym//]\n"
                        b"[/glob/a/sub/file]\n[/glob/b/sub/file]\n"
                        b"[broken-link]\n[a/sub/file]\n[b/sub/file]\n3\n2\n"
                        b"[A.txt]\n[b.txt]\n[literal*.data]\n[*.txt]\n[f]\n[*.txt]\n[*.txt]\n[f]\n"
                        b"[A.txt]\n[a space.txt]\n[b.txt]\n"
                        b"sh: command exceeds shell limits\n/glob\n$ exit\n")
            for image in shell_images:
                expect(run(image, volume, 220_000_000, "--events", events), expected)
            print("POSIX pathname expansion passed for quoted fields, sort order, nested directories, limits and noglob")
        print("native sh, cat, wc and unlink passed with PATH, cwd, redirection, pipelines and exit status")
