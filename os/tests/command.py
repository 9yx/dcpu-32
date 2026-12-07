"""Verify command search and function suppression in both guest profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, binaries, *images = sys.argv[1:]
bins = Path(binaries)
checks = br"""echo() { printf 'function:%s\n' "$1"; }
echo direct
command -v echo
command -V echo
command -- echo bypass
command command echo nested
command echo pipe | cat
command eval 'command echo eval-pipe' | cat
command -v printf
command -V pwd
command -V export
command -v if
type if export echo pwd printf type
PATH=/missing type printf pwd
printf 'type-miss=%s\n' "$?"
command -v type
saved_path=$PATH
PATH=/tmp:/tools:/bin
hash report pwd
hash
printf '/bin/printf "first\\n"\n' >/tmp/report
chmod +x /tmp/report
command -v report
report
PATH=/tmp:/bin report
printf 'capture=<%s>\n' "$(report)"
(hash -r; report)
report
PATH="$PATH"
hash
report
hash report
chmod 644 /tmp/report
report
hash -r
hash
sh -h -c '
    PATH=/tmp:/tools:/bin
    /bin/printf "hash-flags=<%s>\n" "$-"
    /bin/chmod 755 /tmp/report
    report
    hash
    /bin/chmod 644 /tmp/report
    report
    PATH=/tools:/bin
    hash
    PATH=/tmp:/bin command -v report >/dev/null || /bin/printf "hash-scoped-miss\n"
    command report
    hash
    set +h
    hash -r
    report
    hash
    /bin/printf "hash-disabled=<%s>\n" "$-"
    set -h
    PATH=/hash-loop:/tools:/bin
    report
    /bin/printf "hash-search-error=%s\n" "$?"
'
PATH=$saved_path
PATH=/missing command -v printf
printf 'query-miss=%s\n' "$?"
PATH=/missing command -pv printf
PATH=/missing command -p echo standard
PATH=/missing MARK=value command -p report
PATH=/missing command -p command -v printf
PATH=/missing MARK=nested command -p command -- report
PATH=/missing command -p command command printf 'nested default path\n' | cat
cd /tools
PATH=.:/bin command -v report
command /blocked
printf 'permission=%s\n' "$?"
command missing
printf 'missing=%s\n' "$?"
command exec /missing
printf 'exec=%s\n' "$?"
command . /missing
printf 'source=%s\n' "$?"
outer_path=$PATH
VALUE=outer
PATH=/tools VALUE=temporary command . source-scope
printf 'source-scope=<%s>:<%s>:<%s>\n' "$VALUE" "$SOURCED" "$CHILD_VALUE"
PATH=/tools VALUE=via-p command -p . source-scope
printf 'source-default=<%s>:<%s>\n' "$VALUE" "$SOURCED"
VALUE=temporary command eval '/bin/printf "eval-scope=<%s>\n" "$VALUE"; VALUE=nested command eval '\''/bin/printf "nested=<%s>\n" "$VALUE"'\''; EVALUATED=$VALUE; unset VALUE'
printf 'eval-restored=<%s>:<%s>\n' "$VALUE" "$EVALUATED"
test "$PATH" = "$outer_path" || exit 81
command exec >/tmp/partial 2>/missing/partial
printf 'redirect-rollback=%s\n' "$?"
SOURCE='with spaces'
command -p export VALUE=$SOURCE
printf 'value=<%s>\n' "$VALUE"
sh /redirect
cat /tmp/redirect
set -- kept
MARK_Z="a'b"
MARK_A=
export MARK_UNSET
command set >&-
printf 'variables-closed=%s\n' "$?"
set >/tmp/variables
while IFS= read -r line; do
    case "$line" in MARK_*) printf '%s\n' "$line";; esac
done </tmp/variables
unset MARK_A MARK_Z
. /tmp/variables
printf 'restored=<%s>:<%s>\n' "${MARK_A-missing}" "$MARK_Z"
MARK_Z=temporary command set >/tmp/shadow
. /tmp/shadow
printf 'shadow=<%s>\n' "$MARK_Z"
set -C -o pipefail
set +o >/tmp/options
set +C -f +o pipefail
. /tmp/options
set -o
printf 'argument=%s\n' "$1"
command set +o >&-
printf 'closed=%s\n' "$?"
sh -C -c 'printf lost >/tmp/redirect; printf "guarded=%s\n" "$?"'
printf 'preserved=<%s>\n' "$(cat /tmp/redirect)"
sh -o noclobber -c 'printf forced >|/tmp/redirect'
printf 'forced=<%s>\n' "$(cat /tmp/redirect)"
sh -C +o noclobber -c 'printf named >/tmp/redirect'
printf 'named=<%s>\n' "$(cat /tmp/redirect)"
sh -o noclobber +C -c 'printf short >/tmp/redirect'
printf 'short=<%s>\n' "$(cat /tmp/redirect)"
set -C
printf discarded >/dev/null
printf 'null=%s\n' "$?"
ln -s /tmp/redirect /tmp/alias
printf lost >/tmp/alias
printf 'link=%s content=<%s>\n' "$?" "$(cat /tmp/redirect)"
mkfifo /tmp/channel
cat /tmp/channel >/tmp/received &
reader=$!
if printf through >/tmp/channel; then
    wait "$reader"
    printf 'fifo=<%s>\n' "$(cat /tmp/received)"
else
    kill "$reader"
    wait "$reader"
fi
sh -fC -c 'saved=$-; set +Cf; printf "off=<%s>\n" "$-"; set "-$saved" -- -operand; printf "restored=<%s> arg=<%s>\n" "$-" "$1"'
sh -Cf +fC -c 'printf "startup=<%s>\n" "$-"'
sh -mc 'printf "monitor:start=<%s>\n" "$-"
job-probe self-stop
printf "monitor:stop=%s\n" "$?"
jobs -p >/tmp/options
read group </tmp/options
test "$group" -gt 1 && printf "monitor:group\n"
fg >/dev/null
printf "monitor:fg=%s\n" "$?"
set +o monitor
printf "monitor:off=<%s>\n" "$-"' </dev/null 2>/dev/null
sh -n /syntax-check
printf 'valid=%s\n' "$?"
sh /many-operands
sh -n /long-source && sh /long-source
sh -o noexec -s </syntax-error
printf 'invalid=%s\n' "$?"
sh -n -c 'printf lost >/tmp/noexec; exit 19'
printf 'string=%s\n' "$?"
test -f /tmp/noexec
printf 'file-present=%s\n' "$?"
sh -n +o noexec -c 'exit 19'
printf 'execute=%s\n' "$?"
sh - -local argument </input-line
sh - </stdin-script
sh -s -- -local </stdin-script
printf 'job-probe stdin-flags\n' | { job-probe nonblock-stdin; sh -s; job-probe stdin-flags; }
{ job-probe nonblock-stdin; sh -c 'job-probe stdin-flags'; job-probe stdin-flags; } </input-line
{ job-probe nonblock-stdin; sh -c 'job-probe stdin-flags'; job-probe stdin-flags; } </dev/tty
sh -c 'exit 13' 0<&-
printf 'closed-input=%s\n' "$?"
sh -s 0<&-
printf 'input-error=%s\n' "$?"
sh -i -s 0<&-
printf 'interactive-input-error=%s\n' "$?"
sh -i -o ignoreeof </dev/null >/dev/null 2>/dev/null
printf 'ignoreeof:redirected=%s\n' "$?"
printf '%s\n' 'trap '\''printf "exit-trap=%s\n" "$?"'\'' EXIT' 'exec 0<&-' 'printf unreachable' | sh -s
printf 'trapped-input-error=%s\n' "$?"
sh -i </prompt-input >/tmp/prompt-out 2>/tmp/prompts
cat /tmp/prompt-out
cat /tmp/prompts
printf '\n'
sh -i </read-script >/tmp/read-out 2>/tmp/read-prompts
cat /tmp/read-out /tmp/read-prompts
printf '\n'
sh -i </long-prompt 2>|/tmp/prompts
wc -c </tmp/prompts
ENV='/env files/session rc' sh -i </env-basic 2>/dev/null
STARTUP_DIR='/env files' ENV_CASE_SKIP= ENV='${ENV_CASE_SKIP:+""" + b"x" * 2048 + br"""}${STARTUP_DIR}/session rc' sh -i -s argument </env-input 2>/dev/null
ENV='/env files/session rc' sh -s -i </env-basic 2>/dev/null
ENV='/env files/session rc' sh -ic 'printf "env:command=<%s>\n" "$ENV_MARK"' 2>/dev/null
ENV='/env files/session rc' sh -c -i 'printf "env:after-c=<%s>\n" "$ENV_MARK"' 2>/dev/null
ENV='/env files/session rc' sh -c 'printf "env:noninteractive=<%s>\n" "${ENV_MARK-unset}"'
ENV='/absent-source' sh -ic 'printf "env:missing=<%s>\n" "${ENV_MARK-unset}"' 2>/dev/null
ENV='${ENV_SIDE_EFFECT:=/env files}/session rc' /bin/sh-euid -ic 'printf "env:uid=<%s>:%s\n" "${ENV_SIDE_EFFECT-unset}" "$(id -u)"' 2>/dev/null
ENV='${ENV_SIDE_EFFECT:=/env files}/session rc' /bin/sh-egid -ic 'printf "env:gid=<%s>:%s\n" "${ENV_SIDE_EFFECT-unset}" "$(id -g)"' 2>/dev/null
ENV=/env-exit sh -ic 'printf "env:unreachable\n"' 2>/dev/null
printf 'env:exit=%s\n' "$?"
PS1='' ENV=/env-tty sh -s
sh -ic 'kill -QUIT "$$"; kill -TERM "$$"; printf "signal:interactive\n"' 2>/dev/null
sh -ic 'trap "echo signal:trapped" TERM; kill -TERM "$$"; trap - TERM; kill -TERM "$$"; printf "signal:reset\n"' 2>/dev/null
sh -ic 'sh -c '\''kill -TERM "$$"; exit 91'\''; printf "signal:child=%s\n" "$?"' 2>/dev/null
sh -ic 'exec sh -c '\''kill -QUIT "$$"; exit 91'\''' 2>/dev/null
printf 'signal:exec=%s\n' "$?"
sh -ic 'trap "" TERM; exec sh -c '\''kill -TERM "$$"; exit 19'\''' 2>/dev/null
printf 'signal:explicit=%s\n' "$?"
sh -ic 'exec /missing; status=$?; kill -TERM "$$"; printf "signal:exec-failed=%s\n" "$status"' 2>/dev/null
sh -ic 'kill -INT "$$" && printf "interrupt:interactive\n"; trap "echo interrupt:trapped" INT; kill -INT "$$"; trap - INT; kill -INT "$$" && printf "interrupt:reset\n"' 2>/dev/null
sh -ic 'sh -c '\''kill -INT "$$"; exit 91'\''; printf "interrupt:child=%s\n" "$?"' 2>/dev/null
alias greet='printf "alias=<%s>\n" ' recipient=guest
greet recipient
greet 'recipient'
alias pipeline='printf "alias-pipe\n" | cat'
pipeline
alias fileout='printf "alias-redirection\n" >| /tmp/options'
fileout
cat /tmp/options
alias begin='if true; then'
begin printf 'alias-compound\n'; fi
alias report_alias='printf alias-capture'
printf 'capture=<%s>\n' "$(report_alias)"
snapshot_alias() { report_alias; }
alias report_alias='printf updated'
printf 'definition=<%s>\n' "$(snapshot_alias)"
printf 'backquote=<%s>\n' "`report_alias`"
alias_cycle() { printf 'alias-recursion\n'; }
alias alias_cycle=alias_next alias_next=alias_cycle
alias_cycle
command -v recipient
alias recipient
(unalias recipient; alias recipient >/dev/null 2>&1)
printf 'subshell-alias=%s\n' "$?"
sh -c 'alias recipient' >/dev/null 2>&1
printf 'new-shell-alias=%s\n' "$?"
greet recipient
unalias -a
alias recipient >/dev/null 2>&1
printf 'removed-alias=%s\n' "$?"
eval 'alias eval_if="if true; then"
eval_if printf "eval-alias\n"; fi
unalias eval_if'
command eval 'EVAL_BEFORE=kept
EVAL_INCOMPLETE=changed; if true; then' 2>/dev/null
printf 'eval-boundary=%s:%s:%s\n' "$?" "${EVAL_BEFORE-unset}" "${EVAL_INCOMPLETE-unset}"
sh -c 'eval "printf previous; if true; then"; printf unreachable' >/dev/null 2>&1
printf 'eval-fatal=%s\n' "$?"
sh -c "command eval 'exit 41
if true; then'" >/dev/null 2>&1
printf 'eval-exit=%s\n' "$?"
"""
expected = b"""$ sh /checks
function:direct
echo
echo is a shell function
bypass
nested
pipe
eval-pipe
/bin/printf
pwd is a shell builtin
export is a special shell builtin
if
if is a reserved word
export is a special shell builtin
echo is a shell function
pwd is a shell builtin
printf is an executable at /bin/printf
type is a shell builtin
type: printf: not found
pwd is a shell builtin
type-miss=1
type
/tools/report
/tools/report
environment=/tmp:/tools:/bin:
first
capture=<environment=/tmp:/tools:/bin:>
first
environment=/tmp:/tools:/bin:
first
environment=/tmp:/tools:/bin:
hash-flags=<h>
first
/tmp/report
environment=/tmp:/tools:/bin:
hash-scoped-miss
environment=/tools:/bin:
/tools/report
environment=/tools:/bin:
hash-disabled=<>
sh: report: cannot execute
hash-search-error=126
query-miss=1
/bin/printf
standard
environment=/missing:value
/bin/printf
environment=/missing:nested
nested default path
/tools/./report
sh: /blocked: cannot execute
permission=126
sh: missing: not found
missing=127
sh: /missing: not found
exec=127
.: /missing: cannot open source file
source=1
source-scope=<outer>:<temporary:/tools>:<temporary>
source-default=<outer>:<via-p:/tools>
eval-scope=<temporary>
nested=<nested>
eval-restored=<outer>:<temporary>
sh: /missing/partial: cannot open output
redirect-rollback=1
value=<with spaces>
redirected
set: cannot write variable list
variables-closed=1
MARK_A=''
MARK_Z='a'\\''b'
restored=<>:<a'b>
shadow=<temporary>
set -o noclobber
set +o noglob
set +o noexec
set -o pipefail
set +o errexit
set +o nounset
set +o monitor
set +o ignoreeof
set +o nolog
set +o hashall
set +o vi
set +o notify
set +o allexport
set +o verbose
set +o xtrace
argument=kept
set: cannot write options
closed=1
sh: /tmp/redirect: cannot open output
guarded=1
preserved=<redirected>
forced=<forced>
named=<named>
short=<short>
null=0
sh: /tmp/alias: cannot open output
link=1 content=<short>
fifo=<through>
off=<>
restored=<Cf> arg=<-operand>
startup=<>
monitor:start=<m>
monitor:stop=144
monitor:group
monitor:fg=0
monitor:off=<>
valid=0
many-getopts=0:r:tail:3
many-read=0:w0:w68:w69 remainder
many-assignment-scope=temporary:temporary
many-assignments=v0:v69
long-line
long-function
8193
14339
/
long-words=66000:/here-value:/here-valu?
2048
for-literal=2048
for-expanded=4097
for-expanded=/here-value
for-expanded=/here-valu?
for-expanded=4097
case-lazy=0
for-positional=4097
here-count=0
long-delimiter=$literal
eval-long=4097:yes
/
/tools
sh: syntax error: unexpected end of input
eval-invalid=2:yes
eval-no-side-effect=0
/tools
many-redirects=0
redirect-order=0
sh: /missing/many-redirects: cannot open output
long-redirect-rollback=1
ordered-data
sh: syntax error: unexpected end of input
invalid=2
string=0
file-present=1
execute=19
file=<-local> arg=<argument> input=<payload>
stdin=<>
stdin=<-local>
blocking
blocking
nonblocking
nonblocking
blocking
blocking
closed-input=13
sh: cannot read commands
input-error=128
$ sh: cannot read commands
interactive-input-error=128
ignoreeof:redirected=0
sh: cannot read commands
exit-trap=128
trapped-input-error=128
first
second
$ [one:0] [one:1] [two:0] more-two> [two:0] $(printf injected)$\x20
input\\
tail
inputtail outer
$ more-local>\x20
10253
env:init
env:input=<ready>
env:init
env:body=<ready>:argument:7
env:function=ready
env:init
env:input=<ready>
env:init
env:command=<ready>
env:init
env:after-c=<ready>
env:noninteractive=<unset>
env:missing=<unset>
env:uid=<unset>:1001
env:gid=<unset>:42
env:exit=23
env:tty=<im>
signal:interactive
signal:trapped
signal:reset
signal:child=143
signal:exec=131
signal:explicit=19
signal:exec-failed=127
interrupt:interactive
interrupt:trapped
interrupt:reset
interrupt:child=130
alias=<guest>
alias=<recipient>
alias-pipe
alias-redirection
alias-compound
capture=<alias-capture>
definition=<alias-capture>
backquote=<updated>
alias-recursion
alias recipient='guest'
recipient='guest'
subshell-alias=1
new-shell-alias=1
alias=<guest>
removed-alias=1
eval-alias
eval-boundary=2:kept:unset
eval-fatal=2
eval-exit=41
$ exit 0
console: stopped
"""

# A background read from the controlling terminal fails with EIO when SIGTTIN is ignored.
dot_error = br"""sh -c 'trap "" TTIN; command . /dev/tty; printf "dot-recovered=%s\n" "$?"' >/tmp/dot-recovered 2>&1 &
wait "$!"
sh -c 'trap "" TTIN; . /dev/tty; printf "unexpected-dot-command\n"' >/tmp/dot-fatal 2>&1 &
wait "$!"
printf 'fatal-dot=%s\n' "$?"
cat /tmp/dot-recovered /tmp/dot-fatal
exit 0
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "command.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for name in ("bin", "usr", "usr/bin", "tools", "env files"):
            entry = tarfile.TarInfo(name)
            entry.type = tarfile.DIRTYPE
            entry.mode = 0o755
            archive.addfile(entry)
        link = tarfile.TarInfo("hash-loop")
        link.type = tarfile.SYMTYPE
        link.linkname = "hash-loop"
        link.mode = 0o777
        archive.addfile(link)
        for name in ("sh", "echo", "printf", "cat", "ln", "mkfifo", "chmod", "job-probe", "id", "wc"):
            path = bins / name
            entry = archive.gettarinfo(path, arcname=f"bin/{name}")
            entry.mode = 0o755
            with path.open("rb") as program:
                archive.addfile(entry, program)
        for name, mode, uid, gid in (("sh-euid", 0o4755, 1001, 0), ("sh-egid", 0o2755, 0, 42)):
            path = bins / "sh"
            entry = tarfile.TarInfo(f"bin/{name}")
            entry.size = path.stat().st_size
            entry.mode, entry.uid, entry.gid = mode, uid, gid
            with path.open("rb") as program:
                archive.addfile(entry, program)
        report = br"""/bin/printf 'environment=%s:%s\n' "$PATH" "$MARK"
"""
        redirect = br"""command exec >/tmp/redirect
printf 'redirected\n'
"""
        for name, contents, mode in (("checks", checks, 0o644), ("dot-error", dot_error, 0o644),
                                     ("tools/source-scope", br"""SOURCED="$VALUE:$PATH"
CHILD_VALUE=$(/bin/sh -c '/bin/printf "%s" "$VALUE"')
VALUE=inside
PATH=/missing
""", 0o644),
                                     ("usr/bin/report", report, 0o755),
                                     ("tools/report", report, 0o755), ("redirect", redirect, 0o644),
                                     ("syntax-check", b"if true; then\n printf '%s' $(printf lost >/tmp/noexec) >/tmp/noexec\nfi\nexit 19\n", 0o644),
                                     ("many-operands",
                                      b"OPTIND=1\ngetopts r: OPT -r tail" + b" -r ignored" * 68
                                      + br"""
printf 'many-getopts=%s:%s:%s:%s\n' "$?" "$OPT" "$OPTARG" "$OPTIND"
read """ + " ".join(f"V{i}" for i in range(70)).encode() + b" <<'END'\n"
                                      + " ".join(f"w{i}" for i in range(70)).encode() + b" remainder\nEND\n"
                                      + br"""printf 'many-read=%s:%s:%s:%s\n' "$?" "$V0" "$V68" "$V69"
""" + " ".join(f"A{i}=v{i}" for i in range(70)).encode() + b"\n"
                                      + " ".join(f"A{i}=temporary" for i in range(70)).encode()
                                      + br""" command eval 'printf "many-assignment-scope=%s:%s\n" "$A0" "$A69"'
printf 'many-assignments=%s:%s\n' "$A0" "$A69"
""", 0o644),
                                     ("long-source",
                                      b" " * 65_536 + b"echo long-line\n"
                                      + b"long_fn() { " + b" " * 2048 + b"echo long-function; }\nlong_fn\n"
                                      + b" " * 65_536 + b"cat <<'END' | wc -c\n"
                                      + b"x" * 8192 + b"\nEND\n"
                                      + b"IFS= read -r LONG </here-value\ncat <<END >/tmp/here-expanded\n"
                                      + b"x" * 8192
                                      + b'${LONG#"x"}$(cd /; pwd >>/tmp/here-once; exec /bin/printf "%2048s" x)'
                                        b'$((9-2))`cd /; pwd`\nEND\nwc -c </tmp/here-expanded\ncat /tmp/here-once\n'
                                      + b"BIG='" + b"x" * 66000 + b"'\n"
                                      + b'set -- "$BIG" /here-valu? "/here-valu?"\n'
                                        b'test "$1" = "$BIG" && /bin/printf "long-words=%s:%s:%s\\n" "${#1}" "$2" "$3"\n'
                                        b'SMALL=$(exec /bin/printf "%2048s" x)\n'
                                        b'/bin/printf "%s" "$SMALL" >/tmp/long-argument\n'
                                        b'wc -c </tmp/long-argument\n'
                                      + b"for ITEM in '" + b"x" * 2048 + b"'; do "
                                        b'printf "for-literal=%s\\n" "${#ITEM}"; done\n'
                                        b'PATTERN=$LONG\n'
                                        b'for ITEM in "$LONG" /here-valu? "/here-valu?" "$LONG"; do\n'
                                        b'  LONG=changed\n'
                                        b'  case "$ITEM" in\n'
                                        b'    "$PATTERN") printf "for-expanded=%s\\n" "${#ITEM}";;\n'
                                        b'    /here*) printf "for-expanded=%s\\n" "$ITEM";;\n'
                                        b'    $(pwd >>/tmp/unmatched-case; pwd)) exit 1;;\n'
                                        b'  esac\ndone\n'
                                        b'test ! -e /tmp/unmatched-case; printf "case-lazy=%s\\n" "$?"\n'
                                        b'set -- "$PATTERN" tail\n'
                                        b'for ITEM; do printf "for-positional=%s\\n" "${#ITEM}"; break; done\n'
                                      + b"if false; then\n"
                                      + b": <<END\n$(pwd >>/tmp/ignored-doc)\nEND\n" * 40
                                      + b'fi\ntest ! -e /tmp/ignored-doc; printf "here-count=%s\\n" "$?"\n'
                                      + b"document_fn() { cat 3<<-'" + b"D" * 2048 + b"' <&3; }\n"
                                      + b"\tlong-delimiter=$literal\n\t" + b"D" * 2048 + b"\ndocument_fn\n"
                                      + br'''EVAL_LONG_OK=no
eval "EVAL_LONG='$PATTERN';" 'test' '"${#EVAL_LONG}"' '-eq' '4097' '&&' 'EVAL_LONG_OK=yes' '&&' 'pwd >>/tmp/here-once'
printf 'eval-long=%s:%s\n' "${#EVAL_LONG}" "$EVAL_LONG_OK"
cat /tmp/here-once
command eval "UNCHANGED='$PATTERN';" 'EVAL_LONG_OK=no; : >/tmp/eval-invalid; if true; then'
printf 'eval-invalid=%s:%s\n' "$?" "$EVAL_LONG_OK"
test ! -e /tmp/eval-invalid; printf 'eval-no-side-effect=%s\n' "$?"
'''
                                      + b"pwd" + b" 8>&-" * 17
                                      + br' | { read DIR; test "$DIR" = /tools && pwd; }'
                                      + b" 9>&-" * 17 + br"""
printf 'many-redirects=%s\n' "$?"
"""
                                      + br"printf 'ordered-data\n' >|/tmp/here-once" + b" 1>&1" * 34
                                      + b" >|/tmp/here-expanded\n"
                                      + br"""test ! -s /tmp/here-once; printf "redirect-order=%s\n" "$?"
command pwd""" + b" 1>&1" * 34
                                      + br""" >|/tmp/here-once >/missing/many-redirects >|/tmp/here-expanded
printf 'long-redirect-rollback=%s\n' "$?"
cat /tmp/here-expanded
""", 0o644),
                                     ("here-value", b"x" * 4097 + b"\n", 0o644),
                                     ("syntax-error", b"printf lost >/tmp/noexec\nexit 19\nif true; then\n", 0o644),
                                     ("tools/-local", br"""read line
printf 'file=<%s> arg=<%s> input=<%s>\n' "$0" "$1" "$line"
""", 0o644),
                                     ("prompt-input", br"""LABEL=one PS1='[${LABEL}:$?] ' PS2='more-$LABEL> '
false
LABEL=two
printf '%s\n' 'first
second'
PS1='$(printf injected)'
PS1=''
unset PS1
exit
""", 0o644),
                                     ("long-prompt", b"WIDE='" + b"x" * 2048 + b"'\n" + br"""PS1='$WIDE' PS2='$WIDE'
: '
'
PS1=''
PS4='$WIDE'
set -x
:
set +x
exit
""", 0o644),
                                     ("read-script", br"""PS1=''
LABEL=outer
LABEL=local PS2='more-$LABEL> ' read LINE </dev/tty
printf '%s %s\n' "$LINE" "$LABEL"
exit
""", 0o644),
                                     ("input-line", b"payload\n", 0o644),
                                     ("env files/session rc", br"""printf 'env:init\n'
ENV_MARK=ready
env_fn() { printf 'env:function=%s\n' "$ENV_MARK"; }
return 7
printf 'env:unreachable\n'
""", 0o644),
                                     ("env-input", br"""printf 'env:body=<%s>:%s:%s\n' "$ENV_MARK" "$1" "$?"
env_fn
exit
""", 0o644),
                                     ("env-basic", br"""printf 'env:input=<%s>\n' "${ENV_MARK-unset}"
exit
""", 0o644),
                                     ("env-exit", b"exit 23\n", 0o644),
                                     ("env-tty", br"""printf 'env:tty=<%s>\n' "$-"
exit 0
""", 0o644),
                                     ("stdin-script", br"""printf 'stdin=<%s>\n' "$1"
""", 0o644),
                                     ("blocked", b"exit 0\n", 0o644)):
            entry = tarfile.TarInfo(name)
            entry.size = len(contents)
            entry.mode = mode
            archive.addfile(entry, BytesIO(contents))
    for image in images:
        events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\ninput\\\ntail\nexit 0\n"))
        # The long command fixture also runs through the archive server over 9P.
        result = run([emulator, "run", image, "2600000000", "--ram-mib", "32",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=120)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)
        events.write_text("".join(f"0 rx {byte}\n" for byte in b". /dot-error\n"))
        result = run([emulator, "run", image, "90000000", "--ram-mib", "32",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout.count(b"sh: cannot read commands\n") == 2, result
        assert b"dot-recovered=1\n" in result.stdout and b"fatal-dot=1\n" in result.stdout, result
        assert b"unexpected-dot-command\n" not in result.stdout, result

print("POSIX command lookup, interactive shell startup and prompt tests passed in both guest profiles")
