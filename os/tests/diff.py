"""Verify diff edits, presentations and directory handling in both guest profiles."""
from io import BytesIO
from itertools import product
from pathlib import Path
from struct import pack
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
normal = b"0a1\n> start\n2c3\n< old\n---\n> new\n4d4\n< remove\n5a6\n> trail\n"
uniform = b"@@ -1,5 +1,6 @@\n+start\n keep\n-old\n+new\n same\n-remove\n end\n+trail\n"
utc = (b"--- /old\t1970-01-01 00:00:00.000000000 +0000\n"
       b"+++ /new\t1970-01-01 00:00:00.000000000 +0000\n")
context = (
    b"*** /old Thu Jan  1 00:00:00 1970\n--- /new Thu Jan  1 00:00:00 1970\n"
    b"***************\n*** 1,5 ****\n  keep\n! old\n  same\n- remove\n  end\n"
    b"--- 1,6 ----\n+ start\n  keep\n! new\n  same\n  end\n+ trail\n"
)
ed_script = b"5a\ntrail\n.\n4d\n2c\nnew\n.\n0a\nstart\n.\n"
dot_script = b"0a\n..\ntext\n..\n.\n1s/^\\.\\.$/./\n3s/^\\.\\.$/./\n"
deep_component = b"d" * 220
deep_script = b"d=" + deep_component + br"""
for side in before after
do
    (
        mkdir "/tmp/$side" && cd "/tmp/$side" || exit 3
        for level in 1 2 3 4 5 6
        do
            mkdir "$d" && cd "$d" || exit 3
        done
        printf '%s\n' "$side" > changed
        printf '%s\n' same > same
        if test "$side" = before; then : > extra; fi
    ) || exit 3
done
diff -r /tmp/before /tmp/after
"""
deep_suffix = (b"/" + deep_component) * 6
deep_before = b"/tmp/before" + deep_suffix
deep_after = b"/tmp/after" + deep_suffix
deep_case = (b"( . /deep )", b"diff -r " + deep_before + b"/changed " + deep_after + b"/changed\n"
             b"1c1\n< before\n---\n> after\nOnly in " + deep_before + b": extra\n", 1)
deep_stdin_case = (b"diff -r - /tmp/after </tmp/before",
                   b"diff -r -" + deep_suffix + b"/changed " + deep_after + b"/changed\n"
                   b"1c1\n< before\n---\n> after\nOnly in -" + deep_suffix + b": extra\n", 1)
cases = (
    (b"diff /old /old", b"", 0),
    (b"diff /old /new", normal, 1),
    (b"diff -U0 /old /new", utc + b"@@ -0,0 +1 @@\n+start\n@@ -2 +3 @@\n-old\n+new\n"
     b"@@ -4 +4,0 @@\n-remove\n@@ -5,0 +6 @@\n+trail\n", 1),
    (b"diff -U 1 /old /new", utc + uniform, 1),
    (b"diff -U1 /spread1 /spread2", utc.replace(b"/old", b"/spread1").replace(b"/new", b"/spread2")
     + b"@@ -1,2 +1,2 @@\n-a\n+A\n b\n@@ -6,2 +6,2 @@\n f\n-g\n+G\n", 1),
    (b"TZ=EST5 diff -u /old /new", utc.replace(b"1970-01-01 00:00:00.000000000 +0000",
                                                    b"1969-12-31 19:00:00.000000000 -0500") + uniform, 1),
    (b"TZ=:America/Test_EST diff -u /old /new", utc.replace(b"1970-01-01 00:00:00.000000000 +0000",
                                                            b"1969-12-31 19:00:00.000000000 -0500") + uniform, 1),
    (b"diff -c /old /new", context, 1),
    (b"diff -C1 /old /new", context, 1),
    (b"LC_TIME=ru_RU.UTF-8 diff -c /old /new",
     context.replace(b"Thu Jan  1 00:00:00 1970", b"01.01.1970, 00:00:00"), 1),
    (b"LC_TIME=ru_RU.UTF-8 TZ=EST5 diff -C1 /old /new",
     context.replace(b"Thu Jan  1 00:00:00 1970", b"31.12.1969, 19:00:00"), 1),
    (b"LC_ALL=C LC_TIME=ru_RU.UTF-8 diff -c /old /new", context, 1),
    (b"LC_TIME=ru_RU.UTF-8 diff -u /old /new", utc + uniform, 1),
    (b"localedef -i /time.src -f UTF-8 /tmp/diff-time >/dev/null", b"", 0),
    (b"LOCPATH=/tmp LC_TIME=diff-time diff -c /old /new",
     context.replace(b"Thu Jan  1 00:00:00 1970", b"1970 00:00:00"), 1),
    (b"diff -e /old /new", ed_script, 1),
    (b"diff -e /empty /dots", dot_script, 1),
    (b"diff -f /old /new", b"a0\nstart\n.\nc2\nnew\n.\nd4\na5\ntrail\n.\n", 1),
    (b"diff -f /dots /empty", b"d1 3\n", 1),
    (b"diff -b /spaces1 /spaces2", b"", 0),
    (b"diff -b /spaces1 /spaces3", b"2c2\n< beta\t gamma\n---\n> betagamma\n", 1),
    (b"LC_ALL=C.UTF-8 diff -b /unicode-spaces /ascii-spaces", b"", 0),
    (b"LC_ALL=C LC_CTYPE=C.UTF-8 diff -b /unicode-spaces /ascii-spaces",
     "1c1\n< \u2003alpha\u3000\u2003beta\u3000\n---\n> \talpha beta\n".encode(), 1),
    (b"LC_ALL=C.UTF-8 diff -b /ascii-spaces /no-final-newline",
     b"1c1\n< \talpha beta\n---\n> \talpha beta\n\\ No newline at end of file\n", 1),
    (b"LC_ALL=C.UTF-8 diff -b /malformed1 /malformed2",
     b"1c1\n< \x80\n---\n> \x81\n", 1),
    (b"diff /binary1 /binary2", b"Binary files /binary1 and /binary2 differ\n", 1),
    (b"diff /empty /partial", b"0a1\n> partial\n\\ No newline at end of file\n", 1),
    (b"diff /large1 /large2", b"206c206\n< line 0205 of the comparison fixture\n---\n"
     b"> changed after several input blocks\n", 1),
    (br"""printf 'left\n' | diff - /match""", b"1c1\n< left\n---\n> same\n", 1),
    (b"diff /match /treeB", b"", 0),
    (b"diff - /treeB </treeA", b"Common subdirectories: -/common and /treeB/common\nOnly in -: lone\n", 1),
    (b"diff -r /treeB - </treeA", b"diff -r /treeB/common/value -/common/value\n"
     b"1c1\n< second\n---\n> first\nOnly in -: lone\n", 1),
    (b"diff /match - </treeB", b"", 0),
    (b"diff - /match </treeB", b"", 0),
    (b"diff - - </treeB", b"", 0),
    (b"diff /match - <&-", b"diff: cannot compare files or write differences\n", 2),
    (b"diff -- -/match /match", b"", 0),
    (b"diff /treeA /treeB", b"Common subdirectories: /treeA/common and /treeB/common\nOnly in /treeA: lone\n", 1),
    (b"diff -r /treeA /treeB", b"diff -r /treeA/common/value /treeB/common/value\n"
     b"1c1\n< first\n---\n> second\nOnly in /treeA: lone\n", 1),
    (b"diff -r /treeB /treeB", b"", 0),
    (b"diff /missing /old", b"diff: cannot compare files or write differences\n", 2),
    (b"diff -C0 /old /new", b"diff: usage: diff [-bcruef] [-C lines|-U lines] file1 file2\n", 2),
    (b"mkdir /tmp/a /tmp/b && mkfifo /tmp/a/pipe /tmp/b/pipe && diff -r /tmp/a /tmp/b",
     b"Files /tmp/a/pipe and /tmp/b/pipe have different types or devices\n", 1),
    (b"ln -s . /tmp/a/loop && ln -s . /tmp/b/loop && diff -r /tmp/a /tmp/b",
     b"diff: recursive directory loop\n", 2),
)

files = {
    "deep": deep_script,
    "old": b"keep\nold\nsame\nremove\nend\n",
    "new": b"start\nkeep\nnew\nsame\nend\ntrail\n",
    "empty": b"",
    "dots": b".\ntext\n.\n",
    "spread1": b"a\nb\nc\nd\ne\nf\ng\n",
    "spread2": b"A\nb\nc\nd\ne\nf\nG\n",
    "spaces1": b" alpha \t\nbeta\t gamma\n",
    "spaces2": b"\talpha\nbeta gamma\t\n",
    "spaces3": b"\talpha\nbetagamma\n",
    "unicode-spaces": "\u2003alpha\u3000\u2003beta\u3000\n".encode(),
    "ascii-spaces": b"\talpha beta\n",
    "no-final-newline": b"\talpha beta",
    "malformed1": b"\x80\n",
    "malformed2": b"\x81\n",
    "time.src": b'LC_TIME\nd_t_fmt "%Y%n%T"\nEND LC_TIME\n',
    "binary1": b"prefix\x00a\n",
    "binary2": b"prefix\x00b\n",
    "partial": b"partial",
    "match": b"same\n",
    "-/match": b"same\n",
    "treeA/match": b"same\n",
    "treeB/match": b"same\n",
    "treeA/lone": b"only here\n",
    "treeA/common/value": b"first\n",
    "treeB/common/value": b"second\n",
}
files["large1"] = b"".join(f"line {n:04d} of the comparison fixture\n".encode() for n in range(300))
files["large2"] = files["large1"].replace(b"line 0205 of the comparison fixture", b"changed after several input blocks")


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "diff.ustar"
    events = Path(directory) / "uart.events"
    # Give the deep fixture a fresh writable filesystem.
    groups = (("checks", cases), ("checks-deep", (deep_case, deep_stdin_case)))
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for folder in ("bin", "-", "treeA", "treeB", "treeA/common", "treeB/common",
                       "usr", "usr/share", "usr/share/zoneinfo", "usr/share/zoneinfo/America"):
            entry = tarfile.TarInfo(folder)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        for name in ("sh", "diff", "printf", "mkdir", "ln", "mkfifo", "localedef"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        est = b"TZif" + bytes(16) + pack(">6I", 0, 0, 0, 0, 1, 4)
        est += pack(">iBB", -18000, 0, 0) + b"EST\0"
        add(archive, "usr/share/zoneinfo/America/Test_EST", est)
        for name, data in files.items():
            add(archive, name, data)
        for script, group in groups:
            add(archive, script, b"".join(
                command + b"\nprintf 'status:%s\\n' \"$?\"\n" for command, _, _ in group
            ))

    for image, (script, group) in product((direct, ninep), groups):
        invocation = f"sh /{script}".encode()
        events.write_text("".join(f"0 rx {byte}\n" for byte in invocation + b"\nexit\n"))
        result = subprocess.run(
            [emulator, "run", image, "1400000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=100,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout[-300:])
        opening = b"$ " + invocation + b"\n"
        assert result.stdout.startswith(opening), result.stdout[:100]
        output = result.stdout[len(opening):]
        for command, data, status in group:
            expected = data + f"status:{status}\n".encode()
            assert output.startswith(expected), (image, command, expected, output[:240])
            output = output[len(expected):]
        assert output == b"$ exit\nconsole: stopped\n", output

print(f"POSIX diff passed {len(cases) + 2} guest cases in each filesystem profile")
