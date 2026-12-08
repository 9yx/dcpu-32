"""Exercise the POSIX pager over the guest terminal and file services."""
import errno
from io import BytesIO
import os
from pathlib import Path
import pty
import select
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
import time

emulator, direct, ninep, binaries = sys.argv[1:]


def receive(master, marker):
    data = bytearray()
    end = time.monotonic() + 10
    while marker not in data:
        remaining = end - time.monotonic()
        if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
            raise AssertionError((marker, bytes(data)))
        try:
            block = os.read(master, 4096)
        except OSError as error:
            if error.errno == errno.EIO:
                raise AssertionError((marker, bytes(data))) from error
            raise
        assert block, (marker, bytes(data))
        data.extend(block)
    return bytes(data)


def send(master, command, marker):
    os.write(master, command)
    return receive(master, marker)


def verify(image, volume):
    master, slave = pty.openpty()
    guest = subprocess.Popen(
        [emulator, "run", image, "650000000", "--ram-mib", "32",
         "--console", "--disk-ro", volume], stdin=slave, stdout=slave, stderr=subprocess.PIPE,
    )
    os.close(slave)
    try:
        receive(master, b"$ ")
        filtered = send(master, b"sh /filter\n", b"$ ")
        assert b"more filter passed\r\n" in filtered, filtered

        locale_prompt = b"\r\n/locale-pages: "
        localized = send(master, "LC_ALL=C.UTF-8 more -i -n3 -p '/^ж$' /locale-pages\n".encode(), locale_prompt)
        assert "Ж\r\nch\r\n".encode() in localized and b"before\r\n" not in localized, localized
        missed = send(master, b"/^missing\n", locale_prompt)
        assert b"pattern not found\r\n" in missed, missed
        repeated = send(master, b"n", locale_prompt)
        assert b"pattern not found\r\n" in repeated, repeated
        send(master, b"q", b"$ ")
        startup_miss = send(master, b"more -n3 -p '/^missing$' -p '/^following$' /locale-pages\n", locale_prompt)
        assert b"pattern not found\r\n" in startup_miss and b"before\r\n" in startup_miss, startup_miss
        send(master, b"q", b"$ ")

        compiled = send(master, b"localedef -i /collation -f UTF-8 /tmp/more-locale && echo locale-ready\n", b"$ ")
        assert b"\r\nlocale-ready\r\n" in compiled, compiled
        collated = send(master, b"LOCPATH=/tmp LC_COLLATE=more-locale LC_CTYPE=C.UTF-8 more -n3 -p '/^[[.ch.]]$' /locale-pages\n",
                        locale_prompt)
        assert b"ch\r\nfollowing\r\n" in collated and b"before\r\n" not in collated, collated
        send(master, b"q", b"$ ")

        scroll_prompt = b"\r\n/scroll-pages: "
        send(master, b"more -n3 /scroll-pages\n", scroll_prompt)
        advanced = send(master, b"7j", scroll_prompt)
        assert b"r03\r\nr04\r\nr05\r\nr06\r\nr07\r\nr08\r\nr09\r\n" in advanced, advanced
        backed = send(master, b"6k", scroll_prompt)
        assert all(f"r{line:02}\r\n".encode() in backed for line in range(2, 8)), backed
        assert backed.endswith(b"r02\r\nr03" + scroll_prompt), backed
        skipped = send(master, b"6f", scroll_prompt)
        assert b"r08\r\nr09\r\n" in skipped and b"r07\r\n" not in skipped, skipped
        skipped = send(master, b"6b", scroll_prompt)
        assert b"r02\r\nr03\r\n" in skipped and b"r04\r\n" not in skipped, skipped
        advanced = send(master, b"6 ", scroll_prompt)
        assert b"r04\r\nr05\r\nr06\r\nr07\r\nr08\r\nr09\r\n" in advanced, advanced
        backed = send(master, b"6u", scroll_prompt)
        assert all(f"r{line:02}\r\n".encode() in backed for line in range(2, 8)), backed
        send(master, b"q", b"$ ")
        initial_scroll = send(master, b"more -n3 -p 7j /scroll-pages\n", scroll_prompt)
        assert b"r08\r\nr09\r\n" in initial_scroll and b"r07\r\n" not in initial_scroll, initial_scroll
        send(master, b"q", b"$ ")

        send(master, b"more -n3 /scroll-pages\n", scroll_prompt)
        send(master, b"2g", scroll_prompt)
        for command in (b"3k", b"b", b"3u", b"100j"):
            refused = send(master, command, b"/scroll-pages: ")
            assert refused.endswith(b"\x07/scroll-pages: "), refused
        advanced = send(master, b"j", scroll_prompt)
        assert advanced.endswith(b"r03\r\nr04" + scroll_prompt), advanced
        send(master, b"q", b"$ ")

        end_prompt = b"\r\n/scroll-pages (END): "
        send(master, b"more -n3 /scroll-pages\n", scroll_prompt)
        skipped = send(master, b"3s", scroll_prompt)
        assert skipped.endswith(b"r05\r\nr06" + scroll_prompt), skipped
        skipped = send(master, b"14s", b": ")
        assert skipped.endswith(b"r19\r\nr20" + end_prompt), skipped
        send(master, b"q", b"$ ")
        send(master, b"more -n3 /scroll-pages\n", scroll_prompt)
        skipped = send(master, b"100s", b": ")
        assert skipped.endswith(b"r19\r\nr20" + end_prompt), skipped
        send(master, b"q", b"$ ")

        help_source_prompt = b"\r\n/scroll-pages: "
        send(master, b"more -n3 /scroll-pages\n", help_source_prompt)
        send(master, b"4g", help_source_prompt)
        os.write(master, b"h")
        help_page = receive(master, b": ")
        assert help_page.endswith(b"\r\nhelp: "), help_page
        assert b"f/Space" in help_page and b"next file" not in help_page, help_page
        help_end = send(master, b"G", b"\r\nhelp (END): ")
        assert b"exit help" in help_end, help_end
        restored = send(master, b"f", help_source_prompt)
        assert restored.endswith(b"r04\r\nr05" + help_source_prompt), restored
        send(master, b"q", b"$ ")

        first = send(master, b"more -n3 /pages /other\n", b"/pages: ")
        assert b"alpha\r\nbeta\r\n" in first, first
        after_page = send(master, b" ", b"/pages: ")
        assert b"gamma\r\ndelta\r\n" in after_page, after_page
        after_search = send(master, b"/^last\n", b"/pages (END) (next: /other): ")
        assert b"last\r\nomega\r\n" in after_search, after_search
        other = send(master, b" ", b"/other (END): ")
        assert b"other\r\n" in other, other
        previous = send(master, b":p", b"/pages: ")
        assert b"alpha\r\nbeta\r\n" in previous, previous
        send(master, b"q", b"$ ")

        send(master, b"more -n3 /pages /short /absent /also-absent /other\n", b"/pages: ")
        after_errors = send(master, b"2:n", b"/other (END): ")
        assert b"more: /absent:" in after_errors and b"more: /also-absent:" in after_errors, after_errors
        after_errors = send(master, b":p", b"): ")
        assert b"more: /absent:" in after_errors and b"more: /also-absent:" in after_errors, after_errors
        assert b"ok\r\n/short (END) (next: /absent): " in after_errors, after_errors
        send(master, b"q", b"$ ")
        send(master, b"printf 'pager result=%d\\n' \"$?\"\n", b"\r\npager result=1\r\n$ ")

        positioned = send(master, b'MORE=-n3 more -i -p "/^GAMMA" /pages\n', b"/pages: ")
        assert b"gamma\r\ndelta\r\n" in positioned and b"alpha\r\n" not in positioned, positioned
        send(master, b"q", b"$ ")

        send(master, b"DEST='/spaced name' more -n3 /pages\n", b"/pages: ")
        examined = send(master, b':e "$DEST"\n', b"/spaced name (END): ")
        assert b"with spaces\r\n" in examined, examined
        previous = send(master, b":e #\n", b"/pages: ")
        assert b"alpha\r\nbeta\r\n" in previous, previous
        missing = send(master, b":e /absent\n", b"cannot examine or reload file\r\n/pages: ")
        assert b"cannot examine or reload file" in missing, missing
        advanced = send(master, b" ", b"/pages: ")
        assert b"gamma\r\ndelta\r\n" in advanced, advanced
        current = send(master, b":e\n", b"/pages: ")
        assert b"alpha\r\nbeta\r\n" in current, current
        send(master, b"q", b"$ ")

        send(master, b"cat /pages >/tmp/reload\n", b"$ ")
        send(master, b"more -n3 /tmp/reload\n", b"/tmp/reload: ")
        update = (
            b":e $(mv /tmp/reload /tmp/renamed; "
            b"printf 'changed-one\\nchanged-two\\nchanged-three\\n' >/tmp/renamed; printf /absent)\n"
        )
        current = send(master, update, b"cannot examine or reload file\r\n/tmp/reload: ")
        assert b"cannot examine or reload file" in current, current
        cached = send(master, b"r", b"/tmp/reload: ")
        assert b"alpha\r\nbeta\r\n" in cached, cached
        reloaded = send(master, b"R", b"/tmp/reload: ")
        assert b"changed-one\r\nchanged-two\r\n" in reloaded, reloaded
        send(master, b"q", b"$ ")

        send(master, b"COLUMNS=8 EDITOR=/vi more -sn3 /editor-source\n", b"/editor-source: ")
        wrapped = send(master, b"4g", b"/editor-source: ")
        assert b"ijklm\r\nomega\r\n" in wrapped, wrapped
        editing = send(master, b"v", b"editor input: ")
        assert b"editor args:-c|4|/editor-source\r\n" in editing, editing
        echoed = send(master, b"guest", b"guest")
        assert b"editor read:" not in echoed, echoed
        restored = send(master, b"\n", b"/editor-source: ")
        assert b"editor read:guest\r\n" in restored and b"ijklm\r\nomega\r\n" in restored, restored
        send(master, b"v", b"editor input: ")
        interrupted = send(master, b"\x03", b"/editor-source: ")
        assert b"ijklm\r\nomega\r\n" in interrupted, interrupted
        send(master, b"q", b"$ ")

        send(master, b"EDITOR=/missing more -n3 /pages\n", b"/pages: ")
        failed_editor = send(master, b"v", b"alpha\r\nbeta\r\n/pages: ")
        assert b"cannot run editor" in failed_editor, failed_editor
        send(master, b"q", b"$ ")

        initial = send(
            master,
            b"stty rows 3 cols 8; (trap '' TTOU; sleep 2; stty rows 4 cols 5 </dev/tty) & more /resize-source\n",
            b"/resize-source: ",
        )
        assert b"abcdefgh\r\nijklmnop\r\n" in initial, initial
        moved = send(master, b"2g", b"/resize-source: ")
        assert b"ijklmnop\r\nsecond-l\r\n" in moved, moved
        os.write(master, b"/^second")
        resized = receive(master, b"/resize-source: ")
        assert b"fghij\r\nklmno\r\np\r\n" in resized, resized
        found = send(master, b"\n", b"/resize-source: ")
        assert b"secon\r\nd-lin\r\ne\r\n" in found, found
        send(master, b"2g", b"/resize-source: ")
        send(master, b"\x1a", b"$ ")
        resumed = send(master, b"fg\n", b"/resize-source: ")
        assert b"fghij\r\nklmno\r\np\r\n" in resumed, resumed
        send(master, b"q", b"$ ")
        send(master, b"stty rows 24 cols 80\n", b"$ ")

        wide_prompt = b"\r\n/wide-pages: "
        wide = send(master, b"LC_ALL=C.UTF-8 COLUMNS=4 more -n3 /wide-pages\n", wide_prompt)
        assert wide.endswith("abc\r\n界de".encode() + wide_prompt), wide
        wide = send(master, b"f", wide_prompt)
        assert wide.endswith("абвг\r\nabcd\u0301".encode() + wide_prompt), wide
        wide = send(master, b"f", wide_prompt)
        assert wide.endswith("e\r\n界  ".encode() + wide_prompt), wide
        wide = send(master, b"f", wide_prompt)
        assert wide.endswith("x\r\n\x1b[4m界\x1b[0m\x1b[1m界\x1b[0m".encode() + wide_prompt), wide
        send(master, b"q", b"$ ")

        send(master, b"COLUMNS=4 more -sn3 /position-source /short\n", b"/position-source: ")
        wrapped_position = send(master, b"=", b"/position-source: ")
        assert b"/position-source (1/2) line 1, byte 8/23 (34%)\r\n" in wrapped_position, wrapped_position
        send(master, b" ", b"/position-source: ")
        squeezed_position = send(master, b"\x07", b"/position-source: ")
        assert b"/position-source (1/2) line 4, byte 12/23 (52%)\r\n" in squeezed_position, squeezed_position
        send(master, b"G", b"/position-source (END) (next: /short): ")
        end_position = send(master, b"=", b"/position-source (END) (next: /short): ")
        assert b"/position-source (1/2) line 6, byte 23/23 (100%)\r\n" in end_position, end_position
        send(master, b":n", b"/short (END): ")
        short_position = send(master, b"=", b"/short (END): ")
        assert b"/short (2/2)\r\n" in short_position and b"byte" not in short_position, short_position
        send(master, b"q", b"$ ")

        tagged = send(master, b"more -n3 -t number /other\n", b"/tags-target: ")
        assert b"numeric target\r\n  A.*[3]/\\\r\n" in tagged, tagged
        following = send(master, b":n", b"/other (END): ")
        assert b"other\r\n" in following, following
        literal = send(master, b":t literal\n", b"/tags-target: ")
        assert b"  A.*[3]/\\\r\nquestion?mark\r\n" in literal, literal
        question = send(master, b":t question\n", b"/tags-target: ")
        assert b"question?mark\r\nafter\r\n" in question, question
        missing_tag = send(master, b":t missing\n", b"cannot find or open tag\r\n/tags-target: ")
        assert b"question?mark\r\n" not in missing_tag, missing_tag
        previous = send(master, b":e #\n", b"/other (END): ")
        assert b"other\r\n" in previous, previous
        send(master, b"q", b"$ ")

        wrapped_tag = send(master, b"COLUMNS=8 more -n3 -t wrap\n", b"/tags-target: ")
        assert b"needle\r\nnumeric \r\n" in wrapped_tag and b"01234567\r\n" not in wrapped_tag, wrapped_tag
        send(master, b"q", b"$ ")
        after_tag = send(master, b"more -n3 -t number -p j\n", b"/tags-target: ")
        assert b"  A.*[3]/\\\r\nquestion?mark\r\n" in after_tag and b"numeric target\r\n" not in after_tag, after_tag
        send(master, b"q", b"$ ")
        fallback = send(master, b"more -n3 -t broken -p 4g\n", b"before\r\n01234567needle\r\n/tags-target: ")
        assert b"tag address not found" in fallback, fallback
        send(master, b"q", b"$ ")
        unknown = send(master, b"more -t missing /pages\n", b"$ ")
        assert b"cannot find tag" in unknown and b"alpha\r\n" not in unknown, unknown

        # The producer holds its pipe open while waiting for a writer on another FIFO.
        send(master, b"mkfifo /tmp/more-release\n", b"$ ")
        streamed = send(master, b"(printf 'pipe-one\\npipe-two\\n'; read x </tmp/more-release) | more -n3\n", b"-: ")
        assert b"pipe-one\r\npipe-two\r\n" in streamed, streamed
        streamed = send(master, b"R", b"-: ")
        assert b"pipe-one\r\npipe-two\r\n" in streamed, streamed
        pipe_position = send(master, b"=", b"-: ")
        assert b"- (1/1)\r\n" in pipe_position and b"byte" not in pipe_position, pipe_position
        fifo = send(master, b":e /tmp/more-release\n", b"cannot examine or reload file\r\n-: ")
        assert b"cannot examine or reload file" in fifo, fifo
        send(master, b"\x03", b"$ ")
        os.write(master, b"exit 0\n")
        _, errors = guest.communicate(timeout=10)
        assert guest.returncode == 0 and b"Halted " in errors, (guest.returncode, errors)
    finally:
        if guest.poll() is None:
            guest.kill()
            guest.communicate(timeout=5)
        os.close(master)


with TemporaryDirectory() as temporary:
    volume = str(Path(temporary) / "more.ustar")
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        files = [(f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
                 for name in ("sh", "more", "cat", "cmp", "printf", "mkfifo", "mv", "stty", "sleep", "localedef", "echo")]
        files += [
            ("filter", br"""set -e
more /plain - </suffix >/tmp/unchanged
cmp /tmp/unchanged /all
more -sn2 -p invalid /plain - </suffix >/tmp/squeezed
cmp /tmp/squeezed /expected
more -t missing /plain >/tmp/filter-tag
cmp /tmp/filter-tag /plain
printf 'more filter passed\n'
""", 0o644),
            ("plain", b"first\n\n\nmiddle\r\n", 0o644),
            ("suffix", b"\n\nlast", 0o644),
            ("all", b"first\n\n\nmiddle\r\n\n\nlast", 0o644),
            ("expected", b"first\n\nmiddle\r\n\nlast", 0o644),
            ("pages", b"alpha\nbeta\ngamma\ndelta\nlast\nomega\n", 0o644),
            ("locale-pages", "before\nЖ\nch\nfollowing\nend\n".encode(), 0o644),
            ("scroll-pages", "".join(f"r{line:02}\n" for line in range(1, 21)).encode(), 0o644),
            ("collation", b'LC_COLLATE\ncollating-element <ch> from "ch"\n'
                          b'order_start\n<c>\n<h>\n<ch>\nUNDEFINED\norder_end\nEND LC_COLLATE\n', 0o644),
            ("other", b"other\n", 0o644),
            ("spaced name", b"with spaces\n", 0o644),
            ("editor-source", b"start\n\n\nabcdefghijklm\nomega\nlast\n", 0o644),
            ("resize-source", b"abcdefghijklmnop\nsecond-line\nthird-line\nlast\n", 0o644),
            ("wide-pages", "abc界de\nабвг\nabcd\u0301e\n界\tx\n__\b\b界界\b\b界\nend\n".encode(), 0o644),
            ("position-source", b"abcdefghi\n\n\nsecond\nlast", 0o644),
            ("short", b"ok\n", 0o644),
            ("tags-target", b"before\n01234567needle\nnumeric target\n  A.*[3]/\\\nquestion?mark\nafter\nlast-one\nlast-two\n", 0o644),
            ("tags", (
                b"broken\t/tags-target\t999\n"
                b"literal\t/tags-target\t/^  A.*[3]\\/\\\\$/\n"
                b"number\t/tags-target\t3\n"
                b"question\t/tags-target\t?^question\\?mark$?\n"
                b"wrap\t/tags-target\t/needle/\n"
            ), 0o644),
            ("vi", br"""#!/bin/sh
printf 'editor args:%s|%s|%s\neditor input: ' "$1" "$2" "$3"
IFS= read -r line
printf 'editor read:%s\n' "$line"
""", 0o755),
        ]
        for name, data, mode in files:
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), mode
            archive.addfile(entry, BytesIO(data))
    for image in direct, ninep:
        verify(image, volume)
print("Guest more passed for tags, position, resizing, editor invocation, reload, and streaming in both filesystem profiles")
