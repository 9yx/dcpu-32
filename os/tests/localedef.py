"""Compile, replace, and load guest locale categories through POSIX files."""
from io import BytesIO
from pathlib import Path
import subprocess
from struct import pack
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)

script = b"""set -e
localedef -i /join-collation /tmp/join-test
(
    cd /glob-ties/installed
    LOCPATH=/tmp
    LC_COLLATE=join-test
    set -- *
    echo "installed pathname order: $*"
)
(
    cd /glob-ties/unicode
    LC_ALL=ru_RU.UTF-8
    set -- *
    echo "Unicode pathname order: $*"
)
LOCPATH=/tmp LC_COLLATE=join-test sort -b -k 1,1 /join-left >/tmp/join-left
LOCPATH=/tmp LC_COLLATE=join-test sort -b -k 1,1 /join-right >/tmp/join-right
LOCPATH=/tmp LC_COLLATE=join-test join /tmp/join-left /tmp/join-right
LC_ALL=C sort -b -k 1,1 /join-left >/tmp/join-left
LC_ALL=C sort -b -k 1,1 /join-right >/tmp/join-right
LOCPATH=/tmp LC_ALL=C LC_COLLATE=join-test join /tmp/join-left /tmp/join-right
LOCPATH=/tmp LC_COLLATE=join-test sort /comm-order
if LOCPATH=/tmp LC_COLLATE=join-test sort -C /comm-order; then exit 213; fi
LOCPATH=/tmp LC_COLLATE=join-test sort -C /comm-sorted
if LOCPATH=/tmp LC_COLLATE=join-test sort -Cu /comm-sorted; then exit 214; fi
LOCPATH=/tmp LC_COLLATE=join-test sort /comm-right >/tmp/join-right
LOCPATH=/tmp LC_COLLATE=join-test sort /comm-left |
    LOCPATH=/tmp LC_COLLATE=join-test comm - /tmp/join-right
separator='\xe2\x94\x82'
LC_COLLATE=C LC_CTYPE=C.UTF-8 sort -t "$separator" -k 2,2 /separator-left >/tmp/join-left
LC_COLLATE=C LC_CTYPE=C.UTF-8 sort -t "$separator" -k 2,2 /separator-right >/tmp/join-right
LC_COLLATE=C LC_CTYPE=C.UTF-8 join -t "$separator" -1 2 -2 2 /tmp/join-left /tmp/join-right
LC_COLLATE=C LC_CTYPE=C.UTF-8 join -t "$separator" -1 2 -2 2 -o '0,1.1,1.3,2.1,2.3,2.4' -e '?' /tmp/join-left /tmp/join-right
LC_ALL=ru_RU.CP1251 sort -t '\xa7' -k 2,2 /separator-1251-left >/tmp/join-left
LC_ALL=ru_RU.CP1251 join -t '\xa7' -1 2 -2 2 /tmp/join-left /separator-1251-right
if LC_ALL=C.UTF-8 sort -t "$separator$separator" /separator-left >/dev/null 2>&1; then exit 217; fi
if LC_ALL=C.UTF-8 join -t '\xe2\x94' /separator-left /separator-right >/dev/null 2>&1; then exit 218; fi
unlink /tmp/join-left
unlink /tmp/join-right
unlink /tmp/join-test/LC_COLLATE
rmdir /tmp/join-test
mkdir /tmp/public
(
    umask 077
    localedef -i /number-minimal publictest
    localedef -i /responses publictest
    LC_NUMERIC=publictest locale -k decimal_point
    ls -ld /tmp/public/publictest | grep '^drwxr-xr-x ' >/dev/null
    ls -ld /tmp/public/publictest/LC_NUMERIC | grep '^-rw-r--r-- ' >/dev/null
    ls -ld /tmp/public/publictest/LC_MESSAGES | grep '^-rw-r--r-- ' >/dev/null
    localedef -i /number-minimal /tmp/privatetest
    ls -ld /tmp/privatetest | grep '^drwx------ ' >/dev/null
    ls -ld /tmp/privatetest/LC_NUMERIC | grep '^-rw------- ' >/dev/null
)
unlink /tmp/public/publictest/LC_NUMERIC
unlink /tmp/public/publictest/LC_MESSAGES
unlink /tmp/privatetest/LC_NUMERIC
rmdir /tmp/public/publictest
rmdir /tmp/public
rmdir /tmp/privatetest
localedef -i /copy-builtin /tmp/builtin
LOCPATH=/tmp LC_TIME=builtin LC_NUMERIC=builtin LC_MONETARY=builtin LC_MESSAGES=builtin locale -k d_fmt decimal_point currency_symbol yesexpr
if localedef -f ASCII -i /copy-builtin-time /tmp/builtin; then exit 183; else case $? in 4) ;; *) exit 184;; esac; fi
LOCPATH=/tmp LC_TIME=builtin date -u '+%B'
localedef -f CP1251 -i /copy-builtin-time /tmp/builtin
LOCPATH=/tmp LC_TIME=builtin date -u '+%B'
unlink /tmp/builtin/LC_TIME
unlink /tmp/builtin/LC_NUMERIC
unlink /tmp/builtin/LC_MONETARY
unlink /tmp/builtin/LC_MESSAGES
rmdir /tmp/builtin
localedef -i /copy-builtin-ctype /tmp/builtin-ctype
LOCPATH=/tmp localedef -f CP1251 -i /copy-builtin-ctype-installed /tmp/builtin-cp1251
LOCPATH=/tmp CHECK_BUILTIN_CTYPE=1 strings-probe
unlink /tmp/builtin-ctype/LC_CTYPE
unlink /tmp/builtin-cp1251/LC_CTYPE
rmdir /tmp/builtin-ctype
rmdir /tmp/builtin-cp1251
localedef -i /copy-russian-collation /tmp/builtin-collation
LOCPATH=/tmp localedef -i /copy-installed-russian-collation /tmp/builtin-collation-copy
LOCPATH=/tmp LC_COLLATE=builtin-collation-copy sort /russian-collation-words
LOCPATH=/tmp localedef -f CP1251 -i /copy-installed-russian-collation /tmp/builtin-collation-copy
LOCPATH=/tmp LC_COLLATE=builtin-collation-copy sort /russian-collation-cp1251
LOCPATH=/tmp LC_COLLATE=builtin-collation-copy sh /encoded-collation-shell
LOCPATH=/tmp localedef -i /copy-encoded-russian-collation /tmp/builtin-collation
LOCPATH=/tmp LC_COLLATE=builtin-collation sort /russian-collation-words
localedef -f CP1251 -i /copy-byte-collation /tmp/builtin-collation-copy
LOCPATH=/tmp LC_COLLATE=builtin-collation-copy sort /russian-collation-words
unlink /tmp/builtin-collation/LC_COLLATE
unlink /tmp/builtin-collation-copy/LC_COLLATE
rmdir /tmp/builtin-collation
rmdir /tmp/builtin-collation-copy
localedef -i /collation /tmp/custom
if localedef -cz /tmp/custom; then exit 177; else case $? in 4) ;; *) exit 178;; esac; fi
if localedef -ci; then exit 179; else case $? in 4) ;; *) exit 180;; esac; fi
localedef -i /number-minimal /tmp/custom
if localedef -i /number-missing-radix /tmp/custom; then exit 181; else case $? in 4) ;; *) exit 182;; esac; fi
LOCPATH=/tmp LC_NUMERIC=custom locale -k decimal_point thousands_sep grouping
(cd /usr/share/i18n/charmaps && localedef -f US-ASCII -i /number-ascii /tmp/custom)
localedef -f US-ASCII -i /number-ascii /tmp/custom
I18NPATH=/missing:/i18n localedef -f ascii-alias -i number-from-catalog /tmp/custom
mkdir /tmp/custom/LC_MESSAGES
if localedef -i /combined /tmp/custom; then exit 164; else case $? in 4) ;; *) exit 165;; esac; fi
LOCPATH=/tmp LC_NUMERIC=custom locale -k decimal_point
rmdir /tmp/custom/LC_MESSAGES
unlink /tmp/custom/LC_NUMERIC
if localedef -i /collation-warning /tmp/custom; then exit 150; else case $? in 4) ;; *) exit 151;; esac; fi
if localedef -i /collation-invalid /tmp/custom; then exit 113; fi
if localedef -c -i /collation-empty /tmp/custom; then exit 211; else case $? in 4) ;; *) exit 212;; esac; fi
LOCPATH=/missing:/tmp LC_ALL=custom LC_COLLATE=C sort /collation-words
if LOCPATH=/tmp LC_COLLATE=custom sort -C /collation-words; then exit 114; fi
sh /collating-shell
LC_ALL=C.UTF-8 sh /utf8-shell
LOCPATH=/tmp LC_COLLATE=custom grep -x '[[.ch.]]' /collation-words
LOCPATH=/tmp LC_COLLATE=custom grep -Ex '(b|[[=a=]])' /collation-words
LC_ALL=C.UTF-8 grep -Ex '.{2}' /utf8-regex
LC_ALL=C.UTF-8 grep -Ex '\xc3\xa4{2}' /utf8-regex
LC_ALL=C.UTF-8 grep -Ex '[[:alpha:]]' /utf8-regex
LC_ALL=C.UTF-8 grep -Eix 'k{2}' /case-regex
LC_ALL=C.UTF-8 grep -ix '\\(k\\)\\1' /case-regex
LC_ALL=ru_RU.CP1251 grep -Eix '[\xc0]+' /case-1251
LC_ALL=C.UTF-8 grep -Fi kk /fixed-case
LC_ALL=C.UTF-8 grep -Fix kk /fixed-case
LC_ALL=C.UTF-8 grep -Ficx -f /fixed-patterns /fixed-case
LC_ALL=ru_RU.CP1251 grep -Fix '\xc0\xc0' /case-1251
LC_ALL=C grep -Fix XX /case-regex
localedef -i /collation-expansion /tmp/custom
LOCPATH=/tmp LC_COLLATE=custom sort -C /expansion-equivalence-a
if LOCPATH=/tmp LC_COLLATE=custom sort -C /expansion-equivalence-b; then exit 215; fi
LOCPATH=/tmp LC_COLLATE=custom sort -C /expansion-escaped-weight
if LOCPATH=/tmp LC_COLLATE=custom sort -Cu /expansion-escaped-weight; then exit 216; fi
localedef -i /collation-expansion-position /tmp/custom
LOCPATH=/tmp LC_COLLATE=custom sort /expansion-words
if localedef -c -i /collation-range /tmp/custom; then exit 205; else case $? in 1) ;; *) exit 206;; esac; fi
if localedef -i /collation-range-invalid /tmp/custom; then exit 115; fi
LOCPATH=/tmp LC_COLLATE=custom sort -C /range-equivalence
LOCPATH=/tmp LC_COLLATE=custom sort /range-words
if localedef -f CP1251 -i /collation-cp1251 /tmp/custom; then exit 207; else case $? in 4) ;; *) exit 208;; esac; fi
if localedef -c -f CP1251 -i /collation-cp1251 /tmp/custom; then exit 209; else case $? in 1) ;; *) exit 210;; esac; fi
LOCPATH=/tmp LC_COLLATE=custom sort /collation-cp1251-words
LOCPATH=/tmp LC_COLLATE=custom grep -x '[[=\xc0=]]' /collation-cp1251-words
LOCPATH=/tmp LC_COLLATE=custom grep -x '[[=D=]]' /undefined-pair
LOCPATH=/tmp localedef -i /copy-collate-installed /tmp/custom
if LOCPATH=/tmp localedef -f ASCII -i /copy-collate-installed /tmp/custom; then exit 145; fi
LOCPATH=/tmp LC_COLLATE=custom sort /collation-import-utf8-words
LOCPATH=/tmp LC_COLLATE=custom grep -x '[[=\xd0\x90=]]' /collation-import-utf8-words
localedef -i /collation-undefined-single /tmp/custom
LOCPATH=/tmp LC_COLLATE=custom grep -x '[[=D=]]' /undefined-pair
localedef -i /collation-undefined-multi /tmp/custom
LOCPATH=/tmp LC_COLLATE=custom grep -x '[[=D=]]' /undefined-pair
LOCPATH=/tmp LC_COLLATE=custom sort -u /undefined-pair
LOCPATH=/tmp LC_COLLATE=custom sort -u /semicolon-weights
localedef -i /collation-copy /tmp/custom
LOCPATH=/tmp LC_COLLATE=custom sort /collation-copy-words
unlink /tmp/custom/LC_COLLATE
LOCPATH=/fixtures localedef -i /copy-compiled /tmp/custom
LOCPATH=/tmp LC_MESSAGES=custom locale -k yesexpr noexpr
LOCPATH=/shadow:/fixtures localedef -f CP1251 -i /copy-compiled-cp1251 /tmp/custom
LOCPATH=/tmp LC_MESSAGES=custom LC_CTYPE=ru_RU.CP1251 locale -k yesexpr noexpr
if LOCPATH=/fixtures localedef -i /copy-compiled-corrupt /tmp/custom; then exit 140; fi
if LOCPATH=/fixtures localedef -f ASCII -i /copy-compiled-ctype /tmp/classes-copy; then exit 141; fi
if LOCPATH=/fixtures localedef -f CP1251 -i /copy-compiled-untagged /tmp/custom; then exit 142; fi
LOCPATH=/tmp LC_MESSAGES=custom LC_CTYPE=ru_RU.CP1251 locale -k yesexpr noexpr
localedef -f CP1251 -i /tagged-values /tmp/custom
LOCPATH=/tmp localedef -f CP1251 -i /copy-tagged /tmp/legacy
LOCPATH=/tmp LC_CTYPE=ru_RU.CP1251 LC_NUMERIC=legacy LC_MONETARY=legacy LC_MESSAGES=legacy locale -k thousands_sep currency_symbol yesexpr
LOCPATH=/tmp localedef -i /copy-tagged /tmp/legacy
if LOCPATH=/tmp localedef -f ASCII -i /copy-tagged /tmp/legacy; then exit 143; fi
LOCPATH=/tmp LC_CTYPE=C.UTF-8 LC_NUMERIC=legacy LC_MONETARY=legacy LC_MESSAGES=legacy locale -k thousands_sep currency_symbol yesexpr
unlink /tmp/legacy/LC_NUMERIC
unlink /tmp/legacy/LC_MONETARY
unlink /tmp/legacy/LC_CTYPE
localedef -i /responses /tmp/custom
LOCPATH=/missing:/tmp LC_MESSAGES=custom locale -k LC_MESSAGES decimal_point
localedef -i /number /tmp/custom
LOCPATH=/tmp LC_NUMERIC=custom LC_MESSAGES=custom locale -k LC_NUMERIC yesexpr
localedef -i /number-stop /tmp/custom
LOCPATH=/tmp LC_NUMERIC=custom LC_MESSAGES=custom locale -k LC_NUMERIC yesexpr
localedef -i /money /tmp/custom
LOCPATH=/tmp LC_MONETARY=custom LC_NUMERIC=custom locale -k currency_symbol mon_decimal_point mon_grouping n_sign_posn int_frac_digits decimal_point
if localedef -i /money-invalid /tmp/custom; then exit 92; fi
LOCPATH=/tmp LC_MONETARY=custom locale -k currency_symbol
localedef -i /calendar-escapes /tmp/custom
LOCPATH=/tmp LC_TIME=custom date -u '+%c'
localedef -i /calendar /tmp/custom
LOCPATH=/tmp LC_TIME=custom locale -k abday d_fmt t_fmt alt_digits
LOCPATH=/tmp LC_TIME=custom date -u '+%c'
LOCPATH=/tmp LC_TIME=custom date -u '+%Od/%Om %OH:%OM|%Oe|%Oy'
LOCPATH=/tmp LC_TIME=custom locale -k era era_d_fmt
LOCPATH=/tmp LC_TIME=custom date -u '+%Ec|%EC|%Ey|%EY'
if localedef -i /era-cycle /tmp/custom; then exit 94; fi
if localedef -i /calendar-cycle /tmp/custom; then exit 93; fi
LOCPATH=/tmp LC_TIME=custom locale -k d_fmt
if localedef -i /invalid /tmp/custom; then exit 90; fi
LOCPATH=/tmp LC_MESSAGES=custom locale -k yesexpr noexpr
localedef /tmp/custom </replacement
LOCPATH=/tmp LC_MESSAGES=custom locale -k yesexpr noexpr
localedef -f CP1251 -i /cyrillic /tmp/legacy
LOCPATH=/tmp LC_MESSAGES=legacy LC_CTYPE=ru_RU.CP1251 locale -k yesexpr noexpr
localedef -f CP1251 -i /calendar-legacy /tmp/legacy
if localedef -f CP1251 -i /calendar-unrepresentable /tmp/legacy; then exit 95; fi
LOCPATH=/tmp LC_TIME=legacy LC_CTYPE=ru_RU.CP1251 locale -k abday d_fmt
LOCPATH=/tmp LC_TIME=legacy LC_CTYPE=ru_RU.CP1251 date -u '+\xcf\xf0\xe8\xe2\xe5\xf2 %a %x'
LOCPATH=/tmp localedef -i /copy-compiled-time /tmp/koi-calendar
LOCPATH=/tmp LC_TIME=koi-calendar LC_CTYPE=C.UTF-8 locale -k abday d_fmt
localedef -f KOI8-R -i /calendar-legacy /tmp/koi-calendar
LOCPATH=/tmp LC_TIME=koi-calendar LC_CTYPE=ru_RU.KOI8-R date -u '+%a %x'
I18NPATH=/missing:/i18n localedef -f /charmap -i /copy-named /tmp/custom
LOCPATH=/tmp LC_NUMERIC=custom LC_MESSAGES=custom LC_CTYPE=ru_RU.CP1251 locale -k decimal_point yesexpr
if I18NPATH=/i18n localedef -i /copy-cycle /tmp/custom; then exit 136; fi
if I18NPATH=/i18n localedef -i /copy-missing /tmp/custom; then exit 137; fi
if I18NPATH=/i18n localedef -i /copy-incomplete /tmp/custom; then exit 138; fi
if I18NPATH=/i18n localedef -i /copy-mixed /tmp/custom; then exit 139; fi
LOCPATH=/tmp LC_NUMERIC=custom locale -k decimal_point
localedef -i /combined /tmp/custom
LOCPATH=/tmp LC_TIME=custom LC_NUMERIC=custom LC_MONETARY=custom LC_MESSAGES=custom locale -k d_fmt decimal_point currency_symbol yesexpr
if localedef -i /combined-invalid /tmp/custom; then exit 96; fi
if localedef -i /combined-invalid /tmp/fresh 2>/dev/null; then exit 97; fi
if LOCPATH=/tmp LC_NUMERIC=fresh locale -k decimal_point; then exit 98; fi
if localedef -i /duplicate /tmp/custom; then exit 99; fi
if localedef -i /mismatched /tmp/custom; then exit 100; fi
LOCPATH=/tmp LC_NUMERIC=custom LC_MESSAGES=custom locale -k decimal_point yesexpr
localedef -u CP1251 -i /unicode-source /tmp/symbolic
LOCPATH=/tmp LC_MESSAGES=symbolic LC_CTYPE=ru_RU.CP1251 locale -k yesexpr
localedef -uCP1251 -f /charmap-unicode -i /symbolic /tmp/symbolic
if localedef -u ASCII -f /charmap-unicode -i /symbolic /tmp/symbolic; then exit 111; fi
if localedef -u UTF-8 -f /charmap -i /symbolic /tmp/symbolic; then exit 112; fi
if localedef -u unknown -i /symbolic /tmp/symbolic; then exit 113; else case $? in 2) ;; *) exit 166;; esac; fi
if localedef -i /overlong-class /tmp/symbolic; then exit 167; else case $? in 2) ;; *) exit 168;; esac; fi
if localedef -i /missing-source-file /tmp/symbolic; then exit 169; else case $? in 4) ;; *) exit 170;; esac; fi
LOCPATH=/tmp LC_MESSAGES=symbolic LC_CTYPE=ru_RU.CP1251 locale -k yesexpr noexpr
localedef -f /charmap -i /symbolic /tmp/symbolic
if localedef -f /charmap-conflict -i /symbolic /tmp/symbolic; then exit 101; fi
if localedef -f /charmap -i /undefined-symbol /tmp/symbolic; then exit 102; fi
if localedef -f /charmap-duplicate -i /symbolic /tmp/symbolic; then exit 104; fi
if localedef -f /charmap-overflow -i /symbolic /tmp/symbolic; then exit 105; fi
LOCPATH=/tmp LC_MESSAGES=symbolic LC_CTYPE=ru_RU.CP1251 locale -k yesexpr noexpr
localedef -u UTF-8 -f /charmap-unicode-utf8 -- /tmp/symbolic </numeric-long
if localedef -u UTF-8 -f /charmap-unicode-utf8 -i /numeric-incomplete /tmp/symbolic; then exit 171; else case $? in 4) ;; *) exit 172;; esac; fi
if localedef -u UTF-8 -f /charmap-unicode-utf8 -i /numeric-absent /tmp/symbolic; then exit 173; else case $? in 4) ;; *) exit 174;; esac; fi
LOCPATH=/tmp LC_NUMERIC=symbolic locale -k thousands_sep
localedef -f /charmap-utf8 -i /symbolic-number /tmp/symbolic
if localedef -f /charmap-zero-limit -i /symbolic-number /tmp/symbolic; then exit 201; else case $? in 4) ;; *) exit 202;; esac; fi
if localedef -f /charmap-excessive-limit -i /symbolic-number /tmp/symbolic; then exit 203; else case $? in 4) ;; *) exit 204;; esac; fi
if localedef -f /charmap-incomplete -i /symbolic-number /tmp/symbolic; then exit 103; fi
LOCPATH=/tmp LC_NUMERIC=symbolic locale -k thousands_sep
localedef -f /charmap-width -i /width-builtin /tmp/width
if localedef -f /charmap-width-duplicate -i /number /tmp/width; then exit 106; fi
localedef -f /charmap-width-cp1251 -i /number /tmp/width-cp1251
localedef -u ASCII -f /charmap-width-ascii -i /classes-ascii /tmp/width-ascii
localedef -f /charmap-classes -i /classes /tmp/classes
LOCPATH=/tmp LC_CTYPE=width-ascii locale charmap
LOCPATH=/tmp LC_CTYPE=classes locale -k charmap
LOCPATH=/tmp localedef -i /copy-classes-source /tmp/classes-copy
if LOCPATH=/tmp localedef -f ASCII -i /copy-classes-source /tmp/classes-copy; then exit 144; fi
LOCPATH=/tmp LC_CTYPE=classes-copy locale charmap
LOCPATH=/tmp LC_CTYPE=classes-copy grep -ix '\xd0\xb0' /named-lines-utf8
LOCPATH=/tmp LC_CTYPE=classes-copy grep -x '[[:CyrTest:]]' /named-lines-utf8
unlink /tmp/classes-copy/LC_CTYPE
localedef -i /classes-range-utf8 /tmp/classes-copy
LOCPATH=/tmp LC_CTYPE=classes-copy grep -x '[[:RangeTest:]]' /class-range-utf8-lines
if localedef -i /classes-empty-member /tmp/classes-copy; then exit 197; else case $? in 4) ;; *) exit 198;; esac; fi
if localedef -i /classes-range-width /tmp/classes-copy; then exit 175; else case $? in 4) ;; *) exit 176;; esac; fi
unlink /tmp/classes-copy/LC_CTYPE
localedef -f CP1251 -i /classes-range-cp1251 /tmp/classes-copy
LOCPATH=/tmp LC_CTYPE=classes-copy grep -x '[[:RangeTest:]]' /class-range-cp1251-lines
unlink /tmp/classes-copy/LC_CTYPE
localedef -i /classes-copy /tmp/classes-copy
if localedef -c -f /charmap-no-nbsp -i /classes /tmp/classes; then exit 199; else case $? in 4) ;; *) exit 200;; esac; fi
if localedef -c -f /charmap-classes -i /classes-invalid /tmp/classes; then exit 107; fi
if localedef -i /xdigit-invalid /tmp/classes; then exit 185; else case $? in 4) ;; *) exit 186;; esac; fi
if localedef -c -i /blank-invalid /tmp/classes; then exit 187; else case $? in 4) ;; *) exit 188;; esac; fi
if localedef -i /digit-out-of-order /tmp/classes; then exit 189; else case $? in 4) ;; *) exit 190;; esac; fi
if localedef -c -i /digit-with-gap /tmp/classes; then exit 191; else case $? in 4) ;; *) exit 192;; esac; fi
if localedef -c -i /xdigit-with-gap /tmp/classes; then exit 219; else case $? in 4) ;; *) exit 220;; esac; fi
if localedef -i /xdigit-interleaved /tmp/classes; then exit 193; else case $? in 4) ;; *) exit 194;; esac; fi
if localedef -c -i /xdigit-out-of-order /tmp/classes; then exit 195; else case $? in 4) ;; *) exit 196;; esac; fi
if localedef -f /charmap-classes -i /case-invalid /tmp/classes; then exit 108; fi
if localedef -f /charmap-classes -i /class-name-invalid /tmp/classes; then exit 109; fi
if localedef -i /class-name-duplicate /tmp/classes; then exit 181; else case $? in 4) ;; *) exit 182;; esac; fi
LOCPATH=/tmp:/fixtures CHECK_LOCALE_WIDTH=1 strings-probe
LOCPATH=/tmp LC_CTYPE=classes tr -d '[:CyrTest:]' </named-bytes
LOCPATH=/tmp LC_CTYPE=classes grep -x '[[:CyrTest:]]' /named-lines
LOCPATH=/tmp LC_CTYPE=classes grep -ix '\xe0' /named-lines
LOCPATH=/tmp LC_CTYPE=classes grep -Fix '\xe0' /named-lines
LC_ALL=C sh /named-shell
unlink /tmp/classes-copy/LC_CTYPE
if localedef -f /charmap-classes -i /classes-warning /tmp/classes; then exit 152; else case $? in 4) ;; *) exit 153;; esac; fi
LOCPATH=/tmp LC_CTYPE=classes grep -x '[[:CyrTest:]]' /named-lines
if localedef -cf /charmap-classes -i /classes-warning /tmp/classes; then exit 154; else case $? in 1) ;; *) exit 155;; esac; fi
LOCPATH=/tmp LC_CTYPE=classes grep -x '[[:CyrTest:]]' /named-lines
if localedef -ci/collation-warning /tmp/custom 2>/dev/null; then exit 156; else case $? in 1) ;; *) exit 157;; esac; fi
LOCPATH=/tmp LC_COLLATE=custom sort /warning-order
LOCPATH=/tmp LC_COLLATE=custom sort -u /undefined-pair
unlink /tmp/width/LC_CTYPE
unlink /tmp/width-cp1251/LC_CTYPE
localedef -f /charmap-order -i /collation-complete /tmp/custom
if localedef -i /collation-missing -f /charmap-order /tmp/custom; then exit 158; else case $? in 4) ;; *) exit 159;; esac; fi
LOCPATH=/tmp LC_COLLATE=custom sort /warning-order
if localedef -c -i /collation-missing -f /charmap-order /tmp/custom; then exit 160; else case $? in 1) ;; *) exit 161;; esac; fi
LOCPATH=/tmp LC_COLLATE=custom sort /missing-order
if localedef -c -i /collation-missing-invalid -f /charmap-order /tmp/custom; then exit 162; else case $? in 4) ;; *) exit 163;; esac; fi
LOCPATH=/tmp LC_COLLATE=custom sort /missing-order
LOCPATH=/fixtures LC_MESSAGES=readonly locale -k yesexpr noexpr
if LOCPATH=/fixtures LC_MESSAGES=corrupt locale -k LC_MESSAGES; then exit 91; fi
LOCPATH=/fixtures LC_MESSAGES=C locale -k yesexpr noexpr
echo localedef-ok
"""
expected = b"""$ sh /checks
LC_COLLATE
installed pathname order: b A a
Unicode pathname order: \xd0\xb5\xcc\x88\xd0\xb6 \xd1\x91\xd0\xb6 \xd0\xb6\xd1\x83\xd0\xba
b L0 R0
a L1 R1
a L1 R2
A L2 R1
A L2 R2
A L2 R1
a L1 R2
b L0 R0
b
A
a
\t\tb
\t\tb
\tb
\tA
a
a\xe2\x94\x82\xe2\x94\x82\xe2\x94\x9c\xe2\x94\x82\xe2\x94\x82\xe2\x94\x82
b\xe2\x94\x82z\xe2\x94\x82left-b\xe2\x94\x82y\xe2\x94\x82right-b
a\xe2\x94\x82?\xe2\x94\x82\xe2\x94\x9c\xe2\x94\x82?\xe2\x94\x82?\xe2\x94\x82?
b\xe2\x94\x82z\xe2\x94\x82left-b\xe2\x94\x82y\xe2\x94\x82right-b\xe2\x94\x82?
a\xa7z\xa7r
b\xa7x\xa7s
LC_NUMERIC
LC_MESSAGES
decimal_point=":"
LC_NUMERIC
LC_TIME
LC_NUMERIC
LC_MONETARY
LC_MESSAGES
d_fmt="%d.%m.%Y"
decimal_point=","
currency_symbol="\xe2\x82\xbd"
yesexpr="^[+1yY\xd0\x94\xd0\xb4]"
localedef: /copy-builtin-time: copied calendar is not representable in the selected charmap
\xd1\x8f\xd0\xbd\xd0\xb2\xd0\xb0\xd1\x80\xd1\x8f
LC_TIME
\xff\xed\xe2\xe0\xf0\xff
LC_CTYPE
LC_CTYPE
built-in character types ok
LC_COLLATE
LC_COLLATE
\xd0\xb5
\xd1\x91
\xd0\xb6
LC_COLLATE
\xe5
\xb8
\xe6
encoded collation glob ok
LC_COLLATE
\xd0\xb5
\xd1\x91
\xd0\xb6
LC_COLLATE
\xd0\xb5
\xd0\xb6
\xd1\x91
LC_COLLATE
localedef: usage: localedef [-c] [-f charmap] [-i source] [-u codeset] name
localedef: usage: localedef [-c] [-f charmap] [-i source] [-u codeset] name
LC_NUMERIC
localedef: /number-missing-radix: incomplete locale category
decimal_point=":"
thousands_sep=""
grouping=-1
LC_NUMERIC
LC_NUMERIC
LC_NUMERIC
localedef: /tmp/custom: cannot install locale category
decimal_point=","
localedef: /collation-warning: too many LC_COLLATE sort levels
localedef: /collation-warning: LC_COLLATE omits characters without UNDEFINED
localedef: /collation-invalid: weight missing from collation order
localedef: /collation-empty: LC_COLLATE order list is empty
-a
\xc3\xa4
a-
\xc3\xa4a
a\xc3\xa4
b
ch
c
x
y
case-collate-ok
remove:tail:head
glob:/locale-path/ch
order:/locale-path/b /locale-path/ch /locale-path/c /locale-path/y
byte:/locale-path/b /locale-path/c /locale-path/ch /locale-path/y
ru:/russian-path/\xd0\xb5 /russian-path/\xd1\x91 /russian-path/\xd0\xb6
ru-arguments-ok
utf8-case-ok
utf8-class-ok
utf8-remove:\xf0\x9f\x99\x82\xce\xb2:\xc3\xa4\xf0\x9f\x99\x82
utf8-glob:/utf8-path/\xce\xb2 /utf8-path/\xf0\x9f\x99\x82
utf8-range:/utf8-path/\xce\xb2
utf8-job-ok
ctype-live-ok
character-length-ok
ifs-characters-ok
ch
b
\xc3\xa4
\xc3\xa4\xc3\xa4
\xc3\xa4\xf0\x9f\x99\x82
\xc3\xa4\xc3\xa4
\xc3\xa4
K\xe2\x84\xaa
K\xe2\x84\xaa
\xe0\xc0
K\xe2\x84\xaa
x\xe2\x84\xaakz
K\xe2\x84\xaa
2
\xe0\xc0
xx
LC_COLLATE
LC_COLLATE
a
ba
x
b
ab
#;
y
localedef: /collation-range: LC_COLLATE omits characters without UNDEFINED
LC_COLLATE
localedef: /collation-range-invalid: LC_COLLATE range endpoints are out of encoded order
A
B
C
D
F
S
\xf4\x8f\xbf\xbe
localedef: /collation-cp1251: LC_COLLATE omits characters without UNDEFINED
localedef: /collation-cp1251: LC_COLLATE omits characters without UNDEFINED
LC_COLLATE
\xff
\xb8
\xb9
\xba
\xc0
\xc0
D
LC_COLLATE
localedef: /copy-collate-installed: invalid or incompatible copied locale record
\xd1\x8f
\xd1\x91
\xe2\x84\x96
\xd1\x94
\xd0\x90
\xd0\x90
LC_COLLATE
D
LC_COLLATE
D
C
C
D
C
D
B
A
LC_COLLATE
A
a
LC_MESSAGES
yesexpr="^[oO]"
noexpr="^[nN]"
LC_MESSAGES
yesexpr="^[\xc4\xe4]"
noexpr="^[\xcd\xed]"
localedef: /copy-compiled-corrupt: invalid or incompatible copied locale record
localedef: /copy-compiled-ctype: invalid or incompatible copied locale record
localedef: /copy-compiled-untagged: copied locale category lacks encoding information
yesexpr="^[\xc4\xe4]"
noexpr="^[\xcd\xed]"
LC_NUMERIC
LC_MONETARY
LC_MESSAGES
LC_NUMERIC
LC_MONETARY
LC_MESSAGES
LC_CTYPE
thousands_sep="\xa0"
currency_symbol="\xf0\xf3\xe1"
yesexpr="^[\xc4\xe4]"
LC_NUMERIC
LC_MONETARY
LC_MESSAGES
localedef: /copy-tagged: invalid or unrepresentable numeric conventions
thousands_sep="\xc2\xa0"
currency_symbol="\xd1\x80\xd1\x83\xd0\xb1"
yesexpr="^[\xd0\x94\xd0\xb4]"
LC_MESSAGES
decimal_point="."
yesexpr="^[sS]"
noexpr="^[nN]"
LC_NUMERIC
decimal_point=","
thousands_sep="."
grouping=3;2;0
yesexpr="^[sS]"
LC_NUMERIC
decimal_point=","
thousands_sep="\xe2\x80\xaf"
grouping=3;-1
yesexpr="^[sS]"
LC_MONETARY
decimal_point=","
currency_symbol="T$"
mon_decimal_point=":"
mon_grouping=3;-1
int_frac_digits=3
n_sign_posn=4
localedef: /money-invalid: invalid monetary setting
currency_symbol="T$"
LC_TIME
date=2024/01/02
time=03\t04
LC_TIME
abday="Sun;Mon;M\xc3\xa1r;Wed;Thu;Fri;Sat"
d_fmt="%d %B %Y"
t_fmt="%Hh%M"
alt_digits="\xe9\x9b\xb6;\xe4\xb8\x80;\xe4\xba\x8c;\xe4\xb8\x89;\xe5\x9b\x9b;\xe4\xba\x94;\xe4\xba\x8c\xe4\xba\x8c"
Calendrier M\xc3\xa1r 02 January 2024 03h04
\xe9\x9b\xb6\xe4\xba\x8c/\xe4\xb8\x80 \xe4\xb8\x89:\xe5\x9b\x9b| \xe4\xba\x8c|24
era="+:1:2020/07/01:+*:Nova:%EC %Ey;+:1:2010/01/01:2020/06/30:Prior:%EC %Ey"
era_d_fmt="%EY %m/%d"
Nova 5 01/02 03.04|Nova|5|Nova 5
localedef: /era-cycle: invalid, recursive or unrepresentable calendar definition
localedef: /calendar-cycle: invalid, recursive or unrepresentable calendar definition
d_fmt="%d %B %Y"
localedef: /invalid: invalid or unrepresentable response expression
yesexpr="^[sS]"
noexpr="^[nN]"
LC_MESSAGES
yesexpr="^[yY]"
noexpr="^[nN]"
LC_MESSAGES
yesexpr="^[\xc4\xe4]"
noexpr="^[\xcd\xed]"
LC_TIME
localedef: /calendar-unrepresentable: invalid, recursive or unrepresentable calendar definition
abday="Sun;Mon;\xc2\xf2;Wed;Thu;Fri;Sat"
d_fmt="%d \xff\xed\xe2 %Y"
\xcf\xf0\xe8\xe2\xe5\xf2 \xc2\xf2 02 \xff\xed\xe2 2024
LC_TIME
abday="Sun;Mon;\xd0\x92\xd1\x82;Wed;Thu;Fri;Sat"
d_fmt="%d \xd1\x8f\xd0\xbd\xd0\xb2 %Y"
LC_TIME
\xf7\xd4 02 \xd1\xce\xd7 2024
LC_NUMERIC
LC_MESSAGES
decimal_point=":"
yesexpr="^[\xc4\xe4]"
localedef: /copy-cycle: cycle in copied locale sources
localedef: /copy-missing: copied locale source or category not found
localedef: /copy-incomplete: copied locale lacks the requested category
localedef: /copy-mixed: copy must be the only locale category keyword
decimal_point=":"
LC_NUMERIC
LC_MESSAGES
d_fmt="%d %B %Y"
decimal_point=":"
currency_symbol="T$"
yesexpr="^[jJ]"
localedef: /combined-invalid: invalid or unrepresentable response expression
locale: LC_NUMERIC: unsupported locale
localedef: /duplicate: duplicate locale category
localedef: /mismatched: mismatched END locale category
decimal_point=":"
yesexpr="^[jJ]"
LC_MESSAGES
yesexpr="^[\xc4\xe4]"
LC_MESSAGES
localedef: /charmap-unicode: Unicode charmap value cannot be encoded in target codeset
localedef: /charmap: charmap codeset conflicts with -u
localedef: unknown: unsupported target codeset
localedef: /overlong-class: LC_CTYPE classes exceed the record size
localedef: /missing-source-file: cannot read locale source
yesexpr="^[\xc0\xe4]"
noexpr="^[\xcd\xed]"
LC_MESSAGES
localedef: /charmap-conflict: charmap mapping conflicts with its Unicode name
localedef: /undefined-symbol: undefined charmap symbolic name
localedef: /charmap-duplicate: duplicate charmap symbolic name
localedef: /charmap-overflow: charmap range exceeds encoded byte width
yesexpr="^[\xc4\xe4]"
noexpr="^[\xcd\xed]"
LC_NUMERIC
localedef: /numeric-incomplete: invalid encoded locale character
localedef: /numeric-absent: encoded locale character is absent from charmap
thousands_sep="\xe2\x80\xaf"
LC_NUMERIC
localedef: /charmap-zero-limit: invalid charmap byte limit
localedef: /charmap-excessive-limit: invalid charmap byte limit
localedef: /charmap-incomplete: invalid charmap byte sequence
thousands_sep="\xe2\x80\xaf"
LC_NUMERIC
LC_CTYPE
localedef: /charmap-width-duplicate: duplicate charmap character width
LC_NUMERIC
LC_CTYPE
LC_CTYPE
LC_CTYPE
/charmap-width-ascii
charmap="/charmap-classes"
LC_CTYPE
localedef: /copy-classes-source: invalid or incompatible copied locale record
UTF-8
\xd0\x91
\xd0\x91
LC_CTYPE
\xc5\xbf
\xc6\x80
\xee\x80\x80
;
,
<
>
\x5c
localedef: /classes-empty-member: expected LC_CTYPE character
localedef: /classes-range-width: invalid LC_CTYPE character range
LC_CTYPE
\x97
\x99
LC_CTYPE
localedef: /classes: encoded locale character is absent from charmap
localedef: /classes-invalid: incompatible character classes
localedef: /xdigit-invalid: incompatible character classes
localedef: /blank-invalid: incompatible character classes
localedef: /digit-out-of-order: invalid LC_CTYPE digit sequence
localedef: /digit-with-gap: invalid LC_CTYPE digit sequence
localedef: /xdigit-with-gap: invalid LC_CTYPE digit sequence
localedef: /xdigit-interleaved: invalid LC_CTYPE xdigit sequence
localedef: /xdigit-out-of-order: invalid LC_CTYPE xdigit sequence
localedef: /case-invalid: LC_CTYPE case pair conflicts with character classes
localedef: /class-name-invalid: invalid LC_CTYPE class name
localedef: /class-name-duplicate: duplicate LC_CTYPE class name
locale widths ok
9
\xc1
\xc1
\xc1
shell-class-ok
shell-glob-ok
shell-parameter-ok
localedef: /classes-warning: undefined LC_CTYPE symbolic name
\xc1
localedef: /classes-warning: undefined LC_CTYPE symbolic name
LC_CTYPE
A
LC_COLLATE
b
a
C
D
LC_COLLATE
localedef: /collation-missing: undefined LC_COLLATE symbolic name
localedef: /collation-missing: undefined LC_COLLATE symbolic name
localedef: /collation-missing: undefined LC_COLLATE symbolic name
a
b
localedef: /collation-missing: undefined LC_COLLATE symbolic name
localedef: /collation-missing: undefined LC_COLLATE symbolic name
localedef: /collation-missing: undefined LC_COLLATE symbolic name
LC_COLLATE
b
a
d
c
localedef: /collation-missing-invalid: undefined LC_COLLATE symbolic name
localedef: /collation-missing-invalid: undefined LC_COLLATE symbolic name
localedef: /collation-missing-invalid: undefined LC_COLLATE symbolic name
localedef: /collation-missing-invalid: unterminated collation weight sequence
b
a
d
c
yesexpr="^[oO]"
noexpr="^[nN]"
locale: LC_MESSAGES: unsupported locale
yesexpr="^[yY]"
noexpr="^[nN]"
localedef-ok
$ exit 0
console: stopped
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "locale.ustar"
    events = directory / "uart.events"
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit 0\n"))
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as tar:
        def add(name, data, mode=0o644):
            entry = tarfile.TarInfo(name)
            entry.mode = mode
            entry.size = len(data)
            tar.addfile(entry, BytesIO(data))

        for folder in ("bin", "i18n", "i18n/locales", "i18n/charmaps", "usr", "usr/lib", "usr/share", "usr/share/i18n", "usr/share/i18n/charmaps",
                       "fixtures", "fixtures/readonly", "fixtures/corrupt", "fixtures/bad-case", "fixtures/compiled-cp1251", "fixtures/compiled-untagged",
                       "shadow", "shadow/compiled-cp1251", "named", "locale-path", "utf8-path", "russian-path", "russian-bytes", "encoded-russian",
                       "glob-ties", "glob-ties/installed", "glob-ties/unicode"):
            entry = tarfile.TarInfo(folder)
            entry.type = tarfile.DIRTYPE
            entry.mode = 0o755
            tar.addfile(entry)
        public = tarfile.TarInfo("usr/lib/locale")
        public.type, public.mode, public.linkname = tarfile.SYMTYPE, 0o777, "/tmp/public"
        tar.addfile(public)
        for binary in ("sh", "localedef", "locale", "echo", "date", "strings-probe", "tr", "grep", "sort", "join", "comm", "ls", "unlink",
                       "mkdir", "rmdir"):
            add(f"bin/{binary}", (bins / binary).read_bytes(), 0o755)
        add("checks", script)
        add("join-collation", b"LC_COLLATE\norder_start forward\n<b>\n<a>\n<A> <a>\nUNDEFINED\norder_end\nEND LC_COLLATE\n")
        for name in ("installed/a", "installed/A", "installed/b", "unicode/ёж", "unicode/жук", "unicode/е\u0308ж"):
            add(f"glob-ties/{name}", b"")
        add("join-left", b"a L1\nb L0\nA L2\n")
        add("join-right", b"a R2\nb R0\nA R1\n")
        add("comm-order", b"b\na\nA\n")
        add("comm-sorted", b"b\nA\na\n")
        add("comm-right", b"A\nb\nb\nb\n")
        add("comm-left", b"a\nb\nb\n")
        add("separator-left", "z│b│left-b\n│a│├\n".encode())
        add("separator-right", "y│b│right-b\n│a││\n".encode())
        add("separator-1251-left", b"x\xa7b\nz\xa7a\n")
        add("separator-1251-right", b"r\xa7a\ns\xa7b\n")
        charmap_path = "usr/share/i18n/charmaps/US-ASCII"
        charmap_ascii = (Path(__file__).resolve().parents[1] / "rootfs" / charmap_path).read_bytes()
        charmap_ascii = charmap_ascii.replace(b"END CHARMAP", b"<radix-test> \\x2c\nEND CHARMAP")
        add(charmap_path, charmap_ascii)
        add("i18n/charmaps/ascii-alias", charmap_ascii)
        add("overlong-class", b"LC_CTYPE\nalpha <U0800>;...;<U0FFF>\nEND LC_CTYPE\n")
        collation = (b"LC_COLLATE\ncollating-symbol <base>\ncollating-element <ch> from \"\\143\\d104\"\norder_start forward;backward,position\n"
                     b"<base>\n<U002D> IGNORE;IGNORE\n<a> <base>;<a>\n<U00E4> <base>;<U00E4>\n"
                     b"<b>\n<ch>\n<c>\nUNDEFINED ...;...\norder_end\nEND LC_COLLATE\n")
        add("collation", collation)
        add("collation-invalid", collation.replace(b"<base>;<a>", b"<base>;<q>"))
        add("collation-empty", b"LC_COLLATE\ncollating-symbol <base>\norder_start\n# no order statements\norder_end\nEND LC_COLLATE\n")
        add("collation-warning", b"LC_COLLATE\norder_start " + b";".join([b"forward"] * 9)
            + b"\nb " + b";".join([b"b"] * 9) + b"\na\norder_end\nEND LC_COLLATE\n")
        add("warning-order", b"a\nb\n")
        collate_missing = (b'LC_COLLATE\ncollating-element <abs\\>;name> from "<b><lost>"\norder_start forward\n'
                           b'<b>\n...\n<gap>\n<d> <lost>\n<abs\\>;name>\n<a> "\\x62<abs\\>;name><c>"\n<c> "<abs\\>;name>"\n'
                           b'order_end\nEND LC_COLLATE\n')
        add("collation-missing", collate_missing)
        add("collation-missing-invalid", collate_missing.replace(b'<c> "<abs\\>;name>"', b'<c> "<abs\\>;name>'))
        add("charmap-order", b'<code_set_name> UTF-8\nCHARMAP\n<a> \\x61\n<b> \\x62\n<c> \\x63\n<d> \\x64\nEND CHARMAP\n')
        add("collation-complete", b"LC_COLLATE\norder_start\n<a>\n...\n<d>\norder_end\nEND LC_COLLATE\n")
        add("missing-order", b"d\nc\na\nb\n")
        add("collation-words", b"y\nc\na\xc3\xa4\na-\nch\nb\n\xc3\xa4\n-a\nx\n\xc3\xa4a\n")
        add("collating-shell", b"""set -e
LOCPATH=/tmp
LC_COLLATE=custom
case ch in [[.ch.]]) echo case-collate-ok;; *) exit 121;; esac
case ch in '[[.ch.]]') exit 122;; esac
prefix=chtail
suffix=headch
echo "remove:${prefix#[[.ch.]]}:${suffix%[[.ch.]]}"
for file in /locale-path/[[.ch.]]; do echo "glob:$file"; done
show_order() {
    set -- /locale-path/*
    echo "order:$*"
}
echo "$(show_order)"
LC_ALL=C
set -- /locale-path/*
echo "byte:$*"
LC_COLLATE=ru_RU.UTF-8
set -- /russian-path/*
[ "$*" = '/russian-path/\xd0\xb5 /russian-path/\xd0\xb6 /russian-path/\xd1\x91' ] || exit 133
unset LC_ALL
set -- /russian-path/*
echo "ru:$*"
joined=
for name in /russian-path/*; do joined="$joined${name##*/}"; done
[ "$joined" = '\xd0\xb5\xd1\x91\xd0\xb6' ] || exit 134
saved_path=$PATH
PATH=/missing
set -- /russian-bytes/*
PATH=$saved_path
[ "$#:$1:$2:$3" = '3:/russian-bytes/\xd1\x91:/russian-bytes/\xd0\xb5
line:/russian-bytes/\xff' ] || exit 135
echo ru-arguments-ok
""")
        for name in ("b", "c", "ch", "y"):
            add(f"locale-path/{name}", b"")
        for name in ("е", "ё", "ж"):
            add(f"russian-path/{name}", b"")
        for name in ("е\nline", "ё", "\udcff"):
            add(f"russian-bytes/{name}", b"")
        for name in ("\udce5", "\udcb8", "\udce6"):
            add(f"encoded-russian/{name}", b"")
        add("encoded-collation-shell", b"set -e\nset -- /encoded-russian/*\n"
            b"[ \"$*\" = '/encoded-russian/\xe5 /encoded-russian/\xb8 /encoded-russian/\xe6' ]\n"
            b"echo encoded collation glob ok\n")
        add("utf8-shell", b"""set -e
case \xf0\x9f\x99\x82 in ?) echo utf8-case-ok;; *) exit 124;; esac
case \xce\xb2 in [[:alpha:]]) echo utf8-class-ok;; *) exit 125;; esac
value=\xc3\xa4\xf0\x9f\x99\x82\xce\xb2
echo "utf8-remove:${value#*?}:${value%?*}"
set -- /utf8-path/?
echo "utf8-glob:$*"
set -- /utf8-path/[\xce\xb1-\xcf\x89]
echo "utf8-range:$*"
: &
wait "$!"
echo utf8-job-ok
unset LC_ALL
LC_CTYPE=C
case \xce\xb2 in ?) exit 126;; esac
case \xce\xb2 in [[:alpha:]]) exit 127;; esac
LC_CTYPE=C.UTF-8
case \xce\xb2 in [[:alpha:]]) :;; *) exit 128;; esac
case ${value#?} in \xf0\x9f\x99\x82\xce\xb2) :;; *) exit 129;; esac
set -- /utf8-path/?
[ "$#" -eq 2 ]
LC_ALL=C
case \xce\xb2 in ?) exit 130;; esac
set -- /utf8-path/?
[ "$1" = '/utf8-path/?' ]
LC_ALL=
LC_CTYPE=
LANG=C.UTF-8
case \xce\xb2 in ?) :;; *) exit 131;; esac
LC_CTYPE=ru_RU.CP1251
case \xc1 in [[:upper:]]) :;; *) exit 132;; esac
echo ctype-live-ok
LC_CTYPE=C
set -- "$value" x
[ "${#value}:${#1}:${#@}:${#*}" = '8:8:2:2' ]
LC_CTYPE=C.UTF-8
[ "${#value}:${#1}:${#@}:${#*}" = '3:3:2:2' ]
combining=e\xcc\x81
malformed=\xce\xce\xb2\xe2\x82
[ "${#combining}:${#malformed}:${#missing}" = '2:4:0' ]
LC_ALL=C
[ "${#value}" = 8 ]
unset LC_ALL
LC_CTYPE=readonly
LOCPATH=/fixtures
[ "${#value}" = 3 ]
echo character-length-ok
LC_ALL=C.UTF-8
IFS=\xc3\xa9
split_value=x\xc3\xa9y\xc3\xa1
set -- $split_value
[ "$#:$1:$2" = '2:x:y\xc3\xa1' ]
[ "$*" = 'x\xc3\xa9y\xc3\xa1' ]
set -- ${missing:-x\xc3\xa9y\xc3\xa1}
[ "$#:$1:$2" = '2:x:y\xc3\xa1' ]
set -- ${missing:-x\\\xc3\xa9y\xc3\xa1}
[ "$#:$1" = '1:x\xc3\xa9y\xc3\xa1' ]
set -- $(echo "$split_value")
[ "$#:$1:$2" = '2:x:y\xc3\xa1' ]
IFS=\xc3\xa9 read first second <<'EOF'
x\xc3\xa9y\xc3\xa1
EOF
[ "$first:$second" = 'x:y\xc3\xa1' ]
IFS=\xc3\xa9 read first second <<'EOF'
x\xc3\xa9y\xc3\xa9
EOF
[ "$first:$second" = 'x:y\xc3\xa9' ]
IFS=\xc3\xa9 read first second <<'EOF'
x\xc3\xa9y\xc3\xa9\xc3\xa9
EOF
[ "$first:$second" = 'x:y\xc3\xa9\xc3\xa9' ]
IFS=' \xc3\xa9' read first second <<'EOF'
  x\\\xc3\xa9y \xc3\xa9 z\xc3\xa9t
EOF
[ "$first:$second" = 'x\xc3\xa9y:z\xc3\xa9t' ]
IFS=\xc3\xa9 read -r first second <<'EOF'
x\\\xc3\xa9y
EOF
[ "$first:$second" = 'x\\:y' ]
IFS=\xc3
set -- $split_value
[ "$#:$1" = '1:x\xc3\xa9y\xc3\xa1' ]
IFS=\xc3\xa9
LC_ALL=C
set -- x y
[ "$*" = 'x\xc3y' ]
unset IFS
[ "$*" = 'x y' ]
IFS=
[ "$*" = xy ]
echo ifs-characters-ok
""")
        for name in ("β", "🙂", "aa", ".ä"):
            add(f"utf8-path/{name}", b"")
        add("utf8-regex", b"\xc3\xa4\n\xc3\xa4\xc3\xa4\n\xc3\xa4\xf0\x9f\x99\x82\n")
        add("case-regex", b"K\xe2\x84\xaa\nxx\n")
        add("case-1251", b"\xe0\xc0\n")
        add("fixed-case", b"K\xe2\x84\xaa\nx\xe2\x84\xaakz\nKx\n")
        add("fixed-patterns", b"Kk\nx\xe2\x84\xaaKz\n")
        expansion = (b'comment_char ;\nLC_COLLATE\norder_start backward\n<a>\n<b>\n\\;\n<U0023>\n'
                     b'<x> "<a><b>"\n; literal weights\n<y> ";#"\n<z> \\;\nUNDEFINED IGNORE\norder_end\nEND LC_COLLATE\n')
        add("collation-expansion", expansion)
        add("collation-expansion-position", expansion.replace(b"backward\n", b"backward,position\n"))
        add("expansion-equivalence-a", b"ba\nx\n")
        add("expansion-equivalence-b", b"x\nba\n")
        add("expansion-escaped-weight", b";\nz\n")
        add("expansion-words", b"y\nab\nx\nba\na\n#;\nb\n")
        add("collation-range", b'LC_COLLATE\norder_start\n...\n<C>\n... ...\n<F>\n'
            b'<Q> <D>\n<R> "<D><E>"\n...\norder_end\nEND LC_COLLATE\n')
        add("collation-range-invalid", b"LC_COLLATE\norder_start\n<D>\n...\n<C>\norder_end\nEND LC_COLLATE\n")
        add("range-equivalence", b"D\nD\nQ\nDE\nDE\nR\n")
        add("range-words", b"\xf4\x8f\xbf\xbe\nF\nA\nD\nC\nB\nS\n")
        add("collation-cp1251", b"LC_COLLATE\norder_start\n<U044F>\n<U0451>\n...\n<U0410>\norder_end\nEND LC_COLLATE\n")
        add("collation-cp1251-words", b"\xc0\n\xba\n\xb9\n\xff\n\xb8\n")
        add("copy-collate-installed", b'LC_COLLATE\ncopy "custom"\nEND LC_COLLATE\n')
        add("collation-import-utf8-words", "А\nє\n№\nя\nё\n".encode())
        undefined = b"LC_COLLATE\norder_start%s\nUNDEFINED\n<A>\norder_end\nEND LC_COLLATE\n"
        add("collation-undefined-single", undefined % b"")
        add("collation-undefined-multi", b"comment_char ;\nLC_COLLATE\norder_start forward;\\\nforward\n"
            b"UNDEFINED\n<B> <A>;\\\n<B>\n<A> <A>;<A>\norder_end\nEND LC_COLLATE\n")
        add("undefined-pair", b"D\nC\n")
        add("semicolon-weights", b"D\nC\nA\nB\n")
        add("collation-copy", b'LC_COLLATE\ncopy "C"\nEND LC_COLLATE\n')
        add("collation-copy-words", b"a\nA\n")
        add("responses", b'comment_char %\nescape_char /\nLC_MESSAGES % example\n'
                         b'yesexpr "<circumflex><left-square-bracket><s><U0053><right-square-bracket>"\n'
                         b'noexpr "<circumflex-accent><left-square-bracket><n><N><right-square-bracket>"\nEND LC_MESSAGES\n')
        add("invalid", b'LC_MESSAGES\nyesexpr "["\nnoexpr "^[nN]"\nEND LC_MESSAGES\n')
        number_ascii = b'LC_NUMERIC\ndecimal_point "<radix-test>"\nthousands_sep "<U002E>"\ngrouping 3;2\nEND LC_NUMERIC\n'
        add("number-ascii", number_ascii)
        add("i18n/locales/number-from-catalog", number_ascii)
        add("number-minimal", b'LC_NUMERIC\ndecimal_point "<co\\lon>"\nEND LC_NUMERIC\n')
        add("number-missing-radix", b'LC_NUMERIC\nthousands_sep "."\nEND LC_NUMERIC\n')
        copy_builtin_time = b'LC_TIME\ncopy "ru_RU.UTF-8"\nEND LC_TIME\n'
        add("copy-builtin-time", copy_builtin_time)
        add("copy-builtin", copy_builtin_time
            + b'LC_NUMERIC\ncopy "ru_RU.utf8"\nEND LC_NUMERIC\n'
            + b'LC_MONETARY\ncopy "ru_RU.UTF-8"\nEND LC_MONETARY\n'
            + b'LC_MESSAGES\ncopy "ru_RU.UTF-8"\nEND LC_MESSAGES\n')
        number = b'LC_NUMERIC\ndecimal_point ","\nthousands_sep "."\ngrouping 3;\\\n  2\nEND LC_NUMERIC\n'
        add("number", number)
        add("width-builtin", number + b'LC_CTYPE\ncopy "C.UTF-8"\nEND LC_CTYPE\n')
        add("number-stop", b'LC_NUMERIC\ndecimal_point ","\nthousands_sep "<U202F>"\ngrouping 3;-1\nEND LC_NUMERIC\n')
        add("money", b'comment_char $\nescape_char /\nLC_MONETARY\n'
                     b'$ comment ending in /\nint_curr_symbol "USD/\n "\n'
                     b'currency_symbol "T/\n$/\n"\n'
                     b'mon_decimal_point ":"\nmon_thousands_sep "."\nmon_grouping 3;-1\n'
                     b'negative_sign "~"\nfrac_digits 2\nint_frac_digits 3\nn_sign_posn 4\nEND LC_MONETARY\n')
        add("money-invalid", b'LC_MONETARY\nn_sign_posn 5\nEND LC_MONETARY\n')
        add("calendar-escapes", b'escape_char /\nLC_TIME\nd_t_fmt "date=%x/ntime=%X"\n'
                                b'd_fmt "%Y//%m//%d"\nt_fmt "%H/t%M"\nEND LC_TIME\n')
        add("calendar", b'escape_char /\nLC_TIME\nabday "Sun";"Mon";"M<U00E1>r";/\n'
                        b'  "Wed";"Thu";"Fri";"Sat"\nd_t_fmt "Calendrier %a %x %X"\n'
                        b'd_fmt "%d %B %Y"\nt_fmt "%Hh%M"\n'
                        b'alt_digits "<U96F6>";"<U4E00>";"<U4E8C>";"<U4E09>";"<U56DB>";"<U4E94>";"<U4E8C><U4E8C>"\n'
                        b'era "+:1:2020//07//01:+*:Nova:%EC %Ey";"+:1:2010//01//01:2020//06//30:Prior:%EC %Ey"\n'
                        b'era_d_fmt "%EY %m//%d"\nera_t_fmt "%H.%M"\nera_d_t_fmt "%Ex %EX"\nEND LC_TIME\n')
        add("calendar-cycle", b'LC_TIME\nd_t_fmt "%x"\nd_fmt "%1c"\nEND LC_TIME\n')
        add("era-cycle", b'LC_TIME\nera "+:1:2020/07/01:+*:Nova:%EY"\nEND LC_TIME\n')
        add("replacement", b'LC_MESSAGES\ncopy "C"\nEND LC_MESSAGES\n')
        add("cyrillic", 'LC_MESSAGES\nyesexpr "^[Дд]"\nnoexpr "^[Нн]"\nEND LC_MESSAGES\n'.encode())
        add("calendar-legacy", 'LC_TIME\nabday "Sun";"Mon";"Вт";"Wed";"Thu";"Fri";"Sat"\n'
                               'd_fmt "%d янв %Y"\nEND LC_TIME\n'.encode())
        add("calendar-unrepresentable", 'LC_TIME\nd_fmt "火"\nEND LC_TIME\n'.encode())
        add("combined", b'comment_char %\nescape_char /\nLC_NUMERIC % numbers\n'
                        b'decimal_point ":"\nthousands_sep "."\ngrouping 3\nEND LC_NUMERIC\n'
                        b'% Responses\nLC_MESSAGES % responses\n'
                        b'yesexpr "^[j<U004A>]"\nnoexpr "^[nN]"\nEND LC_MESSAGES % end\n')
        number_copy = b'LC_NUMERIC\ncopy "C"\nEND LC_NUMERIC\n'
        add("copy-named", b'LC_NUMERIC\ncopy numeric-source\nEND LC_NUMERIC\n'
                          b'LC_MESSAGES\ncopy "message-alias"\nEND LC_MESSAGES\n')
        add("copy-cycle", number_copy + b'LC_MESSAGES\ncopy "cycle-a"\nEND LC_MESSAGES\n')
        add("copy-missing", b'LC_MESSAGES\ncopy "missing-source"\nEND LC_MESSAGES\n')
        add("copy-incomplete", b'LC_TIME\ncopy "numeric-source"\nEND LC_TIME\n')
        add("copy-mixed", b'LC_MESSAGES\ncopy "message-source"\nyesexpr "^y"\nEND LC_MESSAGES\n')
        add("i18n/numeric-source", b'LC_NUMERIC\ndecimal_point ":"\nthousands_sep "."\ngrouping 3\nEND LC_NUMERIC\n')
        add("i18n/locales/message-alias", b'LC_MESSAGES\ncopy "message-source"\nEND LC_MESSAGES\n')
        add("i18n/locales/message-source", b'comment_char %\nLC_MESSAGES\nyesexpr "^[<upper010><d\\>;a>]"\n'
                                         b'noexpr "^[<U041D><nyet>]"\nEND LC_MESSAGES\n'
                                         b'LC_TIME\nd_fmt "<unused-symbol>"\nEND LC_TIME\n')
        add("i18n/locales/cycle-a", b'LC_MESSAGES\ncopy "cycle-b"\nEND LC_MESSAGES\n')
        add("i18n/locales/cycle-b", b'LC_MESSAGES\ncopy "cycle-a"\nEND LC_MESSAGES\n')
        add("combined-invalid", number_copy + b'LC_MESSAGES\nyesexpr "["\nnoexpr "n"\nEND LC_MESSAGES\n')
        add("duplicate", number_copy * 2)
        add("mismatched", number_copy + b'LC_MESSAGES\ncopy "C"\nEND LC_TIME\n')
        charmap = (b'<code_set_name> "CP1251"\n<comment_char> %\n<escape_char> /\n<mb_cur_max> 1\n'
                   b'CHARMAP\n<upper009>...<upper011> /xc3\n<d/>;a> /d228\n'
                   b'<U041D> /315\n<nyet> /xed\nEND CHARMAP\n')
        add("charmap", charmap)
        add("charmap-unicode", b'<escape_char> /\nCHARMAP\n<upper009>...<upper011> <U040F>\n'
                              b'<d/>;a> <U0434>\n<U041D> /315\n<nyet> /xed\nEND CHARMAP\n')
        add("charmap-unicode-utf8", b'CHARMAP\n<U202F> <U202F>\n<face> <U0001F600>\nEND CHARMAP\n')
        add("unicode-source", b'escape_char /\nLC_MESSAGES\nyesexpr "^[/xc4<U0434>]"\nnoexpr "n"\nEND LC_MESSAGES\n')
        add("charmap-conflict", charmap.replace(b"/315", b"/316"))
        add("charmap-duplicate", charmap.replace(b"END CHARMAP", b"<d/>/;a> /d228\nEND CHARMAP"))
        add("charmap-overflow", charmap.replace(b"END CHARMAP", b"<last0>...<last1> /xff\nEND CHARMAP"))
        symbolic = b'LC_MESSAGES\nyesexpr "^[<upper010><d\\>;a>]"\nnoexpr "^[<U041D><nyet>]"\nEND LC_MESSAGES\n'
        add("symbolic", symbolic)
        add("undefined-symbol", symbolic.replace(b"<upper010>", b"<upper012>"))
        charmap_utf8 = b'<mb_cur_min> 01\n<mb_cur_max> 004\n<escape_char> /\nCHARMAP\n<U202E>..<U202F> /xe2/x80/xae\nEND CHARMAP\n'
        add("charmap-utf8", charmap_utf8)
        add("charmap-zero-limit", charmap_utf8.replace(b" 004", b" 000"))
        add("charmap-excessive-limit", charmap_utf8.replace(b" 004", b" 014"))
        add("charmap-incomplete", charmap_utf8.replace(b"/x80/xae", b"/x80"))
        add("symbolic-number", b'LC_NUMERIC\ndecimal_point "."\nthousands_sep "<U202F>"\ngrouping 3\nEND LC_NUMERIC\n')
        numeric_number = b'escape_char /\nLC_NUMERIC\ndecimal_point "."\nthousands_sep "/xe2/200/d175"\ngrouping 3\nEND LC_NUMERIC\n'
        long_gap = b"/\n" + (b" " * 1022 + b"/\n") * 33
        add("numeric-long", numeric_number.replace(b'decimal_point "."', b'decimal_point ' + long_gap + b'"."'))
        add("numeric-incomplete", numeric_number.replace(b"/d175", b""))
        add("numeric-absent", numeric_number.replace(b"/xe2/200/d175", b"/x41"))
        charmap_width = (b'<code_set_name> UTF-8\n<mb_cur_max> 4\n<escape_char> /\nCHARMAP\n'
                         b'<A/>a> /x41\n<B> /x42\n<C> /x43\nEND CHARMAP\nWIDTH_DEFAULT 2\nWIDTH\n<A/>a>...<C> 3\nEND WIDTH\n')
        add("charmap-width", charmap_width)
        add("charmap-width-duplicate", charmap_width.replace(b"END WIDTH", b"<C> 4\nEND WIDTH"))
        add("charmap-width-cp1251",
            b'<code_set_name> CP1251\n<escape_char> /\nCHARMAP\n'
            b'<U0451> /xb8\n<U2116> /xb9\n<U0410> /xc0\nEND CHARMAP\nWIDTH\n<U0451>...<U0410> 4\nEND WIDTH\n')
        add("charmap-width-ascii", b'<escape_char> /\nCHARMAP\n'
            b'<A> /x41\nEND CHARMAP\nWIDTH\n<A> 5\nEND WIDTH\n')
        charmap_classes = (b'<code_set_name> CP1251\n<escape_char> /\nCHARMAP\n'
            b'<U0410> /xc0\n<U0411> /xc1\n<U0412> /xc2\n<U0430> /xe0\n<lo/>,a> /xe0\n<up/>;b> /xc1\nEND CHARMAP\n'
            b'WIDTH_DEFAULT 2\nWIDTH\n<U0412> 4\nEND WIDTH\n')
        add("charmap-no-nbsp", charmap_classes)
        add("charmap-classes", charmap_classes.replace(b"END CHARMAP", b"<nbspace> /xa0\nEND CHARMAP"))
        add("classes", b'LC_CTYPE\nupper <U0410>;...;\\\n<U0412>\nlower <U0430>\n'
                       b'blank \\xa0\npunct !\nxdigit 3;...;7;A;F;a;f\ntoupper (<lo\\>,a>, <up\\>;b>)\n'
                       b'charclass CyrTest;"Empty"\n"CyrTest" <U0410>;...;<U0412>;Q\nEND LC_CTYPE\n')
        add("copy-classes-source", b'LC_CTYPE\ncopy "classes"\nEND LC_CTYPE\n')
        add("copy-builtin-ctype", b'LC_CTYPE\ncopy "ru_RU.UTF-8"\nEND LC_CTYPE\n')
        add("copy-builtin-ctype-installed", b'LC_CTYPE\ncopy "builtin-ctype"\nEND LC_CTYPE\n')
        add("copy-russian-collation", b'LC_COLLATE\ncopy "ru_RU.UTF-8"\nEND LC_COLLATE\n')
        add("copy-installed-russian-collation", b'LC_COLLATE\ncopy "builtin-collation"\nEND LC_COLLATE\n')
        add("copy-encoded-russian-collation", b'LC_COLLATE\ncopy "builtin-collation-copy"\nEND LC_COLLATE\n')
        add("copy-byte-collation", b'LC_COLLATE\ncopy "C.UTF-8"\nEND LC_COLLATE\n')
        add("russian-collation-words", "ж\nё\nе\n".encode())
        add("russian-collation-cp1251", "ж\nё\nе\n".encode("cp1251"))
        add("named-lines-utf8", "A\nБ\n".encode())
        add("classes-copy", b'LC_CTYPE\ncopy C\nEND LC_CTYPE\n')
        range_class = b'LC_CTYPE\ncharclass "RangeTest"\nRangeTest %s\nEND LC_CTYPE\n'
        add("classes-range-utf8", range_class % (b"<U017E>;...;<U0181>;<UD7FF>;...;<UE001>;" + br"\;;\,;\<;\>;\\;"))
        add("classes-empty-member", range_class % b"A;;Q")
        add("class-range-utf8-lines", "\u017d\n\u017f\n\u0180\n\u0182\n\ue000\n\ue002\n;\n,\n<\n>\n\\\n".encode())
        add("classes-range-width", range_class % b"<U007F>;...;<U0080>")
        add("classes-range-cp1251", range_class % b"<U2014>;...;<U2122>")
        add("class-range-cp1251-lines", b"\x96\n\x97\n\x99\n\x9a\n")
        add("classes-ascii", b'LC_CTYPE\ndigit 0;1;...;8;9\nxdigit 0;...;9;a;...;f;A;...;F\ntolower (A,b)\nEND LC_CTYPE\n')
        add("classes-invalid", b'LC_CTYPE\nalpha !\npunct !\nEND LC_CTYPE\n')
        add("xdigit-invalid", b'LC_CTYPE\nxdigit G\nEND LC_CTYPE\n')
        add("xdigit-with-gap", b'LC_CTYPE\nxdigit <zero>;<two>;A\nEND LC_CTYPE\n')
        add("xdigit-interleaved", b'LC_CTYPE\nxdigit A;a;B\nEND LC_CTYPE\n')
        add("xdigit-out-of-order", b'LC_CTYPE\nxdigit F;A\nEND LC_CTYPE\n')
        add("blank-invalid", b'LC_CTYPE\nblank <newline>\nEND LC_CTYPE\n')
        add("digit-out-of-order", b'LC_CTYPE\ndigit <one>;<zero>\nEND LC_CTYPE\n')
        add("digit-with-gap", b'LC_CTYPE\ndigit <zero>;<two>\nEND LC_CTYPE\n')
        add("classes-warning", b'LC_CTYPE\ncharclass "CyrTest"\nCyrTest <missing>;A\nEND LC_CTYPE\n')
        add("case-invalid", b'LC_CTYPE\nupper <U0410>;<U0412>\ntolower (<U0410>,<U0412>)\nEND LC_CTYPE\n')
        add("class-name-invalid", b'LC_CTYPE\ncharclass alpha\nEND LC_CTYPE\n')
        add("class-name-duplicate", b'LC_CTYPE\ncharclass RangeTest;"RangeTest"\nEND LC_CTYPE\n')
        add("named-bytes", b"\xc09\xc1\n")
        add("named-lines", b"A\n\xc1\n")
        add("named/Q", b"")
        add("named/R", b"")
        add("named-shell", b"set -e\nunset LC_ALL\nLC_CTYPE=classes\nLOCPATH=/missing\n"
            b"case \xc1 in [[:CyrTest:]]) exit 109;; esac\n"
            b"LOCPATH=/tmp\ncase \xc1 in [[:CyrTest:]]) echo shell-class-ok;; *) exit 110;; esac\n"
            b"for name in /named/[[:CyrTest:]]; do case $name in /named/Q) echo shell-glob-ok;; *) exit 111;; esac; done\n"
            b"value=Qsuffix\ncase ${value#[[:CyrTest:]]} in suffix) echo shell-parameter-ok;; *) exit 112;; esac\n")
        add("tagged-values", ('LC_NUMERIC\ndecimal_point ","\nthousands_sep "<U00A0>"\ngrouping 3\nEND LC_NUMERIC\n'
                              'LC_MONETARY\nint_curr_symbol "RUB "\ncurrency_symbol "руб"\nEND LC_MONETARY\n'
                              'LC_MESSAGES\nyesexpr "^[Дд]"\nnoexpr "^[Нн]"\nEND LC_MESSAGES\n').encode())
        add("copy-tagged", b'LC_NUMERIC\ncopy "custom"\nEND LC_NUMERIC\n'
                           b'LC_MONETARY\ncopy "custom"\nEND LC_MONETARY\n'
                           b'LC_MESSAGES\ncopy "custom"\nEND LC_MESSAGES\n')
        add("copy-compiled-time", b'LC_TIME\ncopy "legacy"\nEND LC_TIME\n')
        add("copy-compiled", b'LC_MESSAGES\ncopy "readonly"\nEND LC_MESSAGES\n')
        add("copy-compiled-cp1251", b'LC_MESSAGES\ncopy "compiled-cp1251"\nEND LC_MESSAGES\n')
        add("copy-compiled-corrupt", b'LC_MESSAGES\ncopy "corrupt"\nEND LC_MESSAGES\n')
        add("copy-compiled-ctype", b'LC_CTYPE\ncopy "readonly"\nEND LC_CTYPE\n')
        add("copy-compiled-untagged", b'LC_MESSAGES\ncopy "compiled-untagged"\nEND LC_MESSAGES\n')
        cp1251_messages = b"DCPU32-LOCALE\x01M^[\xc4\xe4]\0^[\xcd\xed]\0"
        add("fixtures/compiled-cp1251/LC_MESSAGES", cp1251_messages)
        add("fixtures/compiled-untagged/LC_MESSAGES", cp1251_messages)
        add("fixtures/compiled-cp1251/LC_CTYPE", b"DCPU32-LOCALE\x01WWINDOWS-1251\0" + pack("<i", 1))
        add("shadow/compiled-cp1251/LC_CTYPE", b"DCPU32-LOCALE\x01WUTF-8\0" + pack("<i", 1))
        add("fixtures/readonly/LC_MESSAGES", b"DCPU32-LOCALE\x01M^[oO]\0^[nN]\0")
        add("fixtures/corrupt/LC_MESSAGES", b"DCPU32-LOCALE\x01M^[oO]\0^[nN]")
        add("fixtures/corrupt/LC_CTYPE", b"DCPU32-LOCALE\x01WUTF-8\0\xff\xff\xff\xff")
        # Version 1 classified characters without a case-mapping table.
        upper = (1 << 10) | (1 << 7) | (1 << 5) | (1 << 1) | 1
        add("fixtures/readonly/LC_CTYPE", b"DCPU32-LOCALE\x01KUTF-8\0\0\0" + pack("<IH", 0x0411, upper))
        add("fixtures/bad-case/LC_CTYPE", b"DCPU32-LOCALE\x02KUTF-8\0\0\0\x08\0" + pack("<II", 0x0411, 0x0431) + b"\0\0")

    for image in (direct, ninep):
        steps = "6000000000" if image == ninep else "3000000000"
        result = subprocess.run(
            [emulator, "run", image, steps, "--ram-mib", "32",
             "--disk-ro", volume, "--events", events, "--rtc-us", "1704164645000000"], capture_output=True, timeout=120,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result)
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)

print("localedef validated charmaps and installed locale categories in both boot profiles")
