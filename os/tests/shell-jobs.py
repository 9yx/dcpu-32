"""Exercise foreground and background jobs through a live terminal."""
from io import BytesIO
import os
from pathlib import Path
import pty
import re
import select
import struct
import subprocess
import sys
import tarfile
import tempfile
import time


emulator, direct, ninep, binaries = sys.argv[1:]
group_report = re.compile(rb"G=([1-9][0-9]*)\r?\n")
long_command = b"job-probe self-stop " + b" " * 2048 + b"long-job-tail"


def receive(master, predicate):
    captured = b""
    expires = time.monotonic() + 8
    while not predicate(captured):
        remaining = expires - time.monotonic()
        assert remaining > 0, captured
        readable, _, _ = select.select([master], [], [], remaining)
        assert readable, captured
        captured += os.read(master, 1024)
    return captured


def prompt(master):
    return receive(master, lambda data: b"$ " in data)


def command_at_prompt(master, command):
    os.write(master, command + b"\n")
    response = prompt(master)
    assert command + b"\r\n" in response, response
    return response


def monitor_option(master):
    flags = command_at_prompt(master, b'printf "flags=<%s>\\n" "$-"')
    assert b"flags=<im>\r\n" in flags, flags
    stopped = command_at_prompt(master, b"job-probe self-stop")
    job = re.search(rb"\[([1-9][0-9]*)\] \+ Stopped", stopped)
    assert job, stopped

    command_at_prompt(master, b"set +m")
    flags = command_at_prompt(master, b'printf "flags=<%s>\\n" "$-"')
    assert b"flags=<i>\r\n" in flags, flags
    killed = command_at_prompt(master, b'kill -KILL %' + job[1] + b'; printf "kill=%s\\n" "$?"')
    assert b"kill=0\r\n" in killed, killed
    command_at_prompt(master, b"wait")
    started = command_at_prompt(master, b"cat &")
    assert not re.search(rb"\[[1-9][0-9]*\]", started), started
    command_at_prompt(master, b"wait")

    command_at_prompt(master, b"set -o monitor")
    flags = command_at_prompt(master, b'printf "flags=<%s>\\n" "$-"')
    assert b"flags=<im>\r\n" in flags, flags


def ignore_eof(master, explicit_exit):
    command_at_prompt(master, b"set -o ignoreeof")
    for _ in range(2):
        os.write(master, b"\x04")
        response = prompt(master)
        assert b"use 'exit' to leave the shell" in response, response
    response = command_at_prompt(master, b"pwd")
    assert b"\r\n/\r\n" in response, response
    if explicit_exit:
        os.write(master, b"exit 0\n")
    else:
        command_at_prompt(master, b"set +o ignoreeof")
        os.write(master, b"\x04")


def asynchronous_notification(master):
    command_at_prompt(master, b"set -o notify")
    job = b"(sleep 1; exit 37)"
    command_at_prompt(master, job + b" &")
    done = receive(master, lambda data: b"Done(37) " + job + b"\r\n" in data)
    assert b"Done(37) " + job in done, done
    status = command_at_prompt(master, b"wait \"$!\"; printf 'wait=%s\\n' \"$?\"")
    assert b"wait=37\r\n" in status, status
    assert b"Done(37)" not in status, status
    command_at_prompt(master, b"trap 'CHLD_SEEN=yes' CHLD")
    command_at_prompt(master, job + b" &")
    receive(master, lambda data: b"Done(37) " + job + b"\r\n" in data)
    seen = command_at_prompt(master, b"trap - CHLD; printf 'trap=%s\\n' \"$CHLD_SEEN\"")
    assert b"trap=yes\r\n" in seen, seen
    waiting = command_at_prompt(master, b"(sleep 1; exit 38) & wait %+; printf 'wait=%s\\n' \"$?\"")
    assert b"Done(38) " in waiting and b"wait=38\r\n" in waiting, waiting

    command_at_prompt(master, job + b" &")
    os.write(master, b"read NOTIFY_LINE\n")
    pending = receive(master, lambda data: b"Done(37) " + job + b"\r\n" in data)
    assert b"$ " not in pending, pending
    os.write(master, b"input after notice\n")
    prompt(master)
    value = command_at_prompt(master, b"printf 'read=%s\\n' \"$NOTIFY_LINE\"")
    assert b"read=input after notice\r\n" in value, value

    signaled = b"""sh -c 'sleep 1; kill -TERM "$$"'"""
    command_at_prompt(master, signaled + b" &")
    receive(master, lambda data: b"Killed(TERM) " + signaled + b"\r\n" in data)
    command_at_prompt(master, b"set +b")


def command_history(master):
    first = b"""printf 'history=%s\\n' first"""
    second = b"""printf 'history=%s\\n' second"""
    command_at_prompt(master, first)
    command_at_prompt(master, second)
    listed = command_at_prompt(master, b"fc -lr -2 -1")
    line = re.search(rb"\r\n([1-9][0-9]*)\t" + re.escape(second) + rb"\r\n", listed)
    assert line, listed
    assert str(int(line[1]) - 1).encode() + b"\t" + first + b"\r\n" in listed[line.end():], listed

    repeated = command_at_prompt(master, b"fc -s second=repeated printf")
    assert b"\r\nhistory=repeated\r\n" in repeated, repeated
    replayed = command_at_prompt(master, b"fc -ln -1 -1")
    assert b"\r\n\t" + second.replace(b"second", b"repeated") + b"\r\n" in replayed, replayed
    captured = command_at_prompt(master, b'printf \'captured=<%s>\\n\' "$(fc -ln -2 -2)"')
    assert b"\r\ncaptured=<\t" + second.replace(b"second", b"repeated") + b">\r\n" in captured, captured

    edited = command_at_prompt(master, b"FCEDIT=/fc-editor fc printf")
    assert b"\r\nhistory=edited\r\n" in edited, edited
    unchanged = command_at_prompt(master, b"fc -e /fc-reject -1; printf 'editor=%s\\n' \"$?\"")
    assert b"\r\neditor=19\r\n" in unchanged and b"\r\nhistory=edited\r\n" not in unchanged, unchanged

    persisted = command_at_prompt(master, b"""printf '%s\\n' 'printf "history=%s\\n" saved' 'exit 0' | HISTFILE=/tmp/fc-history sh -i 2>/dev/null""")
    assert b"\r\nhistory=saved\r\n" in persisted, persisted
    loaded = command_at_prompt(master, b"""printf '%s\\n' 'fc -s printf' 'exit 0' | HISTFILE=/tmp/fc-history sh -i 2>/dev/null""")
    assert b"\r\nhistory=saved\r\n" in loaded, loaded


def history_nolog(master):
    hidden = b"history_hidden() { printf 'hidden ran\\n'; }"
    visible = b"history_visible() { :; }"
    enabled = command_at_prompt(master, b"set -o nolog; saved_options=$(set +o); set +o")
    assert b"\r\nset -o nolog\r\n" in enabled, enabled
    command_at_prompt(master, hidden)
    ran = command_at_prompt(master, b"history_hidden")
    assert b"\r\nhidden ran\r\n" in ran, ran
    disabled = command_at_prompt(master, b"set +o nolog; set +o")
    assert b"\r\nset +o nolog\r\n" in disabled, disabled
    command_at_prompt(master, visible)
    listed = command_at_prompt(master, b"fc -ln -5 -1")
    assert b"\r\n\t" + visible + b"\r\n" in listed, listed
    assert hidden not in listed, listed
    startup = command_at_prompt(master, b"""sh -o nolog -c 'printf "%s\\n" "$(set +o)"'""")
    assert b"\r\nset -o nolog\r\n" in startup, startup
    restored = command_at_prompt(master, b'eval "$saved_options"; set +o')
    assert b"\r\nset -o nolog\r\n" in restored, restored
    command_at_prompt(master, b"set +o nolog")


def vi_history_search(master):
    a = b"printf '%s\\n' vi-history-A42"
    b = b"printf '%s\\n' vi-history-B42"

    def selected(command):
        receive(master, lambda data: b"\r$ " + command + b"\x1b[K" in data)

    for command, output in ((a, b"vi-history-A42"), (b, b"vi-history-B42")):
        os.write(master, command + b"\n")
        receive(master, lambda data: b"\r\n" + output + b"\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"\x1b/vi-history-?42\n")
    selected(b)
    os.write(master, b"n")
    selected(a)
    os.write(master, b"N")
    selected(b)
    os.write(master, b"n?^printf*vi-history-B42\n")
    selected(b)
    os.write(master, b"\n")
    receive(master, lambda data: b"\r\nvi-history-B42\r\n" in data and data.endswith(b"$ "))

    # An empty search reuses the saved pattern on a fresh line.
    os.write(master, b"\x1b/\n")
    selected(b)
    os.write(master, b"\x03")
    receive(master, lambda data: data.endswith(b"\r\n$ "))

    literal = b"printf '%s\\n' 'vi-history-*'"
    os.write(master, literal + b"\n")
    receive(master, lambda data: b"\r\nvi-history-*\r\n" in data and data.endswith(b"$ "))
    os.write(master, b + b"\n")
    receive(master, lambda data: b"\r\nvi-history-B42\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"\x1b/vi-history-\\*\n")
    selected(literal)
    os.write(master, b"\n")
    receive(master, lambda data: b"\r\nvi-history-*\r\n" in data and data.endswith(b"$ "))

    os.write(master, b"printf '%s\\n' vi-draft\x1b/^vi-history-\\*\n\n")
    missed = receive(master, lambda data: b"\r\nvi-draft\r\n" in data and data.endswith(b"$ "))
    assert b"\x07" in missed, missed

    os.write(master, b"LC_ALL=C.UTF-8\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    for value in ("vi-unit-éZ", "vi-unit-中中Z"):
        os.write(master, f"printf '%s\\n' {value}\n".encode())
        receive(master, lambda data: b"\r\n" + value.encode() + b"\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"\x1b/vi-unit-?Z\n\n")
    receive(master, lambda data: b"\r\nvi-unit-\xc3\xa9Z\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"unset LC_ALL\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))


def vi_character_find(master):
    examples = (
        (b"printf '%s\\n' vi-pick-A-B-C\x1b02f-;,r_\n", b"vi-pick_A-B-C"),
        (b"printf '%s\\n' vi-cut:discard:keep\x1b0f:ldf:\n", b"vi-cut:keep"),
        (b"printf '%s\\n' vi-till:abc\x1bT:x\n", b"vi-till:bc"),
    )
    for keys, expected in examples:
        os.write(master, keys)
        receive(master, lambda data: b"\r\n" + expected + b"\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"printf '%s\\n' vi-find-miss\x1b0dfZ\n")
    missed = receive(master, lambda data: b"\r\nvi-find-miss\r\n" in data and data.endswith(b"$ "))
    assert b"\x07" in missed, missed


def vi_completion_fixture(disk):
    for name in ("vi-files", "vi-files/folder"):
        entry = tarfile.TarInfo(name)
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        disk.addfile(entry)
    for name in ("sample-bravo", "sample-alpha", "path with'space", "folder/inner"):
        entry = tarfile.TarInfo("vi-files/" + name)
        entry.mode = 0o644
        content = b"vi-completed-file\n" if name.startswith("path ") else b""
        entry.size = len(content)
        disk.addfile(entry, BytesIO(content))


def vi_locale_fixture(disk):
    root = "vi-locales"
    locale = root + "/vi_TEST"
    for name in (root, locale):
        entry = tarfile.TarInfo(name)
        entry.type = tarfile.DIRTYPE
        entry.mode = 0o755
        disk.addfile(entry)
    # Compiled LC_CTYPE v2. The two tables map Q to p, and m/p to NUL/Q.
    classes = 0x00a3  # alnum, alpha, graph, print
    content = b"DCPU32-LOCALE\x02KUTF-8\0" + struct.pack(
        "<HHIIHIIII",
        0, 8, ord("Q"), ord("p"), 16, ord("m"), 0, ord("p"), ord("Q"),
    )
    for char, case_class in ((0, 0x400), (ord("Q"), 0x400), (ord("m"), 0x40), (ord("p"), 0x40)):
        content += struct.pack("<IH", char, classes | case_class)
    entry = tarfile.TarInfo(locale + "/LC_CTYPE")
    entry.mode = 0o644
    entry.size = len(content)
    disk.addfile(entry, BytesIO(content))


def vi_path_completion(master):
    os.write(master, b"printf '%s\\n' /vi-files/sam\x1b=")
    listed = receive(master, lambda data: b"\r$ printf '%s\\n' /vi-files/sam\x1b[K" in data
                     and b"\r\n/vi-files/sample-bravo\r\n" in data)
    assert b"\r\n/vi-files/sample-alpha\r\n/vi-files/sample-bravo\r\n" in listed, listed
    os.write(master, b"\\alpha\n")
    receive(master, lambda data: b"\r\n/vi-files/sample-alpha\r\n" in data and data.endswith(b"$ "))

    os.write(master, b"printf '%s\\n' /vi-files/sam*\x1b*\n")
    receive(master, lambda data: b"\r\n/vi-files/sample-alpha\r\n/vi-files/sample-bravo\r\n" in data
            and data.endswith(b"$ "))
    os.write(master, b"printf '%s\\n' /vi-files/fol\x1b=\\inner\n")
    directory = receive(master, lambda data: b"\r\n/vi-files/folder/inner\r\n" in data and data.endswith(b"$ "))
    assert b"\r\n/vi-files/folder/\r\n" in directory, directory
    os.write(master, b"cat /vi-files/pat\x1b\\\n")
    receive(master, lambda data: b"\r\nvi-completed-file\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"printf '%s\\n' /vi-files/missing\x1b\\\n")
    missed = receive(master, lambda data: b"\r\n/vi-files/missing\r\n" in data and data.endswith(b"$ "))
    assert b"\x07" in missed, missed

    os.write(master, b"cd /vi-files\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, b"printf '%s\\n' $(pwd)/sam\x1b=")
    receive(master, lambda data: b"\r\n/vi-files/sample-alpha\r\n/vi-files/sample-bravo\r\n" in data)
    os.write(master, b"\x03")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, b"cd /\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))


def vi_repeat_edit(master):
    examples = (
        (b"printf '%s\\n' vi-dot-ABCDEFGHI\x1bF-l2x3..\n", b"vi-dot-I"),
        (b"printf '%s\\n' vi-next-ABCDE\x1bF-l.\n", b"vi-next-DE"),
        (b"printf '%s\\n' vi-insert-A\x1bAxyB\x7f\x1b.\n", b"vi-insert-Axyxy"),
        (b"printf '%s\\n' vi-edit:a:b:c\x1b0f:ldf:.\n", b"vi-edit:c"),
    )
    for keys, expected in examples:
        os.write(master, keys)
        receive(master, lambda data: b"\r\n" + expected + b"\r\n" in data and data.endswith(b"$ "))


def vi_case_toggle(master):
    os.write(master, b"LOCPATH=/vi-locales\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    examples = (
        (b"C", b"abCdEf", b"2~.99~", b"ABcDeF"),
        (b"C", "é".encode(), b"99~", "é".encode()),
        (b"C.UTF-8", "ıéЖ".encode(), b"9~.", "IÉЖ".encode()),
        (b"ru_RU.CP1251", "яБ".encode("cp1251"), b"2~", "Яб".encode("cp1251")),
        (b"vi_TEST", b"pmQ", b"3~", b"Qmp"),
    )
    for locale, original, edits, expected in examples:
        os.write(master, b"LC_ALL=" + locale + b"\n")
        receive(master, lambda data: data.endswith(b"\r\n$ "))
        os.write(master, b"printf '%s\\n' vi-case-" + original + b"\x1bF-l" + edits + b"\n")
        receive(master, lambda data: b"\r\nvi-case-" + expected + b"\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"unset LC_ALL LOCPATH\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))


def vi_previous_word(master):
    examples = (
        (b"printf '%s\\n'\x1b_\n", b"vi-last"),
        (b"printf '%s\\n'\x1b2_\x1b3..\n", b"vi-first\r\nvi-second\r\nvi-second"),
        (b"printf '%s\\n' tail\x1bbh_ \n", b"vi-last\r\ntail"),
        (b"printf '%s\\n' vi-short\x1b9_\n", b"vi-short"),
    )
    for keys, expected in examples:
        os.write(master, b": vi-first vi-second vi-last  \n")
        receive(master, lambda data: data.endswith(b"\r\n$ "))
        os.write(master, keys)
        outcome = receive(master, lambda data: b"\r\n" + expected + b"\r\n" in data and data.endswith(b"$ "))
        if expected == b"vi-short":
            assert b"\x07" in outcome, outcome


def vi_editor_fixture(disk):
    source = br"""#!/bin/sh
test -t 0 || exit 20
IFS= read -r line < "$1" || exit 21
case "$line" in
    *vi-current*)
        printf 'vi-tty-ready\n'
        IFS= read -r answer || exit 23
        test "$answer" = ok || exit 24
        side=current ;;
    *vi-numbered*) side=numbered ;;
    *) exit 22 ;;
esac
printf '%s\n' "printf 'vi-external-$side\n'" \
    "test ! -e '$1' && printf 'vi-external-end\n'" >| "$1"
"""
    entry = tarfile.TarInfo("bin/vi")
    entry.mode = 0o755
    entry.size = len(source)
    disk.addfile(entry, BytesIO(source))


def vi_external_editor(master):
    os.write(master, b"unset VISUAL EDITOR\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, b": vi-current\x1bv")
    receive(master, lambda data: b"\r\nvi-tty-ready\r\n" in data)
    os.write(master, b"oX\x7fk\n")
    receive(master, lambda data: b"\r\nvi-external-current\r\nvi-external-end\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"fc -ln -1\n")
    listed = receive(master, lambda data: data.endswith(b"\r\n$ "))
    assert b"\r\n\tprintf 'vi-external-current\\n'\r\n\ttest ! -e '/tmp/fc." in listed, listed

    os.write(master, b": vi-numbered\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, b"fc -l -1\n")
    numbered = receive(master, lambda data: data.endswith(b"\r\n$ "))
    line = re.search(rb"\r\n([1-9][0-9]*)\t: vi-numbered\r\n", numbered)
    assert line, numbered
    os.write(master, b": ignored\x1b99999v")
    receive(master, lambda data: data.endswith(b"\x07"))
    os.write(master, line[1] + b"v")
    receive(master, lambda data: b"\r\nvi-external-numbered\r\nvi-external-end\r\n" in data and data.endswith(b"$ "))

    os.write(master, b"EDITOR=/fc-reject\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, b"printf 'vi-should-not-run\\n'\x1bv")
    stopped = receive(master, lambda data: data.endswith(b"\r\n$ "))
    assert b"\r\nvi-should-not-run\r\n" not in stopped, stopped
    os.write(master, b"job-probe $?\n")
    receive(master, lambda data: b"\r\nstatus=19\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"unset EDITOR\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))


def vi_alias_macros(master):
    os.write(master, b"LC_ALL=C.UTF-8\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, "alias _a='xAé' _b='@a' _c='@d' _d='@c'\n".encode())
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, b"printf '%s\\n' vi-macro-X\x1b@b!\n")
    receive(master, lambda data: b"\r\nvi-macro-\xc3\xa9!\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"printf '%s\\n' vi-macro-cycle\x1b@c\n")
    cycle = receive(master, lambda data: b"\r\nvi-macro-cycle\r\n" in data and data.endswith(b"$ "))
    assert cycle.count(b"\x07") == 1, cycle
    os.write(master, b"printf '%s\\n' vi-macro-undefined\x1b@z\n")
    undefined = receive(master, lambda data: b"\r\nvi-macro-undefined\r\n" in data and data.endswith(b"$ "))
    assert b"\x07" not in undefined, undefined
    os.write(master, b"unalias _a _b _c _d; unset LC_ALL\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))


def vi_locale_words(master):
    examples = (
        (b"C", b"A\xffB!", b"wx", b"AB!"),
        (b"ru_RU.CP1251", "AЁB!".encode("cp1251"), b"wx", "AЁB".encode("cp1251")),
        (b"C.UTF-8", "A\u2003б!".encode(), b"dw.", b"!"),
        (b"vi_TEST", b"QpZ!", b"wx", b"Qp!"),
    )
    os.write(master, b"LOCPATH=/vi-locales\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    for locale, original, edit, expected in examples:
        os.write(master, b"LC_ALL=" + locale + b"\n")
        receive(master, lambda data: data.endswith(b"\r\n$ "))
        os.write(master, b"printf '%s\\n' vi-word-" + original + b"\x1bF-l" + edit + b"\n")
        receive(master, lambda data: b"\r\nvi-word-" + expected + b"\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"unset LC_ALL LOCPATH\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))


def vi_previous_input(master):
    os.write(master, b": vi-stale\n\n")
    receive(master, lambda data: data.count(b"\r\n$ ") == 2 and data.endswith(b"$ "))
    os.write(master, b"printf '%s\\n' vi-empty\x1b_\n")
    empty = receive(master, lambda data: b"\r\nvi-empty\r\n" in data and data.endswith(b"$ "))
    assert b"\x07" in empty, empty

    os.write(master, b"set -o nolog\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, b"vi_hidden() { :; }\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, b"printf '%s\\n' \"\x1b1_\"\n")
    receive(master, lambda data: b"\r\n vi_hidden()\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"set +o nolog\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))

    os.write(master, b"if :; then\n")
    receive(master, lambda data: data.endswith(b"\r\n> "))
    os.write(master, b"printf '%s\\n'\x1b_\n")
    receive(master, lambda data: data.endswith(b"\r\n> "))
    os.write(master, b"fi\n")
    receive(master, lambda data: b"\r\nthen\r\n" in data and data.endswith(b"$ "))

    os.write(master, b"HISTSIZE=0 sh -i -o vi\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, b": vi-no-history\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, b"printf '%s\\n'\x1b_\n")
    receive(master, lambda data: b"\r\nvi-no-history\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"exit 0\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))


def vi_comment(master):
    os.write(master, b"printf 'vi-comment-first\\n'\x16\nprintf 'vi-comment-second\\n'\x1b#")
    commented = receive(master, lambda data: data.endswith(b"\r\n$ "))
    for output in (b"\r\nvi-comment-first\r\n", b"\r\nvi-comment-second\r\n"):
        assert output not in commented, commented
    os.write(master, b"fc -ln -1\n")
    history = receive(master, lambda data: data.endswith(b"\r\n$ "))
    assert b"\r\n\t#printf 'vi-comment-first\\n'\r\n\t#printf 'vi-comment-second\\n'\r\n" in history, history
    os.write(master, b"fc -s '#'\n")
    replayed = receive(master, lambda data: data.endswith(b"\r\n$ "))
    for output in (b"\r\nvi-comment-first\r\n", b"\r\nvi-comment-second\r\n"):
        assert output not in replayed, replayed


def vi_history_draft_undo(master):
    seed = b"printf 'vi-draft-seed-A\\n'"
    os.write(master, seed + b"\n")
    receive(master, lambda data: b"\r\nvi-draft-seed-A\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"printf '%s\\n' vi-draft-undo-A\x1bxkju\n")
    receive(master, lambda data: b"\r\nvi-draft-undo-A\r\n" in data and data.endswith(b"$ "))

    seed = b"printf '%s\\n' vi-draft-original-A"
    os.write(master, seed + b"\n")
    receive(master, lambda data: b"\r\nvi-draft-original-A\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"\x1bk$xkjU\n")
    receive(master, lambda data: b"\r\nvi-draft-original-A\r\n" in data and data.endswith(b"$ "))


def vi_editing(master):
    enabled = command_at_prompt(master, b"set -o vi; set +o")
    assert b"\r\nset -o vi\r\n" in enabled, enabled

    os.write(master, b"printf '%s\\n' vi-editedX\x1bx\n")
    receive(master, lambda data: b"\r\nvi-edited\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"\x1bk\n")
    receive(master, lambda data: b"\r\nvi-edited\r\n" in data and data.endswith(b"$ "))

    os.write(master, b"LC_ALL=C.UTF-8\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    os.write(master, "printf '%s\\n' vi-é中X\x1bhx\n".encode())
    wide = receive(master, lambda data: b"\r\nvi-\xc3\xa9X\r\n" in data and data.endswith(b"$ "))
    assert b"\x1b[3D" in wide, wide
    os.write(master, b"unset LC_ALL\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))

    os.write(master, b"printf '%s\\n' vi-cancelled\x1b")
    receive(master, lambda data: b"vi-cancelled" in data)
    os.write(master, b"\x03")
    interrupted = receive(master, lambda data: data.endswith(b"\r\n$ "))
    assert b"\r\nvi-cancelled\r\n" not in interrupted, interrupted
    os.write(master, b"job-probe $?\n")
    receive(master, lambda data: b"\r\nstatus=130\r\n" in data and data.endswith(b"$ "))

    os.write(master, b"job-probe stop\n")
    receive(master, lambda data: b"stopping with tty modes changed\r\n" in data and data.endswith(b"$ "))
    os.write(master, b"fg\n")
    receive(master, lambda data: b"resumed with saved tty modes\r\n" in data and data.endswith(b"$ "))

    vi_history_search(master)
    vi_character_find(master)
    vi_path_completion(master)
    vi_repeat_edit(master)
    vi_case_toggle(master)
    vi_previous_word(master)
    vi_external_editor(master)
    vi_alias_macros(master)
    vi_locale_words(master)
    vi_previous_input(master)
    vi_comment(master)
    vi_history_draft_undo(master)

    os.write(master, b"set +o vi\n")
    receive(master, lambda data: data.endswith(b"\r\n$ "))
    command_at_prompt(master, b":")


def stop_and_resume(master):
    command = b"job-probe stop-pipe | job-probe exit37"
    os.write(master, command + b"\n")
    partial = receive(master, lambda data: b"last stage armed\r\n" in data)
    assert b"stopping with tty modes changed" in partial, partial
    assert b"$ " not in partial, partial
    assert not select.select([master], [], [], 0.05)[0], partial
    os.write(master, b"\x03")
    stopped = prompt(master)
    assert b"[1] + Stopped (SIGSTOP) " + command in stopped, stopped

    listed = command_at_prompt(master, b"jobs")
    assert b"[1] + Stopped (SIGSTOP) " + command in listed, listed
    process = command_at_prompt(master, b"jobs -p %1")
    pgid = re.search(rb"\r\n([1-9][0-9]*)\r\n\$ ", process)
    assert pgid, process
    long_list = command_at_prompt(master, b"jobs -l %+")
    assert b"[1] + " + pgid[1] + b" Stopped (SIGSTOP) " + command in long_list, long_list
    empty_in_pipeline = command_at_prompt(master, b"jobs | cat")
    assert b"Stopped" not in empty_in_pipeline, empty_in_pipeline

    command_at_prompt(master, b"pwd >/tmp/saved-stdin")
    resumed = command_at_prompt(master, b"fg %1 </tmp/saved-stdin")
    assert command + b"\r\n" in resumed, resumed
    assert b"resumed with saved tty modes" in resumed, resumed
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=37" in status, status
    empty = command_at_prompt(master, b"jobs")
    assert b"Stopped" not in empty, empty

    command_at_prompt(master, b"job-probe stop")
    process = command_at_prompt(master, b"jobs -p")
    pgid = re.search(rb"\r\n([1-9][0-9]*)\r\n\$ ", process)
    assert pgid, process
    command_at_prompt(master, b"job-probe kill " + pgid[1])
    finished = command_at_prompt(master, b"fg")
    assert b"no such unique job" in finished, finished

    command_at_prompt(master, b"set -o pipefail")
    command = b"! (exit 37) | job-probe self-stop"
    stopped = command_at_prompt(master, command)
    assert b"Stopped (SIGSTOP) " + command in stopped, stopped
    command_at_prompt(master, b"set +o pipefail")
    resumed = command_at_prompt(master, b"fg")
    assert command + b"\r\n" in resumed, resumed
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=0\r\n" in status, status


def suspend_terminal_reader(master):
    command = b"cat | cat"
    os.write(master, command + b"\n")
    receive(master, lambda data: command + b"\r\n" in data)
    # Both stages are live before the suspend. The first goes back to reading
    # the console, while the second goes back to reading the pipe.
    os.write(master, b"before\n")
    receive(master, lambda data: data.count(b"before\r\n") == 2)
    os.write(master, b"\x1a")
    stopped = prompt(master)
    assert b"[1] + Stopped (SIGTSTP) " + command in stopped, stopped
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=147" in status, status
    listed = command_at_prompt(master, b"jobs")
    assert b"[1] + Stopped (SIGTSTP) " + command in listed, listed
    group = command_at_prompt(master, b"jobs -p")
    pid = re.search(rb"\r\n([1-9][0-9]*)\r\n\$ ", group)
    assert pid, group
    command_at_prompt(master, b"bg")
    wait_for_job(master, b"Stopped (SIGTTIN) " + command)
    background_pid = command_at_prompt(master, b"job-probe $!")
    assert b"status=" + pid[1] + b"\r\n" in background_pid, background_pid
    os.write(master, b"fg\n")
    receive(master, lambda data: command + b"\r\n" in data)
    os.write(master, b"after\n")
    receive(master, lambda data: data.count(b"after\r\n") == 2)
    os.write(master, b"\x03")
    prompt(master)
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=130" in status, status


def wait_for_job(master, state):
    for _ in range(8):
        result = command_at_prompt(master, b"jobs")
        if state in result:
            return result
    raise AssertionError(result)


def background_jobs(master):
    command = b"cat | cat"
    started = command_at_prompt(master, command + b" &")
    pid = re.search(rb"\[1\] ([1-9][0-9]*)\r\n", started)
    assert pid, started
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=0" in status, status
    reported_pid = command_at_prompt(master, b"job-probe $!")
    assert b"status=" + pid[1] + b"\r\n" in reported_pid, reported_pid
    wait_for_job(master, b"Stopped (SIGTTIN) " + command)

    child_bg = command_at_prompt(master, b"bg %1 | cat")
    assert b"job control requires the foreground shell" in child_bg, child_bg
    resumed = command_at_prompt(master, b"bg")
    assert b"[1] " + command + b"\r\n" in resumed, resumed
    wait_for_job(master, b"Stopped (SIGTTIN) " + command)

    os.write(master, b"fg %1\n")
    receive(master, lambda data: command + b"\r\n" in data)
    os.write(master, b"from foreground\n")
    receive(master, lambda data: data.count(b"from foreground\r\n") == 2)
    os.write(master, b"\x03")
    prompt(master)

    started = command_at_prompt(master, b"exit 37 &")
    completion = b"Done(37) exit 37"
    if completion not in started:
        wait_for_job(master, completion)
    assert completion not in command_at_prompt(master, b"jobs")
    assert b"\r\n/\r\n" in command_at_prompt(master, b"pwd")

    command = b"cat | exit 37"
    started = command_at_prompt(master, command + b" &")
    assert b"Done(37)" not in started, started
    wait_for_job(master, b"Stopped (SIGTTIN) " + command)
    os.write(master, b"fg\n")
    receive(master, lambda data: command + b"\r\n" in data)
    os.write(master, b"\x04")
    prompt(master)
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=37" in status, status


def long_jobs(master):
    command_at_prompt(master, b". /long-job")
    command_at_prompt(master, br'eval "$LONG_JOB &"')
    wait_for_job(master, b"Stopped (SIGSTOP) " + long_command)
    selected = command_at_prompt(master, b"jobs '%?long-job-tail'")
    assert b"Stopped (SIGSTOP) " + long_command in selected, selected
    resumed = command_at_prompt(master, b"fg '%?long-job-tail'")
    assert long_command + b"\r\n" in resumed, resumed
    assert b"status=0\r\n" in command_at_prompt(master, b"job-probe $?")

    stopped = command_at_prompt(master, br'eval "$LONG_JOB"')
    assert b"Stopped (SIGSTOP) " + long_command in stopped, stopped
    resumed = command_at_prompt(master, b"fg '%?long-job-tail'")
    assert long_command + b"\r\n" in resumed, resumed
    assert b"status=0\r\n" in command_at_prompt(master, b"job-probe $?")


def wide_pipelines(master):
    transferred = command_at_prompt(master, b"pwd" + b" | cat" * 7)
    assert b"\r\n/\r\n$ " in transferred, transferred

    command_at_prompt(master, b"set -o pipefail")
    command_at_prompt(master, b"exit 37" + b" | :" * 7)
    assert b"status=37\r\n" in command_at_prompt(master, b"job-probe $?")
    command_at_prompt(master, b"set +o pipefail")

    command = b"job-probe self-stop" + b" | :" * 7
    command_at_prompt(master, command + b" &")
    wait_for_job(master, b"Stopped (SIGSTOP) " + command)
    resumed = command_at_prompt(master, b"fg")
    assert command + b"\r\n" in resumed, resumed
    assert b"status=0\r\n" in command_at_prompt(master, b"job-probe $?")

    failure = command_at_prompt(master, b": >/tmp/too-wide-pipeline" + b" | :" * 32)
    assert b"pipeline exceeds the system task limit" in failure, failure
    assert b"cat: /tmp/too-wide-pipeline:" in command_at_prompt(master, b"cat /tmp/too-wide-pipeline")


def many_jobs(master):
    pids = []
    for job in range(1, 13):
        command = f"job-probe self-stop slot-{job}".encode()
        started = command_at_prompt(master, command + b" &")
        announcement = re.search(rb"\[" + str(job).encode() + rb"\] ([1-9][0-9]*)\r\n", started)
        assert announcement, started
        pids.append(announcement[1])
        wait_for_job(master, b"Stopped (SIGSTOP) " + command)

    listed = command_at_prompt(master, b"jobs")
    assert listed.count(b"Stopped (SIGSTOP) job-probe self-stop slot-") == len(pids), listed
    resumed = command_at_prompt(master, b"bg -- %11 %12")
    assert b"[11] job-probe self-stop slot-11\r\n" in resumed, resumed
    assert b"[12] job-probe self-stop slot-12\r\n" in resumed, resumed
    assert b"status=" + pids[-1] + b"\r\n" in command_at_prompt(master, b"job-probe $!")
    for pid in pids[-2:]:
        command_at_prompt(master, b"wait " + pid)
        assert b"status=0\r\n" in command_at_prompt(master, b"job-probe $?")

    for job in range(1, 11):
        resumed = command_at_prompt(master, f"fg %{job}".encode())
        assert f"job-probe self-stop slot-{job}\r\n".encode() in resumed, resumed
    assert b"Stopped" not in command_at_prompt(master, b"jobs")


def wait_for_background(master):
    started = command_at_prompt(master, b"exit 37 &")
    if b"Done(37)" not in started:
        wait_for_job(master, b"Done(37)")
    command_at_prompt(master, b"wait $!")
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=37" in status, status
    command_at_prompt(master, b"wait $!")
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=127" in status, status

    command = b"cat | exit 37"
    command_at_prompt(master, command + b" &")
    wait_for_job(master, b"Stopped (SIGTTIN) " + command)
    command_at_prompt(master, b"wait $!")
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=37" in status, status
    assert command not in command_at_prompt(master, b"jobs")
    command_at_prompt(master, b"job-probe kill $!")

    command_at_prompt(master, command + b" &")
    stopped = wait_for_job(master, b"Stopped (SIGTTIN) " + command)
    job = re.search(rb"\[([1-9][0-9]*)\].*Stopped", stopped)
    assert job, stopped
    waiting = b"wait %" + job[1]
    os.write(master, waiting + b"\n")
    response = receive(master, lambda data: waiting + b"\r\n" in data)
    assert b"$ " not in response, response
    assert not select.select([master], [], [], 0.05)[0], response
    os.write(master, b"\x03")
    prompt(master)
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=130" in status, status
    os.write(master, b"fg %" + job[1] + b"\n")
    receive(master, lambda data: command + b"\r\n" in data)
    os.write(master, b"\x04")
    prompt(master)
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=37" in status, status


def command_lists(master):
    bad = command_at_prompt(master, b"pwd >/tmp/bad-list; : || cat >")
    assert b"syntax error" in bad, bad
    assert b"cat: /tmp/bad-list:" in command_at_prompt(master, b"cat /tmp/bad-list")

    line = b"cat || pwd >/tmp/or-tail; pwd >/tmp/seq-tail"
    os.write(master, line + b"\n")
    receive(master, lambda data: line + b"\r\n" in data)
    os.write(master, b"ready for stop\n")
    receive(master, lambda data: data.count(b"ready for stop\r\n") == 2)
    os.write(master, b"\x1a")
    stopped = prompt(master)
    assert b"Stopped (SIGTSTP) cat" in stopped, stopped
    os.write(master, b"fg\n")
    receive(master, lambda data: b"cat\r\n" in data)
    os.write(master, b"\x04")
    prompt(master)
    for file in (b"/tmp/or-tail", b"/tmp/seq-tail"):
        missing = command_at_prompt(master, b"cat " + file)
        assert b"cat: " + file in missing, missing

    for command, signal in ((b"cat && pwd", b"SIGTTIN"), (b"job-probe self-stop && pwd", b"SIGSTOP")):
        command_at_prompt(master, command + b" &")
        wait_for_job(master, b"Stopped (" + signal + b") " + command)
        os.write(master, b"fg\n")
        selected = receive(master, lambda data: command + b"\r\n" in data)
        if signal == b"SIGTTIN":
            os.write(master, b"resumed list\n")
            receive(master, lambda data: data.count(b"resumed list\r\n") == 2)
            os.write(master, b"\x04")
        finished = selected if b"$ " in selected else selected + prompt(master)
        assert b"\r\n/\r\n" in finished, finished


def multiline_input(master):
    os.write(master, b"pwd |\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"wc -c\n")
    counted = prompt(master)
    assert b"\r\n2\r\n" in counted, counted

    os.write(master, b"pwd >/tmp/cancelled; cat 'unfinished\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"\x03")
    prompt(master)
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=130" in status, status
    missing = command_at_prompt(master, b"cat /tmp/cancelled")
    assert b"cat: /tmp/cancelled:" in missing, missing

    # A positional operand keeps sh -s non-interactive on a terminal.
    os.write(master, b"sh -s script\n")
    receive(master, lambda data: b"sh -s script\r\n" in data)
    os.write(master, b"cat |\nwc -c\nDATA\n")
    entered = receive(master, lambda data: b"DATA\r\n" in data)
    assert b"> " not in entered, entered
    os.write(master, b"\x04")
    counted = receive(master, lambda data: b"\n5\r\n" in b"\n" + data)
    assert b"$ " not in counted, counted
    os.write(master, b"exit 0\n")
    prompt(master)


def conditional_input(master):
    os.write(master, b"if :; then\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"pwd >/tmp/if-cancelled\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"\x03")
    prompt(master)
    absent = command_at_prompt(master, b"cat /tmp/if-cancelled")
    assert b"cat: /tmp/if-cancelled:" in absent, absent

    os.write(master, b"if :\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"then pwd\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"fi\n")
    selected = prompt(master)
    assert b"\r\n/\r\n$ " in selected, selected

    command_at_prompt(master, b"pwd >/tmp/if-input")
    redirected = command_at_prompt(master, b"if :; then cat; fi </tmp/if-input")
    assert b"\r\n/\r\n$ " in redirected, redirected


def loop_input(master):
    os.write(master, b"until test ''\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"do pwd; break\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"done\n")
    selected = prompt(master)
    assert b"\r\n/\r\n$ " in selected, selected

    command = b"while :; do :; done"
    os.write(master, command + b"\n")
    receive(master, lambda data: command + b"\r\n" in data)
    assert not select.select([master], [], [], 0.03)[0]
    os.write(master, b"\x03")
    prompt(master)
    assert b"status=130" in command_at_prompt(master, b"job-probe $?")

    os.write(master, b"while :; do job-probe; done\n")
    receive(master, lambda data: group_report.search(data))
    os.write(master, b"\x03")
    prompt(master)
    assert b"status=130" in command_at_prompt(master, b"job-probe $?")

    completed = command_at_prompt(master, b"while :; do sh -c 'exit 130'; test $? -eq 130 && pwd; break; done")
    assert b"\r\n/\r\n$ " in completed, completed


def case_input(master):
    os.write(master, b"case x in\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"x) pwd\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"esac\n")
    selected = prompt(master)
    assert b"\r\n/\r\n$ " in selected, selected

    os.write(master, b"case x in\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"x) pwd >/tmp/case-cancelled;;\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"\x03")
    prompt(master)
    absent = command_at_prompt(master, b"cat /tmp/case-cancelled")
    assert b"cat: /tmp/case-cancelled:" in absent, absent


def for_input(master):
    os.write(master, b"for item in /tmp /\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b'do cd "$item"; pwd\n')
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"done\n")
    selected = prompt(master)
    assert b"\r\n/tmp\r\n/\r\n$ " in selected, selected


def group_input(master):
    os.write(master, b"(\n")
    receive(master, lambda data: data.endswith(b"> "))
    os.write(master, b"pwd)\n")
    selected = prompt(master)
    assert b"\r\n/\r\n$ " in selected, selected

    command = b"(job-probe self-stop; pwd)"
    stopped = command_at_prompt(master, command)
    assert b"Stopped (SIGSTOP) " + command in stopped, stopped
    resumed = command_at_prompt(master, b"fg")
    assert b"\r\n/\r\n$ " in resumed, resumed
    assert b"Stopped" not in command_at_prompt(master, b"jobs")


def read_input(master):
    os.write(master, b"PS2='more> ' read LINE\n")
    receive(master, lambda data: b"read LINE\r\n" in data)
    os.write(master, b"start\\\n")
    receive(master, lambda data: data.endswith(b"more> "))
    os.write(master, b"end\n")
    prompt(master)
    checked = command_at_prompt(master, b'test "$LINE" = startend && pwd')
    assert b"\r\n/\r\n$ " in checked, checked

    os.write(master, b"read LINE; pwd\n")
    receive(master, lambda data: b"read LINE; pwd\r\n" in data)
    os.write(master, b"\x03")
    interrupted = prompt(master)
    assert b"\r\n/\r\n" not in interrupted, interrupted
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=130" in status, status
    checked = command_at_prompt(master, b'test "$LINE" = startend && pwd')
    assert b"\r\n/\r\n$ " in checked, checked


def background_script_input(master):
    os.write(master, b"sh -s script\n")
    receive(master, lambda data: b"sh -s script\r\n" in data)
    os.write(master, b"cat &\n")
    receive(master, lambda data: b"cat &\r\n" in data)
    os.write(master, b"pwd\nexit 23\n")
    finished = prompt(master)
    assert b"\r\n/\r\n" in finished, finished
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=23" in status, status


def time_foreground_job(master):
    os.write(master, b"time -p cat\n")
    os.write(master, b"timed child\n")
    receive(master, lambda data: data.count(b"timed child\r\n") == 2)
    os.write(master, b"\x1a")
    stopped = prompt(master)
    assert b"Stopped (SIGTSTP) time -p cat" in stopped, stopped
    os.write(master, b"fg\n")
    receive(master, lambda data: b"time -p cat\r\n" in data)
    os.write(master, b"resumed child\n")
    receive(master, lambda data: data.count(b"resumed child\r\n") == 2)
    os.write(master, b"\x03")
    report = prompt(master)
    for label in (b"real ", b"user ", b"sys "):
        assert re.search(rb"(?m)^" + label + rb"[0-9]+\.[0-9]{6}\r\n", report), report
    status = command_at_prompt(master, b"job-probe $?")
    assert b"status=130" in status, status


def run(image, archive, check_fork_failure):
    master, slave = pty.openpty()
    # Keep enough RAM for eight concurrent stages and for the process-limit probe.
    # The 9P profile also runs the task-limit probe before the editing scenarios.
    steps = "1000000000" if check_fork_failure else "750000000"
    command = [
        emulator, "run", image, steps, "--ram-mib", "32",
        "--console", "--disk-ro", str(archive),
    ]
    try:
        with subprocess.Popen(command, stdin=slave, stdout=slave, stderr=subprocess.PIPE) as guest:
            try:
                prompt(master)
                if check_fork_failure:
                    os.write(master, b"pwd >/tmp/guard\n")
                    prompt(master)
                    os.write(master, b"job-probe hold-slots &\n")
                    held = receive(master, lambda data:
                                   b"$ " in data and re.search(rb"holding G=([0-9]+)\r\n", data))
                    group = re.search(rb"holding G=([0-9]+)\r\n", held)[1]
                    os.write(master, b": | : >/tmp/guard\n")
                    failure = prompt(master)
                    assert b"cannot create process" in failure, failure
                    os.write(master, b"job-probe kill " + group + b"\n")
                    prompt(master)
                    command_at_prompt(master, b"wait")
                    os.write(master, b"cat /tmp/guard\n")
                    preserved = prompt(master)
                    assert b"\r\n/\r\n$ " in preserved, preserved

                os.write(master, b"job-probe | job-probe\n")
                ready = receive(master, lambda data: len(group_report.findall(data)) >= 2)
                groups = group_report.findall(ready)
                assert len(groups) == 2 and groups[0] == groups[1], ready
                os.write(master, b"\x03")
                prompt(master)
                os.write(master, b"job-probe $?\n")
                status = prompt(master)
                assert b"status=130" in status, status
                stop_and_resume(master)
                long_jobs(master)
                wide_pipelines(master)
                many_jobs(master)
                suspend_terminal_reader(master)
                time_foreground_job(master)
                background_jobs(master)
                wait_for_background(master)
                command_lists(master)
                multiline_input(master)
                conditional_input(master)
                loop_input(master)
                case_input(master)
                for_input(master)
                group_input(master)
                read_input(master)
                background_script_input(master)
                monitor_option(master)
                asynchronous_notification(master)
                command_history(master)
                history_nolog(master)
                ignore_eof(master, explicit_exit=check_fork_failure)
                assert guest.wait(timeout=5) == 0, guest.stderr.read()
            except AssertionError as error:
                if guest.poll() is not None:
                    raise AssertionError((error, guest.stderr.read())) from error
                raise
            finally:
                if guest.poll() is None:
                    guest.kill()
                    guest.wait()
    finally:
        os.close(slave)
        os.close(master)


def run_vi(image, archive):
    master, slave = pty.openpty()
    command = [emulator, "run", image, "650000000", "--ram-mib", "32",
               "--console", "--disk-ro", str(archive)]
    try:
        with subprocess.Popen(command, stdin=slave, stdout=slave, stderr=subprocess.PIPE) as guest:
            try:
                prompt(master)
                vi_editing(master)
                os.write(master, b"exit 0\n")
                assert guest.wait(timeout=5) == 0, guest.stderr.read()
            except AssertionError as error:
                if guest.poll() is not None:
                    raise AssertionError((error, guest.stderr.read())) from error
                raise
            finally:
                if guest.poll() is None:
                    guest.kill()
                    guest.wait()
    finally:
        os.close(slave)
        os.close(master)


def uart_bytes(step, data):
    return "".join(f"{step} rx {byte}\n" for byte in data)


def interrupt_at_read(image, events):
    command = b"read LINE; pwd\n"
    initial = uart_bytes(0, command)
    events.write_text(initial)
    args = [image, "4000000", "--ram-mib", "32", "--events", str(events)]
    requests = []
    previous = None
    with subprocess.Popen([emulator, "trace", *args], stdout=subprocess.PIPE) as trace:
        for step, line in enumerate(trace.stdout):
            current = line.split(maxsplit=16)
            if current[1] == b"1" and previous and previous[1] == b"0":
                # Inline one-byte READ with the cancellable I/O flag, on stdin.
                if previous[5:7] == [b"81926", b"0"] and previous[15] in (b"1", b"116"):
                    requests.append(step)
            previous = current
        assert trace.wait() == 0
    assert len(requests) == len(command) + 1, requests
    for step in (requests[-1] - 16000, requests[-1] - 1, requests[-1] + 1):
        events.write_text(initial + uart_bytes(step, b"\x03"))
        result = subprocess.run([emulator, "run", *args], capture_output=True, timeout=10)
        assert b"Waiting " in result.stderr, result
        assert result.stdout == b"$ " + command + b"$ ", (step, result)


def interrupt_during_launch(image, archive, events):
    command = b"job-probe started | job-probe started\n"
    initial = uart_bytes(0, command)
    events.write_text(initial)
    args = [
        image, "6000000", "--ram-mib", "32",
        "--disk-ro", str(archive), "--events", str(events),
    ]
    handoff = None
    release = None
    previous = None
    with subprocess.Popen([emulator, "trace", *args], stdout=subprocess.PIPE) as trace:
        for step, line in enumerate(trace.stdout):
            current = line.split(maxsplit=16)
            if current[1] == b"1" and previous and previous[1] == b"0":
                # A/B/EX in the last user frame hold endpoint, message, trap.
                # The shell sends TCSETPGRP to POSIX, then asks SIGPENDING.
                if previous[15] == b"1" and previous[4:6] == [b"2", b"68"] and handoff is None:
                    handoff = step
                if previous[15] == b"21" and handoff is not None and release is None:
                    release = step
            previous = current
        assert trace.wait() == 0
    assert handoff is not None and release is not None and handoff < release
    for step in (handoff, release):
        events.write_text(initial + uart_bytes(step, b"\x03"))
        result = subprocess.run([emulator, "run", *args], capture_output=True)
        assert b"Waiting " in result.stderr, result
        assert result.stdout == b"$ " + command + b"$ ", result

    events.write_text(initial + uart_bytes(release, b"\x1a"))
    stopped = subprocess.run([emulator, "run", *args], capture_output=True)
    assert b"Waiting " in stopped.stderr, stopped
    assert stopped.stdout == b"$ " + command + b"[1] + Stopped (SIGTSTP) " + command + b"$ ", stopped


with tempfile.TemporaryDirectory() as tmp:
    for image in (direct, ninep):
        interrupt_at_read(image, Path(tmp) / "read.events")
    archive = Path(tmp) / "job-tools.ustar"
    with tarfile.open(archive, "w", format=tarfile.USTAR_FORMAT) as disk:
        directory = tarfile.TarInfo("bin")
        directory.type = tarfile.DIRTYPE
        directory.mode = 0o755
        disk.addfile(directory)
        for name in ("cat", "job-probe", "printf", "sh", "sleep", "time", "wc"):
            binary = Path(binaries) / name
            entry = disk.gettarinfo(binary, arcname=f"bin/{name}")
            entry.mode = 0o755
            with binary.open("rb") as source:
                disk.addfile(entry, source)
        script = b"LONG_JOB='" + long_command + b"'\n"
        entry = tarfile.TarInfo("long-job")
        entry.mode = 0o644
        entry.size = len(script)
        disk.addfile(entry, BytesIO(script))
        scripts = {
            "fc-editor": b"""#!/bin/sh\nprintf '%s\\n' 'printf "history=%s\\n" edited' >| "$1"\n""",
            "fc-reject": b"#!/bin/sh\nexit 19\n",
        }
        for name, script in scripts.items():
            entry = tarfile.TarInfo(name)
            entry.size = len(script)
            entry.mode = 0o755
            disk.addfile(entry, BytesIO(script))
        vi_completion_fixture(disk)
        vi_locale_fixture(disk)
        vi_editor_fixture(disk)
    interrupt_during_launch(direct, archive, Path(tmp) / "uart.events")
    run(direct, archive, False)
    run(ninep, archive, True)
    run_vi(direct, archive)
    run_vi(ninep, archive)
print("Foreground pipeline, Ctrl+C handoff races, status 130, partial-fork rollback, stopped job resume, Ctrl+Z, async pipelines, bg, wait, command lists, multiline input, if, loop interruption, case, for, groups and read passed")
