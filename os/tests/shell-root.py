"""Boot the standard shell image against the archive produced by Make."""
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile


emulator, volume, direct, ninep = sys.argv[1:]
with tarfile.open(volume) as archive:
    for path, mode in (
        ("etc/passwd", 0o644), ("etc/group", 0o644), ("root", 0o700),
        ("usr/share/i18n/charmaps/US-ASCII", 0o644),
        ("usr/share/locale/de_DE/LC_MESSAGES/libc.mo", 0o644),
        ("bin/uname", 0o755), ("bin/head", 0o755), ("bin/sync", 0o755), ("bin/true", 0o755), ("bin/false", 0o755),
        ("bin/pwd", 0o755), ("bin/echo", 0o755), ("bin/basename", 0o755), ("bin/dirname", 0o755),
        ("bin/iconv", 0o755), ("bin/logname", 0o755), ("etc/console-login", 0o644), ("bin/grep", 0o755),
        ("bin/expr", 0o755), ("bin/paste", 0o755), ("bin/comm", 0o755), ("bin/fold", 0o755),
        ("bin/join", 0o755), ("bin/tr", 0o755), ("bin/od", 0o755), ("bin/nl", 0o755), ("bin/split", 0o755), ("bin/expand", 0o755), ("bin/unexpand", 0o755),
    ):
        entry = archive.getmember(path)
        assert (entry.uid, entry.gid, entry.mode) == (0, 0, mode), entry
        assert entry.isdir() if path == "root" else entry.isfile(), entry

kernel_manifest = Path(__file__).resolve().parents[1] / "kernel" / "Cargo.toml"
version = re.search(rb'^version = "([^"]+)"$', kernel_manifest.read_bytes(), re.MULTILINE)[1]
release = b".".join(version.split(b".")[:2])
basename_cases = (
    (b"/src/main.rs/// .rs", b"main"),
    (b'"/tmp/$(echo \'a\\0377b.rs\')///" .rs', b"a\xffb"),
    (b"src/main main", b"main"),
    (b"//// /", b"/"),
    (b"-- -file", b"-file"),
    (b"/src/main.rs .c", b"main.rs"),
    (b"a b c", b"basename: usage: basename string [suffix]"),
    (b"", b"basename: usage: basename string [suffix]"),
    (b"''", b""),
)
logname_commands = b"LOGNAME=spoof logname\nlogname </dev/null\nlogname value\nexit\n"
logname_expected = (b"$ LOGNAME=spoof logname\nroot\n$ logname </dev/null\nroot\n"
                    b"$ logname value\nlogname: usage: logname\n$ exit\nconsole: stopped\n")
grep_commands = (b"grep -En '^ro+t:' /etc/passwd\ngrep -Fc root /etc/passwd /etc/group\n"
                 b"echo ROOT | grep -Filx root\nprintf '^root:\\n' >/tmp/gpat\n"
                 b"grep -vc -e '^none:' -f /tmp/gpat /etc/passwd\nexit\n")
grep_expected = (b"$ grep -En '^ro+t:' /etc/passwd\n1:root:*:0:0:root:/root:/bin/sh\n"
                 b"$ grep -Fc root /etc/passwd /etc/group\n/etc/passwd:1\n/etc/group:1\n"
                 b"$ echo ROOT | grep -Filx root\n(standard input)\n"
                 b"$ printf '^root:\\n' >/tmp/gpat\n"
                 b"$ grep -vc -e '^none:' -f /tmp/gpat /etc/passwd\n0\n$ exit\nconsole: stopped\n")
grep_reference_commands = (b"printf 'abAB\\nabcd\\nabab\\n' >/tmp/reps\n"
                           b"grep -inx '\\(..\\)\\1' /tmp/reps\n"
                           b"grep -c '\\(root\\).*\\1' /etc/passwd\nexit\n")
grep_reference_expected = (b"$ printf 'abAB\\nabcd\\nabab\\n' >/tmp/reps\n"
                           b"$ grep -inx '\\(..\\)\\1' /tmp/reps\n1:abAB\n3:abab\n"
                           b"$ grep -c '\\(root\\).*\\1' /etc/passwd\n1\n$ exit\nconsole: stopped\n")
grep_status_commands = (b"grep -qs root /missing /etc/group; echo $?\n"
                        b"grep -qs none /etc/group; echo $?\n"
                        b"grep -s root /missing; echo $?\n"
                        b"printf 'head\\nroot\\ntail\\n' >/tmp/shared\n"
                        b"sh -c 'grep -q root; cat' </tmp/shared\nexit\n")
grep_status_expected = (b"$ grep -qs root /missing /etc/group; echo $?\n0\n"
                        b"$ grep -qs none /etc/group; echo $?\n1\n"
                        b"$ grep -s root /missing; echo $?\n2\n"
                        b"$ printf 'head\\nroot\\ntail\\n' >/tmp/shared\n"
                        b"$ sh -c 'grep -q root; cat' </tmp/shared\ntail\n"
                        b"$ exit\nconsole: stopped\n")
expr_cases = (
    (b"expr -- -2 + 3 '*' 4", b"10"),
    (b"expr 0002 = 2", b"1"),
    (b"expr 1 '|' 1 / 0", b"1"),
    (b"expr abc : 'a.*'", b"3"),
    (b"expr abc : 'b.*'; echo $?", b"0\n1"),
    (b"expr 1 / 0; echo $?", b"expr: division by zero\n2"),
    (b"getconf EXPR_NEST_MAX", b"32"),
    (rb"""expr "$(head -c4 /etc/passwd)" : '\(ro\)..'""", b"ro"),
    (rb"expr abc : 'a\(z\)*'; echo $?", b"\n1"),
)
expr_commands = b"".join(command + b"\n" for command, _ in expr_cases) + b"exit\n"
expr_deep = b"echo '" + b"( " * 32 + b"1" + b" )" * 32 + b"' | xargs expr"
expr_deep_commands = expr_deep + b"\nexit\n"
expr_deep_expected = b"$ " + expr_deep + b"\n1\n$ exit\nconsole: stopped\n"
expr_expected = b"".join(
    b"$ " + command + b"\n" + output + b"\n" for command, output in expr_cases
) + b"$ exit\nconsole: stopped\n"
paste_cases = (
    (rb"printf 'a\nb\n' >/tmp/a; printf 'x\n' >/tmp/b", b""),
    (b"paste -d , /tmp/a /tmp/b", b"a,x\nb,\n"),
    (b"touch /tmp/empty; paste -s /tmp/empty /tmp/a", b"\na\tb\n"),
    (rb"printf '\nb\nc\n' | paste -d '\0,' - - -", b"b,c\n"),
    (rb"printf 'x\n' | paste - -", b"x\t\n"),
    (b"paste /tmp/a /missing; echo $?", b"paste: /missing: cannot open input\n1\n"),
)
paste_more_cases = (
    (b"paste -d, /etc/passwd /etc/group", b"root:*:0:0:root:/root:/bin/sh,root:*:0:\n"),
    (rb"printf 'a\nb\n' | paste -s - -", b"a\tb\n\n"),
    (b"paste -s /missing /etc/group; echo $?", b"paste: /missing: cannot open input\nroot:*:0:\n1\n"),
    (rb"printf '%8193s\n' x | paste - - | wc -c", b"8195\n"),
)
paste_twelve = ((b"paste" + b" /etc/group" * 12 + b" | wc -c", b"120\n"),)
paste_locale_cases = (
    (r"printf 'a\nb\nc\nd\ne\n' | LC_ALL=C.UTF-8 paste -sd '🙂\0é' -".encode(),
     "a🙂bcéd🙂e\n".encode()),
    (r"printf 'a\nb\nc\nd\n' | LC_CTYPE=C.UTF-8 paste -d 'é,' - -".encode(),
     "aéb\ncéd\n".encode()),
    (r"printf 'a\nb\nc\nd\n' | LC_ALL=C LC_CTYPE=C.UTF-8 paste -sd 'é,' -".encode(),
     b"a\xc3b\xa9c,d\n"),
)

comm_cases = (
    (rb"printf '\na\na\nb\nz\n' >/tmp/a; printf '\na\nc\nz\nz\n' >/tmp/b", b""),
    (b"comm /tmp/a /tmp/b", b"\t\t\n\t\ta\na\nb\n\tc\n\t\tz\n\tz\n"),
    (b"comm -1 /tmp/a /tmp/b", b"\t\n\ta\nc\n\tz\nz\n"),
    (b"comm -3 /tmp/a /tmp/b", b"a\nb\n\tc\n\tz\n"),
    (b"comm -123 /tmp/a /tmp/b; echo $?", b"0\n"),
)
comm_pipe_cases = (
    (b"sort /etc/passwd | comm -12 - /etc/passwd", b"root:*:0:0:root:/root:/bin/sh\n"),
    (rb"printf 'root:*:0:\n' | comm -12 /etc/group -", b"root:*:0:\n"),
    (b"comm -- /missing /etc/group; echo $?", b"comm: cannot compare inputs or write output\n1\n"),
)

comm_long_cases = (
    (rb"printf '%8193s\n' x | comm -23 - /etc/group | wc -c", b"8194\n"),
)

comm_closed_stdin = (
    (b"comm /etc/group - 0<&-; echo $?", b"comm: cannot compare inputs or write output\n1\n"),
)

sync_cases = (
    (b"printf payload >/tmp/sync-data && sync && cat /tmp/sync-data", b"payload"),
    (b"sync --; echo $?", b"0\n"),
    (b"sync unexpected; echo $?", b"sync: usage: sync\n2\n"),
)
cat_unbuffered_cases = (
    (b"printf '%8192s' x >/tmp/cat-input", b""),
    (b"cat -u /tmp/cat-input >/tmp/cat-copy && cmp /tmp/cat-input /tmp/cat-copy; echo $?", b"0\n"),
    (b"mkfifo /tmp/cat-ack", b""),
    (b"{ printf x; read ack </tmp/cat-ack; printf y; } | cat -u | "
     b"{ head -c 1; echo ok >/tmp/cat-ack; cat; }", b"xy"),
)
fold_cases = (
    (b"fold -w10 /etc/passwd", b"root:*:0:0\n:root:/roo\nt:/bin/sh\n"),
    (rb"printf 'ab cd ef\n\n' | fold -sw4", b"ab \ncd \nef\n\n"),
    (rb"printf 'ab\txyz\n' | fold -sw10", b"ab\t\nxyz\n"),
    (rb"printf 'ab\txyz\n' | fold -bw4", b"ab\tx\nyz\n"),
    (b"printf abcd | fold -w3", b"abc\nd"),
    (b"fold -w0; echo $?", b"fold: usage: fold [-bs] [-w width] [file ...]\n1\n"),
)
fold_locale_cases = (
    (rb"printf 'a\347\225\214b\n' | LC_ALL=C.UTF-8 fold -w3", "a界\nb\n".encode()),
    (rb"printf 'a\314\201b\n' | LC_ALL=C.UTF-8 fold -w1", "a\u0301\nb\n".encode()),
    (rb"printf '\303\251x\n' | LC_ALL=C.UTF-8 fold -bw2", "é\nx\n".encode()),
)
fold_locale_break_cases = (
    (rb"printf 'a\342\200\203bc\n' | LC_ALL=C.UTF-8 fold -sw3", "a\u2003\nbc\n".encode()),
    (rb"printf 'ab\b\347\225\214x\n' | LC_ALL=C.UTF-8 fold -w3", "ab\b界\nx\n".encode()),
)
fold_control_cases = (
    (rb"printf 'abcd\bXY\n' | fold -w4 >/tmp/f", b""),
    (rb"printf 'abcd\bX\nY\n' >/tmp/f-expected", b""),
    (b"cmp /tmp/f /tmp/f-expected; echo $?", b"0\n"),
    (rb"printf 'abcd\rXYZ12\n' | fold -w4 >/tmp/f", b""),
    (rb"printf 'abcd\rXYZ1\n2\n' >/tmp/f-expected", b""),
    (b"cmp /tmp/f /tmp/f-expected; echo $?", b"0\n"),
)
fold_stream_cases = (
    (b"mkfifo /tmp/fold-ack", b""),
    (b"{ printf '%4096s' x; read ack </tmp/fold-ack; } | fold -w80 | "
     b"{ head -c 4096 >/dev/null; echo ok >/tmp/fold-ack; wc -c; }", b"51\n"),
)
fold_long_cases = (
    (rb"printf '%8193s\n' x | fold -bw4096 | wc -l", b"3\n"),
)
fold_boundary_cases = (
    (rb"printf '%4095s\347\225\214z\n' x >/tmp/fb", b""),
    (rb"printf '%4095s\n\347\225\214z\n' x >/tmp/fe", b""),
    (b"for arg in -w4096 -bw4096; do LC_ALL=C.UTF-8 fold $arg /tmp/fb | cmp - /tmp/fe; echo $?; done",
     b"0\n0\n"),
)

expand_cases = (
    (rb"printf 'a\tb\tc\tZ\n' >/tmp/tabs", b""),
    (b"expand -t '2 4' /tmp/tabs", b"a b c Z\n"),
    (b"expand /etc/group", b"root:*:0:\n"),
    (rb"printf 'x\by\tz\n' | expand -t4 | wc -c", b"8\n"),
    (b"expand -t 4,3; echo $?", b"expand: 4,3: invalid or oversized tab list\n1\n"),
)
unexpand_cases = (
    (rb"printf '        x       y\n' >/tmp/tabs", b""),
    (b"unexpand /tmp/tabs", b"\tx       y\n"),
    (b"unexpand -a /tmp/tabs | expand", b"        x       y\n"),
    (b"unexpand -a /tmp/tabs", b"\tx\ty\n"),
    (rb"printf 'x      \t y' | unexpand -t2,4", b"x\t\t   \t y"),
    (rb"printf '1234567 x  y\n' | unexpand -a", b"1234567 x  y\n"),
)
expand_locale_cases = (
    (rb"printf '\347\225\214\tX\n' | LC_ALL=C.UTF-8 expand -t4", "界  X\n".encode()),
    (rb"printf 'a\314\201\tX\n' | LC_ALL=C.UTF-8 expand -t4", "a\u0301   X\n".encode()),
    (rb"printf '\347\225\214\tX\n' | LC_ALL=C LC_CTYPE=C.UTF-8 expand -t4", "界 X\n".encode()),
)
unexpand_locale_cases = (
    (rb"printf '\347\225\214  X\n' | LC_ALL=C.UTF-8 unexpand -t4", "界\tX\n".encode()),
    (rb"printf 'a\314\201   X\n' | LC_ALL=C.UTF-8 unexpand -t4 | LC_ALL=C.UTF-8 expand -t4",
     "a\u0301   X\n".encode()),
    (rb"printf 'ab\342\200\203 X\n' | LC_ALL=C.UTF-8 unexpand -t4", b"ab\tX\n"),
)
unexpand_locale_limits = (
    (rb"printf '\342\200\203\342\200\203X\n' | LC_ALL=C.UTF-8 unexpand -t2", b"\tX\n"),
    (rb"printf 'ab\342\200\203X\n' | LC_ALL=C.UTF-8 unexpand -t3", "ab\u2003X\n".encode()),
    (rb"printf '\347\225\214\tX\342\200\203\342\200\203Y\n' | LC_ALL=C.UTF-8 unexpand -t2,4",
     "界\tX\u2003\u2003Y\n".encode()),
)

join_cases = (
    (rb"printf 'a x\na y\nb q\nd w\n' >/tmp/a; printf 'a 1\na 2\nc 3\nd 4\n' >/tmp/b", b""),
    (b"join /tmp/a /tmp/b", b"a x 1\na x 2\na y 1\na y 2\nd w 4\n"),
    (b"join -a1 -a2 -e? -o0,1.2,2.2 /tmp/a /tmp/b",
     b"a x 1\na x 2\na y 1\na y 2\nb q ?\nc ? 3\nd w 4\n"),
    (b"join -v1 -v2 /tmp/a /tmp/b", b"b q\nc 3\n"),
)
join_pipe_cases = (
    (b"join -t: -1 3 -2 3 -o 0,1.1,2.1 /etc/passwd /etc/group", b"0:root:root\n"),
    (rb"printf 'r:k:\n' >/tmp/right; printf 'k::l\n' | join -t: -2 2 -o '0 1.2 2.1 2.3' -e '?' - /tmp/right",
     b"k:?:r:?\n"),
    (b"join -o 1.0 /etc/passwd /etc/group; echo $?",
     b"join: usage: join [-a file|-v file] [-e string] [-o list] [-t char] [-1 field] [-2 field] file1 file2\n1\n"),
)
join_locale_cases = (
    (rb"printf 'a\342\200\203L\n' >/tmp/a; printf 'a\tR\n' >/tmp/b", b""),
    (b"LC_CTYPE=C.UTF-8 join /tmp/a /tmp/b", b"a L R\n"),
    (b"LC_ALL=C LC_CTYPE=C.UTF-8 join /tmp/a /tmp/b", b""),
    ("printf 'a││L\\n' >/tmp/a; printf 'a│R\\n' | LC_ALL=C.UTF-8 join -t '│' /tmp/a -".encode(),
     "a││L│R\n".encode()),
)
join_locale_sort_cases = (
    (rb"printf 'L\342\200\203b\n\tX\342\200\203 \ta\342\200\203\n' >/tmp/a; printf 'a A\nb B\n' >/tmp/b", b""),
    ("LC_CTYPE=C.UTF-8 sort -b -k2,2 /tmp/a | LC_CTYPE=C.UTF-8 join -1 2 -o '0\u20031.1,2.2' - /tmp/b".encode(),
     b"a X A\nb L B\n"),
)

tr_cases = (
    (b"tr '[:lower:]' '[:upper:]' </etc/passwd", b"ROOT:*:0:0:ROOT:/ROOT:/BIN/SH\n"),
    (rb"printf 'aabbccc!\n' | tr -s a-c '[x*]y'", b"xy!\n"),
    (rb"printf 'a1xx11b222\n' | tr -ds '[=x=]' '[:digit:]'", b"a1b2\n"),
    (rb"printf 'aabbcc\n' | tr -Cs a", b"aabc\n"),
)
tr_binary_cases = (
    (rb"printf 'a\000b\377\377\n' | tr -ds '\000' '\377' | wc -c", b"4\n"),
    (rb"printf 'abcd\n' | tr a-d '[q*03]z'", b"qqqz\n"),
    (rb"printf 'abCD123!\n' | tr -cd '[[:alpha:]]'", b"abCD"),
    (rb"printf '%4097s' '' | tr -s ' ' | wc -c", b"1\n"),
)
tr_ascii_cases = ((rb"printf 'a\377b' | LC_ALL=C.ASCII tr -Cd a; echo", b"a\xff\n"),)
tr_collation_cases = (
    (rb"printf 'LC_COLLATE\norder_start\n<b>\n<a>\nUNDEFINED\norder_end\nEND LC_COLLATE\n'|localedef -f ASCII /tmp/t >/dev/null", b""),
    (b"export LOCPATH=/tmp LC_COLLATE=t", b""),
    (b"printf ab|tr -C x '12[3*]';echo", b"21\n"),
    (b"printf ab|tr -c x '12[3*]';echo", b"33\n"),
)
tr_case_mapping_cases = (
    (rb"printf 'LC_CTYPE\ntoupper (a,C)\nEND LC_CTYPE\n'|localedef -f ASCII /tmp/t >/dev/null", b""),
    (b"export LOCPATH=/tmp LC_CTYPE=t", b""),
    (rb"printf 'aaBBbz!\n'|tr -s '[:lower:]!' '[:upper:]?'", b"CBBbz?\n"),
    (rb"printf 'CCBB\n'|tr -s '[:upper:]' '[:lower:]'", b"aBB\n"),
)
tr_utf8_filter_cases = (
    ("printf 'éêë\\n'|LC_ALL=C.UTF-8 tr -d ê".encode(), "éë\n".encode()),
    ("printf 'éééXéé\\n'|LC_ALL=C.UTF-8 tr -s '\\303\\251'".encode(), "éXé\n".encode()),
    ("printf 'ЖéЖЖ\\n'|LC_ALL=C.UTF-8 tr -ds é '[:alpha:]'".encode(), "Ж\n".encode()),
    ("printf 'éêé'|LC_ALL=C.UTF-8 tr -Cd é '[:ignored:]';echo".encode(), "éé\n".encode()),
)
tr_utf8_boundary_cases = (
    ("printf '%4095s%s' '' éé|LC_ALL=C.UTF-8 tr -s é|wc -c".encode(), b"4097\n"),
    ("printf 'aé💡é💡\\n'|LC_ALL=C.UTF-8 tr -ds '[:alpha:]' '[💡*]'".encode(), "💡\n".encode()),
)
tr_utf8_equivalence_cases = (
    (rb"printf 'LC_COLLATE\norder_start\n<a>\n<U00E0> <a>\nUNDEFINED\norder_end\nEND LC_COLLATE\n'|localedef -f UTF-8 /tmp/t >/dev/null", b""),
    ("printf 'aàb\\n'|LOCPATH=/tmp LC_CTYPE=C.UTF-8 LC_COLLATE=t tr -d '[=a=]'".encode(), b"b\n"),
)
tr_utf8_translation_cases = (
    ("printf 'éàé\\n'|LC_ALL=C.UTF-8 tr éà 💡x".encode(), "💡x💡\n".encode()),
    ("printf 'ааёб!\\n'|LC_ALL=C.UTF-8 tr -s '[:lower:]!' '[:upper:]?'".encode(), "АЁБ?\n".encode()),
    ("printf 'абвг\\n'|LC_ALL=C.UTF-8 tr а-г 'x[💡*]y'".encode(), "x💡💡y\n".encode()),
    (rb"printf '\340\270\n'|LC_ALL=ru_RU.CP1251 tr '[:lower:]' '[:upper:]'", b"\xc0\xa8\n"),
)
tr_utf8_translation_boundary = (
    ("printf '%4095s%s' '' éé|LC_ALL=C.UTF-8 tr -s é 💡|wc -c".encode(), b"4099\n"),
)
tr_utf8_translation_empty = (
    (rb"printf 'LC_CTYPE\ncharclass Empty\nEND LC_CTYPE\n'|localedef -f UTF-8 /tmp/t >/dev/null", b""),
    ("printf 'éé\\n'|LOCPATH=/tmp LC_CTYPE=t tr -s '[:Empty:]' '[é*]'".encode(), "éé\n".encode()),
)
tr_utf8_complement_cases = (
    ("printf 'abé😀!'|LC_ALL=C.UTF-8 tr -Cs '\\000-\\140' '12[💡*]';echo".encode(), "12💡!\n".encode()),
    (rb"printf '\364\217\277\277'|LC_ALL=C.UTF-8 tr -C x '[a*]Z';echo", b"Z\n"),
    ("printf é|LC_ALL=C.UTF-8@unicode tr -C x '12[3*]';echo".encode(), b"3\n"),
)
tr_utf8_complement_collation = (
    (rb"printf 'LC_COLLATE\norder_start\n<b>\n<a>\nUNDEFINED\norder_end\nEND LC_COLLATE\n'|localedef -f ASCII /tmp/t >/dev/null", b""),
    ("printf 'abéx'|LOCPATH=/tmp LC_CTYPE=C.UTF-8 LC_COLLATE=t tr -C x '12[3*]';echo".encode(), b"213x\n"),
)

od_cases = (
    (b"od -Ax -tx1 -N4 /etc/passwd", b"000000 72 6f 6f 74\n000004\n"),
    (b"printf abc >/tmp/od-a; printf defghi >/tmp/od-b", b""),
    (b"od -Ad -j2 -N4 -txS /tmp/od-a /tmp/od-b", b"0000002 6463 6665\n0000006\n"),
    (b"od -j20 /tmp/od-a /tmp/od-b; echo $?", b"od: cannot skip past end of combined input\n1\n"),
    (b"od -N0 /missing; echo $?", b"od: /missing: cannot process input or write output\n1\n"),
)
od_pipe_cases = (
    (b"printf abc | od -b +1.", b"0000001 142 143\n0000003\n"),
    (rb"printf '\000\000\300\077' | od -An -tfF", b"            1.5e0\n"),
    (rb"printf 'A\377' | od -An -tcx1", b"   A 377\n 41 ff\n"),
    (b"printf '%032d' 0 | od -Ax -tx8",
     b"000000 3030303030303030 3030303030303030\n*\n000020\n"),
)
od_character_cases = (
    ("printf 'é界\\n'|LC_ALL=C.UTF-8 od -An -tcx1".encode(), "   é  **  界  **  **  \\n\n c3 a9 e7 95 8c 0a\n".encode()),
    ("printf é|LC_ALL=C LC_CTYPE=C.UTF-8 od -An -tc".encode(), b" 303 251\n"),
    (rb"printf '\340'|LC_ALL=ru_RU.CP1251 od -An -tc", b"   \xe0\n"),
    ("printf é|LC_ALL=C.UTF-8 od -An -tc -N1".encode(), b" 303\n"),
)
od_character_boundaries = (
    ("printf '%015d%s' 0 界x|LC_ALL=C.UTF-8 od -An -tc".encode(), b"   0" * 15 + "  界\n  **  **   x\n".encode()),
    (rb"printf '\303' >/tmp/a;printf '\251x' >/tmp/b", b""),
    (b"LC_ALL=C.UTF-8 od -An -tc /tmp/a /tmp/b", "   é  **   x\n".encode()),
)
od_character_repeats = (
    (rb"printf '%015d\303\251%014d\303\251%014d\303\240' 0 0 0|LC_ALL=C.UTF-8 od -An -tc",
     b"   0" * 15 + "   é\n  **".encode() + b"   0" * 14 + "   é\n  **".encode()
     + b"   0" * 14 + "   à\n  **\n".encode()),
    (b"printf '%032d' 0|LC_ALL=C.UTF-8 od -An -tc", b"   0" * 16 + b"\n*\n"),
)
od_numeric_cases = (
    (rb"printf '\000\000\300\077'|LC_NUMERIC=ru_RU.UTF-8 od -An -tfFx4", b"            1,5e0\n 3fc00000\n"),
    (rb"printf '\000\000\300\077'|LC_ALL=C LC_NUMERIC=ru_RU.UTF-8 od -An -tfF", b"            1.5e0\n"),
    (rb"printf '\000\000\000\000\000\000\002\300'|LANG=ru_RU.CP1251 od -An -tfD", b" " * 18 + b"-2,25e0\n"),
)
od_numeric_installed = (
    (rb"""printf 'LC_NUMERIC\ndecimal_point ":"\nEND LC_NUMERIC\n'|localedef -f ASCII /tmp/n >/dev/null""", b""),
    (rb"printf '\000\000\300\077'|LOCPATH=/tmp LC_NUMERIC=n od -An -tfF", b"            1:5e0\n"),
)
locale_numeric_codepages = (
    (b"for v in CP1251 KOI8-R CP866 ISO-8859-5;do LC_NUMERIC=ru_RU.$v locale -k LC_NUMERIC;done",
     b"".join(b'decimal_point=","\nthousands_sep="' + sep + b'"\ngrouping=3;0\n'
              for sep in (b"\xa0", b"\x9a", b"\xff", b"\xa0"))),
)
locale_numeric_copy = (
    (rb"""printf 'LC_NUMERIC\ncopy "ru_RU.CP1251"\nEND LC_NUMERIC\n'|localedef -f UTF-8 /tmp/n >/dev/null""", b""),
    (b"LOCPATH=/tmp LC_NUMERIC=n locale -k LC_NUMERIC",
     'decimal_point=","\nthousands_sep="\u00a0"\ngrouping=3;0\n'.encode()),
)
locale_numeric_override = (
    (rb"""printf 'LC_NUMERIC\ndecimal_point ":"\nEND LC_NUMERIC\n'|localedef -f CP1251 /tmp/ru_RU.CP1251 >/dev/null""", b""),
    (b"LOCPATH=/tmp LC_NUMERIC=ru_RU.CP1251 locale -k decimal_point", b'decimal_point=":"\n'),
)

nl_cases = (
    (b"nl -b 'p^root:' /etc/passwd", b"     1\troot:*:0:0:root:/root:/bin/sh\n"),
    (rb"printf 'skip\nabab\n\n' | nl -b 'p^\(ab\)\1$' -w1 -s:", b"skip\n1:abab\n\n"),
    (rb"printf 'a\n \n\t\n\nb\n' | nl -ba -l2 -w1 -s:", b"1:a\n \n2:\t\n\n3:b\n"),
    (b"printf tail | nl -nln -w3 -s:", b"1  :tail"),
)
nl_page_cases = (
    (rb"printf '::::::\nH\n::::\nB\n::\nF\n::::::\nZ\n' >/tmp/nl", b""),
    (b"nl -d:: -ha -fa -w1 -s: /tmp/nl", b"\n1:H\n\n2:B\n\n3:F\n\n1:Z\n"),
    (b"nl -p -d:: -ha -fa -v -2 -i -3 -nrz -w4 -s: /tmp/nl",
     b"\n-002:H\n\n-005:B\n\n-008:F\n\n-011:Z\n"),
)
nl_locale_pages = (
    (r"printf 'é🙂é🙂é🙂\nH\né🙂é🙂\nB\né🙂\nF\n' | LC_ALL=C.UTF-8 nl -dé🙂 -ha -fa -w1 -s:".encode(),
     b"\n1:H\n\n2:B\n\n3:F\n"),
    (r"printf '§:§:\nB\n' | LC_ALL=C.UTF-8 nl -d§ -w1 -s:".encode(), b"\n1:B\n"),
)
nl_locale_text = (
    ("printf '\u2003\\n\\nx\\n' | LC_ALL=C.UTF-8 nl -ba -l2 -w1 -s:".encode(),
     "\u2003\n1:\n2:x\n".encode()),
    (r"printf 'Ж\nx\né\n' | LC_ALL=C.UTF-8 nl -b 'p^[[:upper:]]$' -w1 -s:".encode(),
     "1:Ж\nx\né\n".encode()),
    (br"printf '\300\nb\n' | LC_ALL=ru_RU.CP1251 nl -b 'p^[[:upper:]]$' -w1 -s:",
     b"1:\xc0\nb\n"),
)
nl_locale_collation = (
    (br"printf 'LC_COLLATE\norder_start\n<a>\n<A> <a>\nUNDEFINED\norder_end\nEND LC_COLLATE\n' | localedef -f UTF-8 /tmp/nl-locale >/dev/null", b""),
    (br"printf 'A\nb\n' | LOCPATH=/tmp LC_COLLATE=nl-locale nl -b 'p[[=a=]]' -w1 -s:",
     b"1:A\nb\n"),
)

split_cases = (
    (rb"printf 'a\nb\nc' >/tmp/in; split -l2 /tmp/in /tmp/p-", b""),
    (b"cat /tmp/p-aa /tmp/p-ab", b"a\nb\nc"),
    (b"mkdir /tmp/parts; printf abcdefg | split -a1 -b3 - /tmp/parts/", b""),
    (b"wc -c /tmp/parts/a /tmp/parts/b /tmp/parts/c", b"3 /tmp/parts/a\n3 /tmp/parts/b\n1 /tmp/parts/c\n7 total\n"),
)
split_guard_cases = (
    (b"split /dev/null /tmp/empty; test ! -e /tmp/emptyaa; echo $?", b"0\n"),
    (b"printf 'keep' >/tmp/source; ln /tmp/source /tmp/p-aa", b""),
    (b"split -b1 /tmp/source /tmp/p-; echo $?", b"split: /tmp/p-: output aliases the input or is not a regular file\n1\n"),
    (b"cat /tmp/source", b"keep"),
    (b"split -a256 /tmp/source /tmp/p-; echo $?", b"split: /tmp/p-: output name is too long\n1\n"),
)

def command_session(cases):
    script = b"".join(command + b"\n" for command, _ in cases) + b"exit\n"
    transcript = b"".join(b"$ " + command + b"\n" + output for command, output in cases)
    return script, transcript + b"$ exit\nconsole: stopped\n"

commands = (b"head -c4 /etc/passwd\n"
            b"id\nid -Gn root\ncd\npwd\ncd ~root\npwd\nuname\nuname -a\nuname -vms\n"
            b"uname --\nuname -ax\nprintf '%s\\n' \"$?\"\nuname value\nprintf '%s\\n' \"$?\"\nexit\n")
expected = (b"$ head -c4 /etc/passwd\nroot"
            b"$ id\nuid=0(root) gid=0(root)\n$ id -Gn root\nroot\n"
            b"$ cd\n$ pwd\n/root\n$ cd ~root\n$ pwd\n/root\n$ uname\nDCPU-32\n"
            b"$ uname -a\nDCPU-32 dcpu32 " + release + b" " + version + b" dcpu32\n"
            b"$ uname -vms\nDCPU-32 " + version + b" dcpu32\n$ uname --\nDCPU-32\n"
            b"$ uname -ax\nuname: usage: uname [-amnrsv]\n$ printf '%s\\n' \"$?\"\n2\n"
            b"$ uname value\nuname: usage: uname [-amnrsv]\n$ printf '%s\\n' \"$?\"\n2\n"
            b"$ exit\nconsole: stopped\n")
dirname_cases = (
    (b'"/tmp//$(echo \'a\\0377b\')///leaf/"', b"/tmp//a\xffb"),
    (b"/src//bin///sh///", b"/src//bin"),
    (b"sh", b"."),
    (b"/sh/", b"/"),
    (b"//", b"/"),
    (b"''", b"."),
    (b"-- -src/sh", b"-src"),
    (b"a b", b"dirname: usage: dirname string"),
    (b"", b"dirname: usage: dirname string"),
)


def utility_session(name, cases):
    session = [(name + b" " + args + b"\n", output) for args, output in cases]
    script = b"".join(command for command, _ in session) + b"exit\n"
    transcript = b"".join(b"$ " + command + output + b"\n" for command, output in session)
    return script, transcript + b"$ exit\nconsole: stopped\n"


echo_commands = (b"echo\necho -n -- '' end\necho 'A\\0102\\c' ignored\n"
                 b"echo 'x\\0000y' | wc -c\necho 'a\\nb' >/tmp/out\ncat /tmp/out\n"
                 b"x=12345678; x=$x$x$x$x; x=$x$x$x$x; echo $x$x$x$x | wc -c\nexit\n")
echo_expected = (b"$ echo\n\n$ echo -n -- '' end\n-n --  end\n$ echo 'A\\0102\\c' ignored\nAB"
                 b"$ echo 'x\\0000y' | wc -c\n4\n$ echo 'a\\nb' >/tmp/out\n"
                 b"$ cat /tmp/out\na\nb\n$ x=12345678; x=$x$x$x$x; x=$x$x$x$x; echo $x$x$x$x | wc -c\n"
                 b"513\n$ exit\nconsole: stopped\n")

status_commands = (b"PATH=/missing true ignored && /bin/echo yes\n"
                   b"PATH=/missing false -- || /bin/echo $?\n"
                   b"/bin/true ignored; /bin/echo $?\n/bin/false --; /bin/echo $?\nexit\n")
status_expected = (b"$ PATH=/missing true ignored && /bin/echo yes\nyes\n"
                   b"$ PATH=/missing false -- || /bin/echo $?\n1\n"
                   b"$ /bin/true ignored; /bin/echo $?\n0\n$ /bin/false --; /bin/echo $?\n1\n"
                   b"$ exit\nconsole: stopped\n")

pwd_commands = (b"mkdir /tmp/dir\nln -s /tmp/dir /tmp/link\ncd /tmp/dir\n"
                b"PWD=/tmp/link pwd -PL\nPWD=/tmp/link /bin/pwd\nPWD=/tmp/link pwd -LP\n"
                b"PWD=/tmp pwd -L\nPWD=/tmp/link/. /bin/pwd -L\nexit\n")
pwd_expected = (b"$ mkdir /tmp/dir\n$ ln -s /tmp/dir /tmp/link\n$ cd /tmp/dir\n"
                b"$ PWD=/tmp/link pwd -PL\n/tmp/link\n$ PWD=/tmp/link /bin/pwd\n/tmp/link\n"
                b"$ PWD=/tmp/link pwd -LP\n/tmp/dir\n$ PWD=/tmp pwd -L\n/tmp/dir\n"
                b"$ PWD=/tmp/link/. /bin/pwd -L\n/tmp/dir\n$ exit\nconsole: stopped\n")

cd_commands = (b"mkdir -p /tmp/a/b\nln -s /tmp/a/b /tmp/link\ncd /tmp/link\npwd\npwd -P\n"
               b"cd ..\npwd\ncd -\ncd -P ..\npwd\ncd missing/..\npwd\nexit\n")
cd_expected = (b"$ mkdir -p /tmp/a/b\n$ ln -s /tmp/a/b /tmp/link\n$ cd /tmp/link\n"
               b"$ pwd\n/tmp/link\n$ pwd -P\n/tmp/a/b\n$ cd ..\n$ pwd\n/tmp\n"
               b"$ cd -\n/tmp/link\n$ cd -P ..\n$ pwd\n/tmp/a\n"
               b"$ cd missing/..\ncd: missing/..: cannot change directory\n$ pwd\n/tmp/a\n"
               b"$ exit\nconsole: stopped\n")

cdpath_commands = (b"mkdir -p /tmp/a/b\nln -s /tmp/a/b /tmp/link\nCDPATH=/tmp cd link\n"
                   b"echo \"$PWD\"\ncd -LP ..\npwd\ntouch f\ncd f/..\npwd\nexit\n")
cdpath_expected = (b"$ mkdir -p /tmp/a/b\n$ ln -s /tmp/a/b /tmp/link\n"
                   b"$ CDPATH=/tmp cd link\n/tmp/link\n$ echo \"$PWD\"\n/tmp/link\n"
                   b"$ cd -LP ..\n$ pwd\n/tmp/a\n$ touch f\n"
                   b"$ cd f/..\ncd: f/..: cannot change directory\n$ pwd\n/tmp/a\n$ exit\nconsole: stopped\n")

cdpath_lookup_commands = (
    b"mkdir -p /tmp/a/deep /tmp/a/t /tmp/b/t\nln -s /tmp/a/deep /tmp/link\nln -s loop /tmp/loop\n"
    b"CDPATH=/tmp/loop:/tmp/b cd t\ncd /\nCDPATH=/tmp/link/..:/tmp/b cd t; echo $?\npwd\n"
    b"CDPATH=:/tmp/b cd tmp\npwd\nexit\n"
)
cdpath_lookup_expected = (
    b"$ mkdir -p /tmp/a/deep /tmp/a/t /tmp/b/t\n$ ln -s /tmp/a/deep /tmp/link\n$ ln -s loop /tmp/loop\n"
    b"$ CDPATH=/tmp/loop:/tmp/b cd t\n/tmp/b/t\n$ cd /\n"
    b"$ CDPATH=/tmp/link/..:/tmp/b cd t; echo $?\ncd: t: cannot change directory\n1\n"
    b"$ pwd\n/\n$ CDPATH=:/tmp/b cd tmp\n$ pwd\n/tmp\n$ exit\nconsole: stopped\n"
)

long_directory = b"d=xxxxxxxxxx\nd=" + b"$d" * 11 + b"; d=$d$d\n"
deep_cd = b'for n in 1 2 3 4; do mkdir "$d" && cd "$d" || exit 9; done\n'
deep_parent = b"/tmp" + (b"/" + b"x" * 220) * 4
deep_path = deep_parent + b"/" + b"x" * 220
cd_error_commands = (
    b"cd /tmp\ncd -Pe .; echo $?\ncd -e .; echo $?\n"
    b"cd -Pe /missing; echo $?\n"
    + long_directory + deep_cd
    + b'mkdir "$d"\ncd -Pe "$d"; echo $?\n'
      b'/bin/pwd -P\ncd -P ..\necho "$OLDPWD"\nexit\n'
)
cd_error_expected = (
    b"$ cd /tmp\n$ cd -Pe .; echo $?\n0\n$ cd -e .; echo $?\n0\n"
    b"$ cd -Pe /missing; echo $?\ncd: /missing: cannot change directory\n2\n"
    + b"".join(b"$ " + line for line in long_directory.splitlines(keepends=True)) + b"$ " + deep_cd
    + b'$ mkdir "$d"\n$ cd -Pe "$d"; echo $?\n0\n$ /bin/pwd -P\n'
    + deep_path + b'\n$ cd -P ..\n$ echo "$OLDPWD"\n'
    + deep_path + b"\n$ exit\nconsole: stopped\n"
)

cd_long_logical_commands = (
    b"cd /tmp\n" + long_directory + deep_cd
    + b'mkdir "$d"; cd "$d"\nln -s . l; cd l\npwd\npwd -P\ncd ..\npwd\ncd -\npwd\nexit\n'
)
cd_long_logical_expected = (
    b"$ cd /tmp\n" + b"".join(b"$ " + line for line in long_directory.splitlines(keepends=True)) + b"$ " + deep_cd
    + b'$ mkdir "$d"; cd "$d"\n$ ln -s . l; cd l\n$ pwd\n' + deep_path + b"/l\n"
    + b"$ pwd -P\n" + deep_path + b"\n$ cd ..\n$ pwd\n" + deep_path
    + b"\n$ cd -\n" + deep_path + b"/l\n$ pwd\n" + deep_path + b"/l\n$ exit\nconsole: stopped\n"
)

child_pwd_commands = (b"mkdir -p /tmp/a/b\nln -s /tmp/a/b /tmp/link\ncd /tmp/link\n"
                      b"sh -c 'pwd; /bin/pwd; pwd -P; cd ..; pwd'\n"
                      b"PWD=/tmp sh -c 'echo \"$PWD\"'\nexit\n")
child_pwd_expected = (b"$ mkdir -p /tmp/a/b\n$ ln -s /tmp/a/b /tmp/link\n$ cd /tmp/link\n"
                      b"$ sh -c 'pwd; /bin/pwd; pwd -P; cd ..; pwd'\n/tmp/link\n/tmp/link\n/tmp/a/b\n/tmp\n"
                      b"$ PWD=/tmp sh -c 'echo \"$PWD\"'\n/tmp/a/b\n$ exit\nconsole: stopped\n")

libc_catalog_cases = (
    (b"LC_MESSAGES=de_DE gettext -s -d libc 'No such file or directory'",
     b"Datei oder Verzeichnis nicht gefunden\n"),
    (b"LC_MESSAGES=C gettext -s -d libc 'No such file or directory'",
     b"No such file or directory\n"),
)
libc_catalog_session = command_session(libc_catalog_cases)


with tempfile.TemporaryDirectory() as directory:
    events = Path(directory) / "uart.events"
    for script, transcript in ((commands, expected), utility_session(b"basename", basename_cases),
                               utility_session(b"dirname", dirname_cases), (echo_commands, echo_expected),
                               (status_commands, status_expected), (pwd_commands, pwd_expected),
                               (cd_commands, cd_expected), (cdpath_commands, cdpath_expected),
                               (cdpath_lookup_commands, cdpath_lookup_expected),
                               (cd_error_commands, cd_error_expected), (cd_long_logical_commands, cd_long_logical_expected),
                               (child_pwd_commands, child_pwd_expected), (logname_commands, logname_expected),
                               libc_catalog_session,
                               (grep_commands, grep_expected), (grep_status_commands, grep_status_expected),
                               (grep_reference_commands, grep_reference_expected), (expr_commands, expr_expected),
                               (expr_deep_commands, expr_deep_expected), command_session(paste_cases),
                               command_session(paste_more_cases), command_session(paste_twelve),
                               command_session(paste_locale_cases),
                               command_session(comm_cases), command_session(comm_pipe_cases),
                               command_session(comm_closed_stdin), command_session(comm_long_cases),
                               command_session(sync_cases), command_session(cat_unbuffered_cases), command_session(fold_cases), command_session(fold_stream_cases),
                               command_session(fold_control_cases), command_session(fold_locale_cases), command_session(fold_long_cases),
                               command_session(fold_locale_break_cases), command_session(fold_boundary_cases),
                               command_session(expand_cases), command_session(unexpand_cases),
                               command_session(expand_locale_cases), command_session(unexpand_locale_cases),
                               command_session(unexpand_locale_limits),
                               command_session(join_cases), command_session(join_pipe_cases),
                               command_session(join_locale_cases), command_session(join_locale_sort_cases),
                               command_session(tr_cases), command_session(tr_binary_cases), command_session(tr_collation_cases),
                               command_session(tr_ascii_cases), command_session(tr_case_mapping_cases),
                               command_session(tr_utf8_filter_cases), command_session(tr_utf8_boundary_cases),
                               command_session(tr_utf8_equivalence_cases),
                               command_session(tr_utf8_translation_cases), command_session(tr_utf8_translation_boundary),
                               command_session(tr_utf8_translation_empty),
                               command_session(tr_utf8_complement_cases), command_session(tr_utf8_complement_collation),
                               command_session(od_cases), command_session(od_pipe_cases),
                               command_session(od_character_cases), command_session(od_character_boundaries),
                               command_session(od_character_repeats),
                               command_session(od_numeric_cases), command_session(od_numeric_installed),
                               command_session(locale_numeric_codepages), command_session(locale_numeric_copy),
                               command_session(locale_numeric_override),
                               command_session(nl_cases), command_session(nl_page_cases),
                               command_session(nl_locale_pages), command_session(nl_locale_text),
                               command_session(nl_locale_collation),
                               command_session(split_cases), command_session(split_guard_cases)):
        events.write_text("".join(f"0 rx {byte}\n" for byte in script))
        if script == libc_catalog_session[0]:
            steps = "220000000"
        else:
            steps = "160000000" if script in (cd_error_commands, cd_long_logical_commands) else "60000000"
        for image in (direct, ninep):
            run = subprocess.run(
                [emulator, "run", image, steps, "--ram-mib", "32", "--events", events,
                 "--disk-ro", volume], capture_output=True, timeout=20,
            )
            assert run.returncode == 0 and b"Halted " in run.stderr and run.stdout == transcript, run
print("Default shell archive runs basename, comm, dirname, echo, expand, expr, fold, gettext, grep, head, join, logname, nl, od, paste, split, tr, uname and unexpand in both profiles")
