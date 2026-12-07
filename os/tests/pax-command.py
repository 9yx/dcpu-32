"""Exchange archives with the guest and exercise confined extraction."""
from io import BytesIO
from pathlib import Path
from shutil import which
from struct import pack
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
deep_script = b"d=" + b"d" * 220 + br"""
set -e
descend() {
    for level in 1 2 3 4 5; do
        cd "$d" || return
    done
}
check_files() (
    cd "$1"
    descend
    cmp value /payload
    cmp sym /payload
    test -h sym
    test value -ef alias
)
cd /tmp
mkdir source copied
(
    cd source
    for level in 1 2 3 4 5; do
        mkdir "$d"
        cd "$d"
    done
    cat /payload >value
    ln value alias
    ln -s value sym
)
for format in pax cpio; do
    (cd source && pax -tw -x "$format" -f "../$format.tar" .)
    (cd copied && pax -r -f "../$format.tar")
    check_files copied
    rm -R copied
    mkdir copied
done
(cd source && pax -rw . ../copied)
check_files copied
rm -R copied
mkdir copied
(cd source && pax -rwl . ../copied)
check_files copied
test "$(cd source && descend && ls -di value)" = "$(cd copied && descend && ls -di value)"
printf 'deep pax passed\n'
"""
script = b"""set -e
pax -f /input.tar tree >/tmp/selected
cmp /selected /tmp/selected
pax -d -f /input.tar tree >/tmp/directory
cmp /tmp/directory /directory-only
cd /tmp
cat /input.tar | pax -r
cmp tree/sub/file /payload
cmp tree/alias /payload
cmp tree/link /payload
printf 'local\n' >tree/sub/file
pax -rk -f /input.tar
cmp tree/sub/file /local
pax -r -f /extended.tar
cmp extended/path /payload
mkdir outside quarantine
cd quarantine
if pax -r -f /hostile.tar; then exit 90; fi
if cat ../outside/escaped; then exit 91; fi
if cat ../escaped; then exit 92; fi
cmp intact /payload
cd ..
pax -w -f saved.tar tree
pax -aw -f saved.tar extended
cat saved.tar >saved-copy.tar
if pax -aw -f saved.tar missing; then exit 93; fi
cmp saved.tar saved-copy.tar
cat /truncated.tar >truncated.tar
if pax -aw -f truncated.tar extended; then exit 94; fi
cmp truncated.tar /truncated.tar
if pax -r -f /truncated.tar; then exit 95; fi
if cat truncated-file; then exit 96; fi
pax -f saved.tar extended >/tmp/appended
cmp /appended /tmp/appended
if pax -rw tree .; then exit 97; fi
cmp tree/sub/file /local
mkdir duplicate
printf 'tree\nextended\n' | pax -rw duplicate
cmp duplicate/tree/sub/file /local
cmp duplicate/tree/link /local
cmp duplicate/extended/path /payload
printf 'ARCHIVE_START\n'
cat saved.tar
printf 'ARCHIVE_END\n'
printf 'pax passed\n'
"""

extended_script = b"""set -e
cd /tmp
pax -r -f /extended.tar
pax -r -f /pax-paths.tar
if pax -w -x ustar -f unsupported.tar metadata; then exit 98; fi
if cat unsupported.tar; then exit 99; fi
pax -w -x pax -f portable.tar metadata
cat portable.tar >portable-copy.tar
if pax -aw -x ustar -f portable.tar extended; then exit 100; fi
cmp portable.tar portable-copy.tar
pax -w -f plain.tar extended
cat plain.tar >plain-copy.tar
if pax -aw -x pax -f plain.tar extended; then exit 101; fi
cmp plain.tar plain-copy.tar
pax -aw -f portable.tar extended
mkdir restored
(cd restored && cat ../portable.tar | pax -r)
cmp restored/metadata/link /payload
cmp restored/extended/path /payload
printf 'PAX_START\n'
cat portable.tar
printf 'PAX_END\n'
printf 'extended pax passed\n'
"""


invalid_script = r"""set -e
cd /tmp
mkdir skipped binary written renamed fallback kept
if (cd skipped && cat /malformed.tar | pax -r); then exit 121; fi
cmp skipped/tail /local
raw=$(printf 'bad-\377')
if cat "skipped/$raw"; then exit 122; fi
if (cd binary && pax -r -f /malformed.tar -o invalid=binary); then exit 123; fi
cmp "binary/$raw" /payload
cmp binary/tail /local
(cd written && pax -r -f /malformed.tar -o invalid=write)
cmp 'written/bad-�' /payload
cmp 'written/nul�name' /local
cat /local >'kept/bad-�'
(cd kept && pax -rk -f /malformed.tar -o invalid=write)
cmp 'kept/bad-�' /local
(cd renamed && pax -r -f /malformed.tar -o invalid=rename)
cmp renamed/new-file /payload
cmp renamed/new-null /local
cmp renamed/sym /local
(cd fallback && pax -r -f /unknown-charset.tar -o invalid=UTF-8)
cmp 'fallback/café' /local
printf 'invalid options passed\n'
""".encode()


global_options_script = rb"""set -e
cd /tmp
pax -f /global.tar -o 'uid=77,comment=cli,listopt=%F:%(uid)u:%(comment)s' old/a old/b >defaults
cmp defaults /override-defaults
pax -f /global.tar -o 'uid:=81,mtime:=,comment:=forced,delete=uid,listopt=%F:%(uid)u:%T:%(comment)s' old/b >forced
cmp forced /override-forced
pax -r -f /extended.tar -o 'path:=picked,mtime:=1.25' picked
cmp picked /payload
pax -r -po -f /extended.tar -o 'path:=owned,uid:=11,gid:=12,uname:=paxuser,gname:=paxgroup' owned
pax -w -f ownership.tar owned
pax -f ownership.tar -o 'listopt=%(uid)u:%(gid)u' >ownership
cmp ownership /expected-ownership
mkdir copies
pax -rw -o 'path:=copied,mtime:=25.5' picked copies
cmp copies/copied /payload
pax -w -x pax -o 'globexthdr.name=meta/%p-%%-%n,comment=group,uid=321,mtime=17.25,vendor.note:=local' -f globals.tar picked /local
cat globals.tar >initial.tar
cat /local >additional
TMPDIR=/var/pax pax -aw -o 'comment=append,uid:=9' -f globals.tar additional
cat globals.tar >reference.tar
if pax -aw -o size:=999 -f globals.tar additional; then exit 120; fi
cmp globals.tar reference.tar
printf 'GLOBAL_INITIAL_START\n'
cat initial.tar
printf 'GLOBAL_OPTIONS_START\n'
cat globals.tar
printf 'GLOBAL_OPTIONS_END\n'
printf 'global options passed\n'
"""


header_name_script = r"""set -e
cd /tmp
pax -r -f /extended.tar
if pax -w -x ustar -o exthdr.name=myhead -f invalid.tar extended/path; then exit 118; fi
pax -w -x pax -o exthdr.name=ignored -o 'exthdr.name=%d/meta\,%%-%p-%f' -s '#^extended#renamed#' -f named.tar extended/path /local
cat /local >another
pax -aw -o 'exthdr.name=служба/%f' -f named.tar another
cat named.tar >reference.tar
if pax -aw -o 'exthdr.name=BAD_TEMPLATE' -f named.tar another; then exit 119; fi
cmp named.tar reference.tar
printf 'HEADER_NAME_START\n'
cat named.tar
printf 'HEADER_NAME_END\n'
printf 'header names passed\n'
""".encode().replace(b"BAD_TEMPLATE", b"x" * 101)


progress_script = rb"""set -e
cd /tmp
mkfifo archive-stream progress-log release-data
{ cat /progress-header; read ready <release-data; cat /progress-tail; } >archive-stream &
producer=$!
pax -rv -f archive-stream 2>progress-log &
consumer=$!
exec 3<progress-log
exec 4>progress-log
head -c 13 <&3 >progress-name
cmp progress-name /progress-name-expected
printf '|' >&4
printf 'ready\n' >release-data
exec 4>&-
cat <&3 >progress-end
exec 3<&-
wait "$producer"
wait "$consumer"
cmp progress-end /progress-end-expected
cmp progress-file /local
pax -wv -s '#^progress-file$#written#' -f produced.tar progress-file 2>write-log
cmp write-log /progress-write-expected
mkdir copies
pax -rwv -s '#^progress-file$#copied#' progress-file copies 2>copy-log
cmp copy-log /progress-copy-expected
cmp copies/copied /local
printf 'archive progress passed\n'
"""


verbose_script = rb"""set -e
cd /tmp
TZ=EST5 pax -v -f /verbose.tar >verbose-tar
cmp verbose-tar /verbose-tar-expected
TZ=America/New_York pax -v -f /verbose.tar >verbose-named
cmp verbose-named /verbose-tar-expected
TZ=:America/New_York pax -f /verbose.tar -o 'listopt=%(mtime=%F %T %z %Z)T' report >time-named
cmp time-named /time-named-expected
TZ=EST5 LC_TIME=ru_RU.UTF-8 pax -v -f /verbose.tar report >verbose-localized
cmp verbose-localized /verbose-localized-expected
TZ=EST5 LC_TIME=ru_RU.UTF-8 pax -f /verbose.tar -o 'listopt=%(mtime=%b|%e)T' report >time-localized
cmp time-localized /time-localized-expected
TZ=EST5 pax -v -f /devices.tar -o 'mtime:=946684800' >verbose-devices
cmp verbose-devices /verbose-devices-expected
TZ=EST5 pax -v -f /verbose.cpio >verbose-cpio
cmp verbose-cpio /verbose-cpio-expected
TZ=EST5 pax -v -f /verbose.cpio -s '#^#stage/#' alias >verbose-selected
cmp verbose-selected /verbose-selected-expected
TZ=EST5 pax -v -f /verbose.cpio -s '#^report$##' alias >verbose-suppressed
cmp verbose-suppressed /verbose-suppressed-expected
printf 'archive verbose listing passed\n'
"""


atime_script = rb"""set -e
cd /tmp
pax -r -f /atime-source.tar
pax -wt -x pax -f first.tar source
pax -wt -x pax -f second.tar source
pax -f second.tar -o 'listopt=%F %(atime)s %(mtime)s' >time-list
cmp time-list /atime-expected
if (ulimit -f 2; trap '' XFSZ; pax -wtv -b 512 -f partial.tar source/file); then exit 113; fi
if cat partial.tar; then exit 114; fi
pax -wt -x pax -f after-failure.tar source
pax -f after-failure.tar -o 'listopt=%F %(atime)s %(mtime)s' >time-list
cmp time-list /atime-expected
printf 'archive access times passed\n'
"""


update_archive_script = rb"""set -e
cd /tmp
mkdir restored
pax -r -f /update-before.tar
pax -w -x pax -f update.tar batch/input batch/skip
pax -r -f /update-after.tar batch outside
pax -wu -f update.tar batch/input batch/skip outside
pax -f update.tar -o 'listopt=%F %(mtime)s' >updated-entries
cmp updated-entries /updated-expected
pax -wu -f update.tar batch/input
pax -f update.tar -o 'listopt=%F %(mtime)s' >updated-entries
cmp updated-entries /updated-expected
(cd restored && pax -r -f ../update.tar)
cmp restored/batch/input /payload
cmp restored/batch/skip /local
cmp restored/outside /payload
cat update.tar >previous.tar
if pax -wu -f update.tar outside missing; then exit 113; fi
cmp update.tar previous.tar
pax -wu -f new.tar outside
pax -f new.tar >created
cmp created /update-created
printf 'archive update write passed\n'
"""


update_selection_script = rb"""set -e
cd /tmp
mkdir selected excluded
(cd selected && pax -r -f /update-before.tar)
(cd excluded && pax -r -f /update-before.tar)
(cd selected && pax -run -f /update-after.tar batch)
cmp selected/batch/input /payload
cmp selected/batch/skip /local
(cd selected && pax -run -f /update-after.tar batch/skip)
cmp selected/batch/skip /local
(cd excluded && pax -rcun -f /update-after.tar batch)
cmp excluded/batch/input /local
cmp excluded/batch/skip /local
cmp excluded/outside /payload
if (cd selected && pax -run -f /update-after.tar missing); then exit 113; fi
printf 'archive update selection passed\n'
"""


boundary_script = rb"""set -e
cd /tmp
mkdir cross copied
cat /local >cross/local
ln -s /boundary-remote cross/mounted
ln -s /local cross/imported
pax -wXL -f boundary.tar cross
pax -f boundary.tar -o 'listopt=%.1M %F' >boundary-list
cmp boundary-list /boundary-expected
pax -wXL -f separate.tar cross/mounted
pax -f separate.tar -o 'listopt=%.1M %F' >separate-list
cmp separate-list /boundary-separate
pax -rwXL cross copied
cmp copied/cross/imported /local
pax -w -f copied.tar copied/cross
pax -f copied.tar -s '#^copied/##' -o 'listopt=%.1M %F' >copied-list
cmp copied-list /boundary-expected
printf 'archive boundary passed\n'
"""


modes_script = rb"""set -e
cd /tmp
umask 077
mkdir modes omitted copied default
(cd modes && pax -r -pp -f /modes.tar)
(cd omitted && pax -r -pe -f /modes.tar -o 'uid:=')
(cd default && pax -r -f /modes.tar)
pax -rwd -pp modes/shared copied
pax -wd -f restored-modes.tar modes/shared modes/prog omitted/shared omitted/prog default/shared default/prog copied/modes/shared
pax -f restored-modes.tar -o 'listopt=%(mode)o' >mode-list
cmp mode-list /mode-expected
(cd modes && pax -r -pe -f /modes.tar -o 'uid:=123,gid:=456' prog)
pax -w -f owner-mode.tar modes/prog
pax -f owner-mode.tar -o 'listopt=%(mode)o %(uid)u %(gid)u' >owner-mode
cmp owner-mode /owner-mode-expected
printf 'archive modes passed\n'
"""


times_script = rb"""set -e
cd /tmp
pax -r -f /time-source.tar
pax -wt -x pax -f rounded.tar early late integral
pax -f rounded.tar -o 'listopt=%F %(atime)s %(mtime)s' >time-list
cmp time-list /time-expected
pax -w -x pax -o times -f times.tar early late integral
pax -f times.tar -o 'listopt=%F %(atime)s %(mtime)s' >time-list
cmp time-list /time-expected
mkdir time-copy
pax -rw -x pax -o 'times,mtime:=7' early time-copy
pax -aw -o 'times,delete=atime' -f times.tar time-copy/early
pax -f times.tar -o 'listopt=%F %(atime)s %(mtime)s' time-copy/early >time-copy-list
cmp time-copy-list /time-copy-expected
if pax -w -x ustar -o times -f bad-times.tar early; then exit 113; fi
if pax -o times -f times.tar; then exit 114; fi
printf 'archive times passed\n'
"""


delete_script = rb"""set -e
cd /tmp
pax -f /filtered.tar -o 'delete=vendor\,marker,delete=meta.*' -o 'delete=path,delete=size,listopt=%F %(size)u %(meta.note)s %(vendor,marker)s' >filtered-list
cmp filtered-list /delete-list
cat /filtered.tar | pax -r -o 'delete=path,delete=size'
cmp base /three
cmp tail /local
pax -r -f /extended.tar
mkdir copies
pax -rw -o delete=mtime extended copies
pax -w -x pax -f copy.tar copies/extended/path
pax -f copy.tar -o 'listopt=%(mtime)s' >copy-time
cmp copy-time /delete-copy-time
pax -w -x pax -o 'delete=mtim[e],delete=atime' -f filtered.tar extended
pax -w -x pax -o delete=atime -f fractional.tar extended
if pax -w -x pax -o delete=path -s '#^extended/path$#LONGNAME#' -f invalid.tar extended/path; then exit 116; fi
if cat invalid.tar; then exit 117; fi
printf 'DELETE_START
'
cat filtered.tar
printf 'FRACTIONAL_START
'
cat fractional.tar
printf 'DELETE_END
'
printf 'delete passed
'
""".replace(b"LONGNAME", b"x" * 101)


linkdata_script = b"""set -e
cd /tmp
mkdir src chosen complete forward
cat /payload >src/file
ln src/file src/alias0
ln src/file src/alias1
: >src/empty
ln src/empty src/empty-alias
if pax -w -x ustar -o linkdata -f invalid.tar src/file; then exit 113; fi
if pax -w -o linkdata -f invalid.tar src/file; then exit 114; fi
if cat invalid.tar; then exit 115; fi
pax -w -x pax -o linkdata -f data.tar src/file src/alias0 src/alias1 src/empty src/empty-alias /local
mkdir chosen/src
cat /local >chosen/src/file
(cd chosen && cat ../data.tar | pax -r 'src/alias*' src/empty-alias local)
cmp chosen/src/alias0 /payload
cmp chosen/src/alias1 /payload
cmp chosen/src/empty-alias /empty
cmp chosen/local /local
printf 'local\n' >chosen/src/alias0
cmp chosen/src/alias1 /local
cmp chosen/src/file /local
(cd complete && pax -r -f ../data.tar)
printf 'local\n' >complete/src/alias0
cmp complete/src/file /local
cmp complete/src/alias1 /local
(cd forward && pax -r -f /forward-link.tar)
cmp forward/alias /payload
printf 'local\n' >forward/file
cmp forward/alias /local
printf 'LINKDATA_START\n'
cat data.tar
printf 'LINKDATA_END\n'
printf 'linkdata passed\n'
"""


device_script = b"""set -e
cd /tmp
mkdir original restored copied cpio-copy
pax -f /foreign-device.tar -o 'listopt=%.1M %D %F' foreign >foreign-list
cmp foreign-list /foreign-device-list
if pax -r -f /foreign-device.tar; then exit 89; fi
cmp foreign-tail /local
(cd original && pax -r -f /devices.tar)
ln original/character original/alias
pax -w -x pax -o linkdata -f saved.tar original
(cd restored && pax -r -f ../saved.tar)
pax -rw restored copied
pax -w -x ustar -f again.tar copied/restored/original
(cd cpio-copy && pax -r -f /devices.cpio)
pax -w -x cpio -f roundtrip.cpio cpio-copy
if pax -w -x cpio -f overflow.cpio original; then exit 90; fi
printf 'DEVICE_LS\\n'
ls -ln original/block original/character
printf 'DEVICE_TAR\\n'
cat again.tar
printf 'DEVICE_CPIO\\n'
cat roundtrip.cpio
printf 'DEVICES_END\\n'
"""


filedata_script = rb"""set -e
cd /tmp
cat /input.cpio | pax -o 'listopt=[%(c_filedata)12.8s]%(c_name)s' package/sub/file package/link >prefix
cmp prefix /filedata-prefix
cat /input.cpio | pax -o 'listopt=%(c_filedata)s' package/sub/file >raw
cmp raw /filedata-raw
cat /input.cpio | pax -o 'listopt=%(c_filedata).2s/%(c_filedata)c/%(c_filedata)-10.8s' package/sub/file >replay
cmp replay /filedata-replay
pax -o 'listopt=%(c_filedata)d:%(c_filedata)s:%(c_name,c_filedata)F' -f /data-fields.cpio number >mixed
cmp mixed /filedata-mixed
pax -o 'listopt=%(c_filedata)b' -f /data-fields.cpio escape >escapes
cmp escapes /filedata-escapes
pax -s '#file$#item#S' -o 'listopt=%(c_filedata)s|%L' -f /input.cpio package/link >literal-link
cmp literal-link /filedata-link
printf 'filedata passed\n'
"""

listopt_script = rb"""set -e
cd /tmp
cat /input.tar | pax -o 'listopt=%(size)0' -o 'listopt=5d\t%.1M\t%(mtime=%Y-%m-%d)T\t%F' tree/sub/file >fields
cmp fields /list-fields
pax -v -f /input.tar -o 'listopt=%(prefix,name)F' 'tree/*/*' >paths
cmp paths /list-paths
pax -f /input.tar -o 'listopt=%L|%D|%(uid)D|%%' tree/link >links
cmp links /list-links
pax -f /global.tar -o 'listopt=%F:%(name)s:%(comment)s:%(uid)u:%(mtime)s' old/c >global
cmp global /list-global
pax -f /input.cpio -o 'listopt=%(c_magic)s %(c_ino)x %(c_nlink)u %(c_filesize)u %(c_name)s' package/alias >cpio-fields
cmp cpio-fields /list-cpio
pax -f /devices.tar -o 'listopt=%.1M %D %F' >devices
cmp devices /list-devices
if pax -o 'listopt=%(name' -f /input.tar; then exit 112; fi
printf 'listopt passed
'
"""


interactive_script = b"""set -e
cd /tmp
if pax -i -f /input.tar; then exit 109; fi
cat /input.tar | pax -ri -s '#^tree#changed#' tree/sub/file tree/link
cmp renamed /payload
if cat changed/link; then exit 110; fi
pax -ri -f /tty-control.tar
printf 'renamed\n' | pax -wi -f interactive.tar
ln renamed alias
pax -wid -f hardlinks.tar renamed alias
mkdir copies
pax -rwi renamed copies
cmp 'copies/ copy name' /payload
cat interactive.tar >reference.tar
if pax -awi -f interactive.tar renamed; then exit 111; fi
cmp interactive.tar reference.tar
printf 'INTERACTIVE_START\n'
cat hardlinks.tar
printf 'INTERACTIVE_END\n'
printf 'interactive pax passed\n'
"""


special_link_script = br"""set -e
cd /tmp
mkdir source restored copied linked
ln -s missing-target source/sym
ln -P source/sym source/sym-link
mkfifo source/pipe
ln -P source/pipe source/pipe-link

inode() {
    set -- $(ls -di "$1")
    test "$#" -eq 2
    printf '%s\n' "$1"
}

check_pairs() {
    test -h "$1/sym" && test -h "$1/sym-link" || exit 71
    test -p "$1/pipe" && test -p "$1/pipe-link" || exit 72
    test "$(inode "$1/sym")" = "$(inode "$1/sym-link")" || exit 73
    test "$(inode "$1/pipe")" = "$(inode "$1/pipe-link")" || exit 74
}

for format in ustar pax cpio; do
    pax -w -x "$format" -f mixed source/sym source/sym-link source/pipe source/pipe-link
    (cd restored && pax -r -f ../mixed)
    check_pairs restored/source
    printf 'FORMAT %s\n' "$format"
    cat mixed
    printf 'END FORMAT\n'
    rm -r restored/source
done
pax -rw source copied
check_pairs copied/source
test "$(inode source/sym)" != "$(inode copied/source/sym)"
test "$(inode source/pipe)" != "$(inode copied/source/pipe)"
pax -rwl source linked
check_pairs linked/source
test "$(inode source/sym)" = "$(inode linked/source/sym)"
test "$(inode source/pipe)" = "$(inode linked/source/pipe)"
printf 'special hard links passed\n'
"""


link_script = b"""set -e
cd /tmp
mkdir source linked referred followed fallback kept
cat /payload >source/file
ln -s file source/sym
if pax -wl -f invalid.tar source; then exit 107; fi
pax -rwl source linked
cmp linked/source/file /payload
cmp linked/source/sym /payload
printf 'local\n' >linked/source/file
cmp source/file /local
pax -rwlH source/sym referred
cmp referred/source/sym /local
cat /payload >referred/source/sym
cmp source/file /payload
pax -rwlL source followed
cmp followed/source/sym /payload
printf 'local\n' >followed/source/sym
cmp source/file /local
if ln /payload fallback/payload; then exit 108; fi
pax -rwl /payload fallback
cmp fallback/payload /payload
mkdir kept/source
cat /payload >kept/source/file
pax -rwlk source kept
cmp kept/source/file /payload
cmp source/file /local
pax -w -f links.tar -d linked/source/sym referred/source/sym followed/source/sym
printf 'LINK_START\n'
cat links.tar
printf 'LINK_END\n'
printf 'linked pax passed\n'
"""


rename_script = r"""set -e
cd /tmp
pax -f /input.tar -s '#^\(tree\)/#stage/\1/#p' tree/sub/file >substitution
cmp substitution /expected-substitution
pax -f /input.tar -s '/[ae]/&_/g' tree/sub/file >global-substitution
cmp global-substitution /expected-global-substitution
pax -f /input.tar -s '§^tree§other§' tree/sub/file >utf8-delimiter
cmp utf8-delimiter /expected-utf8-delimiter
pax -rn -f /updates.tar pick
pax -run -f /updates.tar -s '#^pick$#chosen#' pick
cmp pick /local
cmp chosen /payload
if pax -s '/x/\9/' -f /input.tar; then exit 104; fi
if pax -r -f /input.tar -s '#^tree#../escape#' tree; then exit 105; fi
if cat /escape/sub/file; then exit 106; fi
pax -r -f /input.tar -s '#^tree#mapped#' tree
cmp mapped/sub/file /payload
cmp mapped/alias /payload
printf 'local\n' >mapped/alias
cmp mapped/sub/file /local
mkdir copied
pax -rw -s '#file$#item#S' mapped copied
cmp copied/mapped/sub/item /local
cmp copied/mapped/link /local
pax -w -f renamed.tar -s '#^mapped/link$##' -s '#^mapped#bundle#' -s '#^bundle#wrong#' mapped
printf 'RENAME_START\n'
cat renamed.tar
printf 'RENAME_END\n'
printf 'rename pax passed\n'
""".encode()


global_script = b"""set -e
cd /tmp
cat /global.tar >continued.tar
pax -r -f continued.tar
cmp old/a /payload
cmp old/b /local
cmp old/c /payload
pax -r -f /extended.tar
if pax -aw -x ustar -f continued.tar extended; then exit 103; fi
cmp continued.tar /global.tar
pax -auw -f continued.tar old/a extended
mkdir restored
(cd restored && pax -r -f ../continued.tar)
cmp restored/old/a /payload
cmp restored/old/c /payload
cmp restored/extended/path /payload
printf 'GLOBAL_START\n'
cat continued.tar
printf 'GLOBAL_END\n'
printf 'global pax passed\n'
"""


cpio_script = b"""set -e
cd /tmp
cat /input.cpio | pax -r
cmp package/sub/file /payload
cmp package/alias /payload
cmp package/link /payload
pax -w -x cpio -f backup.cpio package
mkdir selected
(cd selected && pax -r -f ../backup.cpio package/alias)
cmp selected/package/alias /payload
rm selected/package/alias
mkdir selected/package/sub
printf 'local\n' >selected/package/sub/file
(cd selected && pax -rk -f ../backup.cpio package)
cmp selected/package/sub/file /local
cmp selected/package/alias /payload
cat backup.cpio >backup-copy.cpio
if pax -aw -x ustar -f backup.cpio package; then exit 102; fi
cmp backup.cpio backup-copy.cpio
pax -aw -f backup.cpio selected
printf 'local\n' >package/alias
cmp package/sub/file /local
pax -f backup.cpio package >/tmp/cpio-list
cmp /tmp/cpio-list /expected-cpio-list
printf 'CPIO_START\n'
cat backup.cpio
printf 'CPIO_END\n'
printf 'cpio passed\n'
"""


def add(archive, name, data=b"", mode=0o644, kind=tarfile.REGTYPE, target="", headers=None):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode, entry.type, entry.linkname = len(data), mode, kind, target
    if headers:
        entry.pax_headers = headers
    archive.addfile(entry, BytesIO(data))


def fixture(fmt, write):
    data = BytesIO()
    with tarfile.open(fileobj=data, mode="w", format=fmt) as archive:
        write(archive)
    return data.getvalue()


payload = b"pax data\x00\n" * 1234
component = "p" * 85 + "/" + "f" * 30
long_name = "é" + "l" * 125
binary_name = "byte-\udcff"
mtime = "-0.125000001"
atime = "456.000000123"


def pax_paths(archive):
    add(archive, "metadata", mode=0o755, kind=tarfile.DIRTYPE)
    add(archive, f"metadata/{long_name}", payload, headers={"mtime": mtime, "atime": atime})
    add(archive, "metadata/link", kind=tarfile.SYMTYPE, target=long_name)
    add(archive, f"metadata/{binary_name}", b"binary name")



def devices(archive):
    for name, kind, major, minor in (
        ("character", tarfile.CHRTYPE, 12, 34),
        ("block", tarfile.BLKTYPE, 7, 1),
    ):
        entry = tarfile.TarInfo(name)
        entry.type, entry.devmajor, entry.devminor = kind, major, minor
        entry.size = 512
        archive.addfile(entry)


def foreign_device(archive):
    entry = tarfile.TarInfo("foreign")
    entry.type, entry.devmajor, entry.devminor, entry.size = tarfile.CHRTYPE, 65536, 7, 512
    archive.addfile(entry)
    add(archive, "foreign-tail", b"local\n")


def updates(archive):
    add(archive, "pick", b"local\n")
    add(archive, "pick", payload, headers={"mtime": "123"})


def forward_link(archive):
    add(archive, "alias", payload, kind=tarfile.LNKTYPE, target="file", headers={"size": str(len(payload))})
    add(archive, "file", payload)


def deletion_input():
    info = tarfile.TarInfo("base")
    info.size = 3
    info.pax_headers = {
        "path": "overridden", "size": str(len(payload)),
        "meta.note": "extended field", "vendor,marker": "comma-delimited option",
    }
    return (
        info.tobuf(tarfile.PAX_FORMAT)
        + payload + b"\0" * (-len(payload) % 512)
        + fixture(tarfile.USTAR_FORMAT, lambda tar: add(tar, "tail", b"local\n"))
    )


def raw_pax_record(key, value):
    body = b" " + key + b"=" + value + b"\n"
    length = len(body) + 1
    while length != len(body) + len(str(length)):
        length = len(body) + len(str(length))
    return str(length).encode() + body


def raw_pax_member(name, data, fields, kind=tarfile.REGTYPE, target=""):
    extended = tarfile.TarInfo("PaxHeaders/raw")
    extended.type = tarfile.XHDTYPE
    records = b"".join(raw_pax_record(key, value) for key, value in fields.items())
    extended.size = len(records)
    member = tarfile.TarInfo(name)
    member.type, member.size, member.linkname = kind, len(data), target
    return (extended.tobuf(tarfile.USTAR_FORMAT) + records + b"\0" * (-len(records) % 512)
            + member.tobuf(tarfile.USTAR_FORMAT) + data + b"\0" * (-len(data) % 512))


def malformed_archive():
    return b"".join((
        raw_pax_member("base", payload, {b"path": b"bad-\xff"}),
        raw_pax_member("base", b"local\n", {b"path": b"nul\0name"}),
        raw_pax_member("sym", b"", {b"linkpath": b"tail\0discard"}, tarfile.SYMTYPE, "tail"),
        fixture(tarfile.USTAR_FORMAT, lambda tar: add(tar, "tail", b"local\n")),
    ))


def tar_records(data, include_extensions=False):
    offset = 0
    size_override = None
    while data[offset:offset + 512] != b"\0" * 512:
        header = tarfile.TarInfo.frombuf(data[offset:offset + 512], "utf-8", "strict")
        start = offset + 512
        size = header.size if header.type == tarfile.XHDTYPE or size_override is None else size_override
        body = data[start:start + size]
        offset = start + size + (-size % 512)
        if header.type == tarfile.XHDTYPE:
            if include_extensions:
                yield header, body, None
            while body:
                length = int(body.split(b" ", 1)[0])
                field = body[:length].split(b" ", 1)[1]
                if field.startswith(b"size="):
                    size_override = int(field[5:])
                body = body[length:]
        else:
            yield header, body, size_override
            size_override = None


def global_pax():
    def global_header(fields):
        return tarfile.TarInfo.create_pax_global_header(fields)

    def member(name, data, fields=None, stored_size=None):
        info = tarfile.TarInfo(name)
        info.uid, info.gid = 12, 13
        info.size = len(data) if stored_size is None else stored_size
        info.pax_headers = fields or {}
        return info.tobuf(tarfile.PAX_FORMAT) + data + b"\0" * (-len(data) % 512)

    return b"".join((
        global_header({"uid": "1234", "gid": "1235", "uname": "other", "mtime": "23.125", "comment": "first"}),
        member("old/a", payload),
        member("old/b", b"local\n", {"uid": "987", "mtime": "", "comment": "local"}),
        global_header({
            "uid": "", "uname": "", "mtime": "40.5", "comment": "second",
            "path": "old/c", "size": str(len(payload)),
        }),
        member("placeholder", payload, stored_size=0),
        b"\0" * 1024,
    ))


def regular(archive):
    add(archive, "tree", mode=0o755, kind=tarfile.DIRTYPE)
    add(archive, "tree/alias", kind=tarfile.LNKTYPE, target="tree/sub/file")
    add(archive, "tree/sub", mode=0o755, kind=tarfile.DIRTYPE)
    add(archive, "tree/sub/file", payload)
    add(archive, "tree/link", kind=tarfile.SYMTYPE, target="sub/file")
    add(archive, "tree/" + component, payload)


def hostile(archive):
    add(archive, "gate", kind=tarfile.SYMTYPE, target="/tmp/outside")
    add(archive, "gate/escaped", b"confined")
    add(archive, "../escaped", b"confined")
    add(archive, "/tmp/outside/escaped", b"confined")
    add(archive, "intact", payload)


def odc(name, mode, ino, data=b"", links=1, mtime=0, rdev=0):
    path = name.encode() + b"\0"
    header = f"070707{0:06o}{ino:06o}{mode:06o}{0:06o}{0:06o}{links:06o}{rdev:06o}{mtime:011o}{len(path):06o}{len(data):011o}"
    return header.encode() + path + data


def input_cpio(work, cpio):
    if cpio:
        package = work / "package"
        (package / "sub").mkdir(parents=True)
        (package / "sub/file").write_bytes(payload)
        (package / "alias").hardlink_to(package / "sub/file")
        (package / "link").symlink_to("sub/file")
        return subprocess.run(
            [cpio, "--quiet", "-o", "-H", "odc"], cwd=work, check=True, capture_output=True,
            input=b"package\npackage/sub\npackage/sub/file\npackage/link\npackage/alias\n",
        ).stdout
    return b"".join((
        odc("package", 0o40755, 1),
        odc("package/sub", 0o40755, 2),
        odc("package/sub/file", 0o100644, 3, payload, links=2),
        odc("package/link", 0o120777, 4, b"sub/file"),
        odc("package/alias", 0o100644, 3, payload, links=2),
        odc("TRAILER!!!", 0, 0),
    ))


def odc_members(data):
    members = {}
    while data:
        assert data[:6] == b"070707"
        fields = tuple(int(data[a:b], 8) for a, b in ((6, 12), (12, 18), (18, 24), (36, 42), (42, 48), (59, 65), (65, 76)))
        start = 76 + fields[-2]
        stop = start + fields[-1]
        name = data[76:start]
        assert name.endswith(b"\0")
        if name == b"TRAILER!!!\0":
            return members
        members[name[:-1]] = (fields, data[start:stop])
        data = data[stop:]
    raise AssertionError("missing cpio trailer")


with TemporaryDirectory() as directory:
    work = Path(directory)
    volume = work / "fixtures.ustar"
    events = work / "uart.events"
    cpio = which("cpio")
    cpio_data = input_cpio(work, cpio)
    cpio_inode = odc_members(cpio_data)[b"package/alias"][0][1]
    progress_tar = fixture(tarfile.USTAR_FORMAT, lambda tar: add(tar, "progress-file", b"local\n"))
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        add(archive, "bin", mode=0o755, kind=tarfile.DIRTYPE)
        for name in ("usr", "usr/share", "usr/share/zoneinfo", "usr/share/zoneinfo/America"):
            add(archive, name, mode=0o755, kind=tarfile.DIRTYPE)
        est = b"TZif" + bytes(16) + pack(">6I", 0, 0, 0, 0, 1, 4)
        est += pack(">iBB", -18000, 0, 0) + b"EST\0"
        add(archive, "usr/share/zoneinfo/America/New_York", est)
        add(archive, "boundary-remote", mode=0o755, kind=tarfile.DIRTYPE)
        add(archive, "boundary-remote/remote", b"other filesystem\n")
        add(archive, "etc", mode=0o755, kind=tarfile.DIRTYPE)
        add(archive, "etc/passwd", b"paxuser:x:123:456:Archive user:/:/bin/sh\n")
        add(archive, "etc/group", b"paxgroup:x:456:\n")
        for name in ("sh", "pax", "cat", "cmp", "mkdir", "printf", "rm", "ln", "head", "mkfifo", "ls"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name, data in {
            "deep-checks": deep_script,
            "checks": script,
            "extended-checks": extended_script,
            "cpio-checks": cpio_script,
            "rename-checks": rename_script,
            "link-checks": link_script,
            "special-link-checks": special_link_script,
            "interactive-checks": interactive_script,
            "header-name-checks": header_name_script,
            "global-options-checks": global_options_script,
            "invalid-checks": invalid_script,
            "malformed.tar": malformed_archive(),
            "unknown-charset.tar": raw_pax_member(
                "base", b"local\n", {b"path": "café".encode(), b"hdrcharset": b"X-LEGACY"},
            ) + b"\0" * 1024,
            "override-defaults": b"old/a:77:cli\nold/b:987:local\n",
            "override-forced": b"old/b:12::forced\n",
            "expected-ownership": b"123:456\n",
            "progress-checks": progress_script,
            "progress-header": progress_tar[:512],
            "progress-tail": progress_tar[512:2048],
            "progress-name-expected": b"progress-file",
            "progress-end-expected": b"|\n",
            "progress-write-expected": b"written\n",
            "progress-copy-expected": b"copied\n",
            "verbose-checks": verbose_script,
            "verbose.tar": fixture(tarfile.PAX_FORMAT, lambda tar: (
                add(tar, "report", b"data", mode=0o640,
                    headers={"uname": "legacy", "gname": "staff", "mtime": "946684800"}),
                add(tar, "alias", kind=tarfile.LNKTYPE, target="report",
                    headers={"mtime": "946684800"}),
                add(tar, "link", kind=tarfile.SYMTYPE, target="report", mode=0o777,
                    headers={"mtime": "946684800"}),
            )),
            "verbose-tar-expected": (
                b"-rw-r----- 1 legacy staff 4 Dec 31  1999 report\n"
                b"-rw-r--r-- 1 0 0 0 Dec 31  1999 alias == report\n"
                b"lrwxrwxrwx 1 0 0 6 Dec 31  1999 link -> report\n"
            ),
            "verbose-localized-expected": "-rw-r----- 1 legacy staff 4 дек. 31  1999 report\n".encode(),
            "time-localized-expected": "дек.|31\n".encode(),
            "time-named-expected": b"1999-12-31 19:00:00 -0500 EST\n",
            "verbose-devices-expected": (
                b"crw-r--r-- 1 0 0 12,34 Dec 31  1999 character\n"
                b"brw-r--r-- 1 0 0 7,1 Dec 31  1999 block\n"
            ),
            "verbose.cpio": (
                odc("report", 0o100640, 1, b"data", links=2, mtime=946684800)
                + odc("alias", 0o100640, 1, b"data", links=2, mtime=946684800)
                + odc("TRAILER!!!", 0, 0)
            ),
            "verbose-cpio-expected": (
                b"-rw-r----- 2 0 0 4 Dec 31  1999 report\n"
                b"-rw-r----- 2 0 0 4 Dec 31  1999 alias == report\n"
            ),
            "verbose-suppressed-expected": b"-rw-r----- 2 0 0 4 Dec 31  1999 alias == report\n",
            "verbose-selected-expected": b"-rw-r----- 2 0 0 4 Dec 31  1999 stage/alias == stage/report\n",
            "atime-checks": atime_script,
            "atime-source.tar": fixture(tarfile.PAX_FORMAT, lambda tar: (
                add(tar, "source", mode=0o755, kind=tarfile.DIRTYPE,
                    headers={"atime": "61.1", "mtime": "50"}),
                add(tar, "source/file", payload, headers={"atime": "62.2", "mtime": "51"}),
                add(tar, "source/link", kind=tarfile.SYMTYPE, target="file",
                    headers={"atime": "63.3", "mtime": "52"}),
            )),
            "atime-expected": (
                b"source 61.100000000 50.000000000\n"
                b"source/file 62.200000000 51.000000000\n"
                b"source/link 63.300000000 52.000000000\n"
            ),
            "update-write-checks": update_archive_script,
            "updated-expected": (
                b"batch/input 10.000000000\nbatch/skip 10.000000000\n"
                b"batch/input 11.000000000\noutside 0.000000000\n"
            ),
            "update-created": b"outside\n",
            "update-selection-checks": update_selection_script,
            "update-before.tar": fixture(tarfile.PAX_FORMAT, lambda tar: (
                add(tar, "batch", mode=0o755, kind=tarfile.DIRTYPE, headers={"mtime": "20"}),
                add(tar, "batch/input", b"local\n", headers={"mtime": "10"}),
                add(tar, "batch/skip", b"local\n", headers={"mtime": "10"}),
            )),
            "update-after.tar": fixture(tarfile.PAX_FORMAT, lambda tar: (
                add(tar, "batch", mode=0o755, kind=tarfile.DIRTYPE, headers={"mtime": "1"}),
                add(tar, "batch/input", payload, headers={"mtime": "11"}),
                add(tar, "batch/skip", payload, headers={"mtime": "9"}),
                add(tar, "outside", payload),
            )),
            "boundary-checks": boundary_script,
            "boundary-expected": b"d cross\n- cross/local\nd cross/mounted\n- cross/imported\n",
            "boundary-separate": b"d cross/mounted\n- cross/mounted/remote\n",
            "mode-checks": modes_script,
            "modes.tar": fixture(tarfile.USTAR_FORMAT, lambda tar: (
                add(tar, "shared", mode=0o1777, kind=tarfile.DIRTYPE),
                add(tar, "prog", b"program", mode=0o6755),
            )),
            "mode-expected": b"1777\n755\n1777\n755\n700\n700\n1777\n",
            "owner-mode-expected": b"6755 123 456\n",
            "time-checks": times_script,
            "time-source.tar": (
                raw_pax_member("early", b"e", {b"atime": b"-0.9999999991", b"mtime": b"-0.0000000001"})
                + raw_pax_member("late", b"l", {b"atime": b"4.1234567899", b"mtime": b"-123.4567890129"})
                + raw_pax_member("integral", b"i", {b"atime": b"-2.0000000000", b"mtime": b"7"})
                + b"\0" * 1024
            ),
            "time-expected": (
                b"early -1.000000000 -0.000000001\n"
                b"late 4.123456789 -123.456789013\n"
                b"integral -2.000000000 7.000000000\n"
            ),
            "time-copy-expected": b"time-copy/early  7.000000000\n",
            "delete-checks": delete_script,
            "filtered.tar": deletion_input(),
            "delete-list": b"base 3  \ntail 6  \n",
            "three": payload[:3],
            "delete-copy-time": b"123.000000000\n",
            "linkdata-checks": linkdata_script,
            "forward-link.tar": fixture(tarfile.PAX_FORMAT, forward_link),
            "empty": b"",
            "filedata-checks": filedata_script,
            "data-fields.cpio": odc("number", 0o100644, 1, b"42")
            + odc("escape", 0o100644, 2, b"\\0141\\n")
            + odc("TRAILER!!!", 0, 0),
            "filedata-prefix": b"[    pax data]package/sub/file\n[    sub/file]package/link\n",
            "filedata-raw": payload + b"\n",
            "filedata-replay": b"pa/p/pax data  \n",
            "filedata-mixed": b"42:42:number/42\n",
            "filedata-escapes": b"a\n\n",
            "filedata-link": b"sub/file|package/link -> sub/item\n",
            "listopt-checks": listopt_script,
            "device-checks": device_script,
            "foreign-device.tar": fixture(tarfile.USTAR_FORMAT, foreign_device),
            "foreign-device-list": b"c 65536,7 foreign\n",
            "devices.cpio": odc("small", 0o20640, 4, links=2, rdev=0x10201)
            + odc("small-link", 0o20640, 4, links=2, rdev=0x10201)
            + odc("TRAILER!!!", 0, 0),
            "list-fields": f"{len(payload):05d}\t-\t1970-01-01\ttree/sub/file\n".encode(),
            "list-paths": f"tree/sub/file\ntree/{component}\n".encode(),
            "list-links": b"tree/link -> sub/file| |0|%\n",
            "devices.tar": fixture(tarfile.USTAR_FORMAT, devices),
            "list-devices": b"c 12,34 character\nb 7,1 block\n",
            "list-global": b"old/c:placeholder:second:12:40.5\n",
            "list-cpio": f"070707 {cpio_inode:x} 2 {len(payload)} package/alias\n".encode(),
            "tty-control.tar": fixture(tarfile.USTAR_FORMAT, lambda tar: add(tar, "embed\x1btest", b"x")),
            "expected-substitution": b"stage/tree/sub/file\n",
            "expected-global-substitution": b"tre_e_/sub/file_\n",
            "expected-utf8-delimiter": b"other/sub/file\n",
            "updates.tar": fixture(tarfile.PAX_FORMAT, updates),
            "global-checks": global_script,
            "global.tar": global_pax(),
            "input.cpio": cpio_data,
            "expected-cpio-list": b"package\npackage/sub\npackage/sub/file\npackage/link\npackage/alias\n",
            "input.tar": fixture(tarfile.USTAR_FORMAT, regular),
            "hostile.tar": fixture(tarfile.USTAR_FORMAT, hostile),
            "pax-paths.tar": fixture(tarfile.PAX_FORMAT, pax_paths),
            "truncated.tar": fixture(tarfile.USTAR_FORMAT, lambda tar: add(
                tar, "truncated-file", payload,
            ))[:1024],
            "extended.tar": fixture(tarfile.PAX_FORMAT, lambda tar: add(
                tar, "fallback", payload, headers={"path": "extended/path", "mtime": "123.25"},
            )),
            "local": b"local\n",
            "payload": payload,
            "directory-only": b"tree/\n",
            "selected": ("tree/\ntree/alias\ntree/sub/\ntree/sub/file\ntree/link\ntree/" + component + "\n").encode(),
            "appended": b"extended\nextended/path\n",
        }.items():
            add(archive, name, data)
    def run(image, test, responses=b""):
        commands = f"sh /{test}\n".encode() + responses + b"exit\n"
        events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
        result = subprocess.run(
            [emulator, "run", image, "850000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=90,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout[:2000])
        return result.stdout

    for image in direct, ninep:
        deep = run(image, "deep-checks")
        assert deep == b"$ sh /deep-checks\ndeep pax passed\n$ exit\nconsole: stopped\n", (image, deep)
        links = run(image, "special-link-checks")
        for fmt in (b"ustar", b"pax", b"cpio"):
            _, marker, remainder = links.partition(b"FORMAT " + fmt + b"\n")
            assert marker, (image, fmt, links[:1000])
            contents, end, links = remainder.partition(b"END FORMAT\n")
            assert end, (image, fmt, remainder[:1000])
            if fmt == b"cpio":
                members = odc_members(contents)
                sym, sym_data = members[b"source/sym"]
                sym_link, sym_link_data = members[b"source/sym-link"]
                pipe, pipe_data = members[b"source/pipe"]
                pipe_link, pipe_link_data = members[b"source/pipe-link"]
                assert sym[:4] == sym_link[:4] and sym[3] == 2
                assert pipe[:4] == pipe_link[:4] and pipe[3] == 2
                assert sym_data == sym_link_data == b"missing-target"
                assert pipe_data == pipe_link_data == b""
            else:
                with tarfile.open(fileobj=BytesIO(contents)) as archive:
                    symlink = archive.getmember("source/sym")
                    assert symlink.issym() and symlink.linkname == "missing-target"
                    assert archive.getmember("source/pipe").isfifo()
                    for name in ("sym", "pipe"):
                        alias = archive.getmember(f"source/{name}-link")
                        assert alias.islnk() and alias.linkname == f"source/{name}" and alias.size == 0
        assert links == b"special hard links passed\n$ exit\nconsole: stopped\n", (image, links)

        before, mark, listing = run(image, "device-checks").partition(b"DEVICE_LS\n")
        assert mark and b"cannot write archive member" in before, (image, before)
        listing, mark, archives = listing.partition(b"DEVICE_TAR\n")
        assert mark and b"7,1 " in listing and b"12,34 " in listing, (image, listing)
        tar_data, mark, device_cpio = archives.partition(b"DEVICE_CPIO\n")
        assert mark, image
        device_cpio, mark, after = device_cpio.partition(b"DEVICES_END\n")
        assert mark and after == b"$ exit\nconsole: stopped\n", (image, after)
        with tarfile.open(fileobj=BytesIO(tar_data)) as tar:
            members = tar.getmembers()
            block = next(member for member in members if member.isblk())
            char = next(member for member in members if member.ischr())
            alias = next(member for member in members if member.islnk())
            assert (block.devmajor, block.devminor, block.size) == (7, 1, 0)
            assert (char.devmajor, char.devminor, char.size) == (12, 34, 0)
            assert alias.linkname == char.name
        members = odc_members(device_cpio)
        c0, d0 = members[b"cpio-copy/small"]
        c1, d1 = members[b"cpio-copy/small-link"]
        assert c0[:5] == c1[:5] and c0[2:5] == (0o20640, 2, 0x10201) and d0 == d1 == b""

        before, separator, data = run(image, "checks").partition(b"ARCHIVE_START\n")
        assert separator and b"cannot open destination directory" in before, (image, before[:2000])
        assert before.count(b"unsafe archive pathname") == 2, (image, before[:2000])
        archive, separator, after = data.partition(b"ARCHIVE_END\n")
        assert separator and after == b"pax passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        with tarfile.open(fileobj=BytesIO(archive)) as tar:
            assert tar.getmember("tree/link").linkname == "sub/file"
            assert tar.getmember("tree/alias").islnk() or tar.getmember("tree/sub/file").islnk()
            assert tar.extractfile("tree/sub/file").read() == b"local\n"
            assert tar.extractfile("tree/" + component).read() == payload
            assert tar.extractfile("extended/path").read() == payload

        before, separator, data = run(image, "extended-checks").partition(b"PAX_START\n")
        assert separator and before.count(b"append format does not match archive") == 2, (image, before[:2000])
        extended, separator, after = data.partition(b"PAX_END\n")
        assert separator and after == b"extended pax passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        with tarfile.open(fileobj=BytesIO(extended)) as tar:
            long_path = f"metadata/{long_name}"
            member = tar.getmember(long_path)
            assert member.pax_headers["mtime"] == mtime, (image, member.pax_headers)
            assert member.pax_headers["atime"] == atime, (image, member.pax_headers)
            assert tar.getmember("metadata/link").linkname == long_name
            assert tar.extractfile(long_path).read() == payload
            assert tar.extractfile("extended/path").read() == payload
            assert tar.getmember("extended/path").pax_headers["mtime"] == "123.250000000"
            binary = tar.getmember(f"metadata/{binary_name}")
            assert binary.pax_headers["hdrcharset"] == "BINARY"
            assert tar.extractfile(binary).read() == b"binary name"

        invalid = run(image, "invalid-checks", b"new-file\nnew-null\ntail\n")
        assert invalid.endswith(b"invalid options passed\n$ exit\nconsole: stopped\n"), (image, invalid[:2000])
        assert b"invalid archive pathname encoding or length" in invalid, (image, invalid[:2000])
        assert b"replace link target tail\\x00discard? " in invalid, (image, invalid[:2000])

        before, separator, data = run(image, "global-options-checks").partition(b"GLOBAL_INITIAL_START\n")
        assert separator and b"cannot write archive member" in before, (image, before[:2000])
        initial, separator, data = data.partition(b"GLOBAL_OPTIONS_START\n")
        assert separator, image
        first = next(tar_records(initial, include_extensions=True))[0]
        assert first.type == tarfile.XGLTYPE and first.name.startswith("meta/") and first.name.endswith("-%-1")
        assert first.name.removeprefix("meta/").removesuffix("-%-1").isdecimal()
        configured, separator, after = data.partition(b"GLOBAL_OPTIONS_END\n")
        assert separator and after == b"global options passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        with tarfile.open(fileobj=BytesIO(configured)) as tar:
            picked, local, extra = tar.getmembers()
            assert (picked.name, picked.uid, picked.mtime, picked.pax_headers["comment"]) == ("picked", 321, 17.25, "group")
            assert (local.name, local.uid, local.mtime, local.pax_headers["vendor.note"]) == ("local", 321, 17.25, "local")
            assert (extra.name, extra.uid, extra.pax_headers["comment"]) == ("additional", 9, "append")
            assert "vendor.note" not in extra.pax_headers
            assert tar.extractfile(picked).read() == payload
        global_headers = [header.name for header, _, _ in tar_records(configured, include_extensions=True)
                          if header.type == tarfile.XGLTYPE]
        assert len(global_headers) == 1
        assert global_headers[0].startswith("/var/pax/GlobalHead.") and global_headers[0].endswith(".1")

        before, separator, data = run(image, "header-name-checks").partition(b"HEADER_NAME_START\n")
        assert separator and b"exthdr.name requires" in before, (image, before[:2000])
        named, separator, after = data.partition(b"HEADER_NAME_END\n")
        assert separator and after == b"header names passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        headers = [(header.name, body) for header, body, _ in tar_records(named, include_extensions=True)
                   if header.type == tarfile.XHDTYPE]
        first, second, third = headers
        pid = first[0].removeprefix("renamed/meta,%-").removesuffix("-path")
        assert pid.isdecimal() and int(pid) > 0
        assert second[0] == f"./meta,%-{pid}-local"
        assert third[0] == "служба/another" and b" path=another\n" in third[1]
        with tarfile.open(fileobj=BytesIO(named)) as tar:
            assert tar.getnames() == ["renamed/path", "local", "another"]
            assert tar.extractfile("renamed/path").read() == payload
            assert tar.extractfile("another").read() == b"local\n"
        if host_tar := which("tar"):
            result = subprocess.run([host_tar, "-tf", "-"], input=named, capture_output=True, check=True)
            assert result.stdout.splitlines() == [b"renamed/path", b"local", b"another"]

        archive_progress = run(image, "progress-checks")
        assert archive_progress.endswith(b"archive progress passed\n$ exit\nconsole: stopped\n"), (image, archive_progress[:2000])

        archive_verbose = run(image, "verbose-checks")
        assert archive_verbose.endswith(b"archive verbose listing passed\n$ exit\nconsole: stopped\n"), (image, archive_verbose[:2000])

        archive_atime = run(image, "atime-checks")
        assert b"\nsource/file\npax: source/file: cannot write archive member" in archive_atime, (image, archive_atime[:2000])
        assert archive_atime.endswith(b"archive access times passed\n$ exit\nconsole: stopped\n"), (image, archive_atime[:2000])

        archive_update = run(image, "update-write-checks")
        assert b"missing: cannot stat source member" in archive_update, (image, archive_update[:2000])
        assert archive_update.endswith(b"archive update write passed\n$ exit\nconsole: stopped\n"), (image, archive_update[:2000])

        archive_selection = run(image, "update-selection-checks")
        assert b"missing: pattern did not match" in archive_selection, (image, archive_selection[:2000])
        assert archive_selection.endswith(b"archive update selection passed\n$ exit\nconsole: stopped\n"), (image, archive_selection[:2000])

        archive_boundary = run(image, "boundary-checks")
        assert archive_boundary.endswith(b"archive boundary passed\n$ exit\nconsole: stopped\n"), (image, archive_boundary[:2000])

        archive_modes = run(image, "mode-checks")
        assert archive_modes.endswith(b"archive modes passed\n$ exit\nconsole: stopped\n"), (image, archive_modes[:2000])

        archive_times = run(image, "time-checks")
        assert archive_times.count(b"times requires") == 2, (image, archive_times[:2000])
        assert archive_times.endswith(b"archive times passed\n$ exit\nconsole: stopped\n"), (image, archive_times[:2000])

        before, separator, data = run(image, "delete-checks").partition(b"DELETE_START\n")
        assert separator and b"cannot write archive member" in before, (image, before[:2000])
        filtered, separator, data = data.partition(b"FRACTIONAL_START\n")
        assert separator, image
        fractional, separator, after = data.partition(b"DELETE_END\n")
        assert separator and after == b"delete passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        with tarfile.open(fileobj=BytesIO(filtered)) as tar:
            member = tar.getmember("extended/path")
            assert member.mtime == 123 and not member.pax_headers
        with tarfile.open(fileobj=BytesIO(fractional)) as tar:
            member = tar.getmember("extended/path")
            assert member.mtime == 123.25 and "atime" not in member.pax_headers

        before, separator, data = run(image, "linkdata-checks").partition(b"LINKDATA_START\n")
        assert separator and b"linkdata requires" in before, (image, before[:2000])
        linked_data, separator, after = data.partition(b"LINKDATA_END\n")
        assert separator and after == b"linkdata passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        records = {header.name: (header, body, size) for header, body, size in tar_records(linked_data)}
        for name in ("src/alias0", "src/alias1"):
            header, body, size = records[name]
            assert header.islnk() and header.linkname == "src/file" and body == payload and size == len(payload)
        header, body, size = records["src/empty-alias"]
        assert header.islnk() and header.linkname == "src/empty" and body == b"" and size == 0
        assert records["local"][1] == b"local\n"
        if host_tar := which("tar"):
            result = subprocess.run([host_tar, "-tf", "-"], input=linked_data, capture_output=True, check=True)
            assert result.stdout.splitlines() == [name.encode() for name in records]

        listing = run(image, "listopt-checks")
        assert b"invalid listopt format" in listing, (image, listing[:2000])
        assert listing.endswith(b"listopt passed\n$ exit\nconsole: stopped\n"), (image, listing[:2000])

        data_listing = run(image, "filedata-checks")
        assert data_listing.endswith(b"filedata passed\n$ exit\nconsole: stopped\n"), (image, data_listing[:2000])

        responses = b"renamed\n\n\n.\nlinked-file\n.\n copy name\n\x04"
        before, separator, data = run(image, "interactive-checks", responses).partition(b"INTERACTIVE_START\n")
        assert separator and b"rename changed/sub/file? " in before, (image, before[:2000])
        assert b"rename changed/link? " in before and b"end of input while renaming" in before, (image, before[:2000])
        assert b"rename embed\\x1btest? " in before and b"embed\x1btest" not in before, (image, before[:2000])
        interactive, separator, after = data.partition(b"INTERACTIVE_END\n")
        assert separator and after == b"interactive pax passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        with tarfile.open(fileobj=BytesIO(interactive)) as tar:
            assert tar.getnames() == ["linked-file", "alias"]
            assert tar.getmember("alias").islnk()
            assert tar.getmember("alias").linkname == "linked-file"
            assert tar.extractfile("alias").read() == payload

        before, separator, data = run(image, "link-checks").partition(b"LINK_START\n")
        assert separator and b"-l requires copy mode" in before, (image, before[:2000])
        linked, separator, after = data.partition(b"LINK_END\n")
        assert separator and after == b"linked pax passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        with tarfile.open(fileobj=BytesIO(linked)) as tar:
            assert tar.getmember("linked/source/sym").linkname == "file"
            assert tar.getmember("linked/source/sym").issym()
            assert tar.extractfile("referred/source/sym").read() == b"local\n"
            assert tar.extractfile("followed/source/sym").read() == b"local\n"

        before, separator, data = run(image, "rename-checks").partition(b"RENAME_START\n")
        assert separator and b"tree/sub/file >> stage/tree/sub/file" in before, (image, before[:2000])
        assert b"invalid pathname substitution" in before and b"unsafe archive pathname" in before, (image, before[:2000])
        renamed, separator, after = data.partition(b"RENAME_END\n")
        assert separator and after == b"rename pax passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        with tarfile.open(fileobj=BytesIO(renamed)) as tar:
            assert all(member.name == "bundle" or member.name.startswith("bundle/") for member in tar)
            assert "bundle/link" not in tar.getnames()
            assert tar.getmember("bundle/alias").islnk() or tar.getmember("bundle/sub/file").islnk()
            assert tar.extractfile("bundle/alias").read() == tar.extractfile("bundle/sub/file").read() == b"local\n"

        before, separator, data = run(image, "global-checks").partition(b"GLOBAL_START\n")
        assert separator and b"append format does not match archive" in before, (image, before[:2000])
        continued, separator, after = data.partition(b"GLOBAL_END\n")
        assert separator and after == b"global pax passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        with tarfile.open(fileobj=BytesIO(continued)) as tar:
            assert tar.getnames() == ["old/a", "old/b", "old/c", "extended", "extended/path"]
            a, b, c, _, new = tar.getmembers()
            assert (a.uid, a.gid, a.uname, a.mtime, a.pax_headers["comment"]) == (1234, 1235, "other", 23.125, "first")
            assert (b.uid, b.gid, b.uname, b.mtime, b.pax_headers["comment"]) == (987, 1235, "other", 0, "local")
            assert (c.uid, c.gid, c.uname, c.mtime, c.pax_headers["comment"]) == (12, 1235, "", 40.5, "second")
            assert (new.uid, new.gid, new.uname, new.mtime) == (0, 0, "", 123.25)
            assert "comment" not in new.pax_headers
            assert tar.extractfile(a).read() == tar.extractfile(c).read() == tar.extractfile(new).read() == payload
        if host_tar := which("tar"):
            result = subprocess.run([host_tar, "-tf", "-"], input=continued, capture_output=True, check=True)
            assert result.stdout.splitlines() == [b"old/a", b"old/b", b"old/c", b"extended", b"extended/path"]

        before, separator, data = run(image, "cpio-checks").partition(b"CPIO_START\n")
        assert separator and b"append format does not match archive" in before, (image, before[:2000])
        encoded, separator, after = data.partition(b"CPIO_END\n")
        assert separator and after == b"cpio passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        members = odc_members(encoded)
        assert members[b"package/sub/file"][1] == members[b"package/alias"][1] == payload
        assert members[b"package/sub/file"][0][:2] == members[b"package/alias"][0][:2]
        assert members[b"package/link"][1] == b"sub/file"
        assert members[b"selected/package/alias"][1] == payload
        if cpio:
            with TemporaryDirectory() as restored:
                subprocess.run([cpio, "--quiet", "-idm"], cwd=restored, input=encoded, capture_output=True, check=True)
                root = Path(restored)
                assert (root / "package/sub/file").samefile(root / "package/alias")
                assert (root / "package/link").read_bytes() == payload

print("pax passed USTAR, PAX and portable ASCII CPIO archive exchange, copy and confined extraction in both guest profiles")
