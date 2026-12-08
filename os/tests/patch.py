"""Round-trip guest diff output and exercise POSIX patch file handling."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = br"""mkdir /tmp/work && cd /tmp/work || exit 99
cp /old target && diff -u /old /new | patch target
cmp /new target; printf 'unified:%s\n' "$?"
cp /old target && diff -c /old /new | patch -c target
cmp /new target; printf 'context:%s\n' "$?"
cp /old target && LC_TIME=ru_RU.UTF-8 diff -c /old /new | patch -c target
cmp /new target; printf 'localized-context:%s\n' "$?"
cp /old target && diff /old /new | patch -n target
cmp /new target; printf 'normal:%s\n' "$?"
diff -e /empty /dots | patch -e -o listed /empty
cmp /dots listed; printf 'ed:%s\n' "$?"
cp /old target
diff -u /old /new | patch -b target
cmp /old target.orig; printf 'backup:%s\n' "$?"
diff -u /old /new | patch -N target
cmp /new target; printf 'already:%s\n' "$?"
diff -u /old /new | patch -R target
cmp /old target; printf 'reverse:%s\n' "$?"
printf 'prefix\nline\nend\n' >target
patch -i /short -p1
cat target
printf ' header differs\nold\ntail\n' >target
patch -i /fuzz target
cat target
printf 'left\told\n' >target
patch -l -i /blanks target
cat target
patch -i /define -D FEATURE -o conditional target
cat conditional
printf 'unmatched\n' >target
patch -i /short -r rejected target
printf 'rejected:%s\n' "$?"
cat target rejected
patch -i /bad target
printf 'bad:%s\n' "$?"
cat target
printf 'first\n' >target
printf 'original output\n' >combined
patch -b -d /tmp/work -i /series -o combined
cat target combined combined.orig
printf 'head\n' >target
patch -i /copied target
cat target
patch -i /indexed
cat target
patch -e -i /rejected-ed target
printf 'ed-rejected:%s\n' "$?"
cat target target.rej
patch -i /create
cat fresh
patch -i /remove
test ! -e fresh; printf 'removed:%s\n' "$?"
"""

expected = b"""$ sh /checks
unified:0
context:0
localized-context:0
normal:0
ed:0
backup:0
already:0
reverse:0
prefix
updated
end
 header differs
new
tail
right new
#ifndef FEATURE
right new
#else
new feature
#endif
patch: /tmp/work/target: one or more hunks rejected
rejected:1
unmatched
***************
*** 1 ****
! line
--- 1 ----
! updated
patch: /bad: invalid patch input
bad:2
unmatched
first
second
third
original output
head
tail
indexed
tail
patch: /tmp/work/target: one or more hunks rejected
ed-rejected:1
indexed
tail
***************
*** 3 ****
--- 4 ----
+ out of range
fresh contents
removed:0
$ exit
console: stopped
"""

fixtures = {
    "old": b"keep\nold\nsame\nremove\nend\n",
    "new": b"start\nkeep\nnew\nsame\nend\ntrail\n",
    "empty": b"",
    "dots": b".\ntext\n.\n",
    "short": b"--- a/target\n+++ b/target\n@@ -1 +1 @@\n-line\n+updated\n",
    "fuzz": b"--- target\n+++ target\n@@ -1,3 +1,3 @@\n header\n-old\n+new\n tail\n",
    "blanks": b"1c1\n< left old\n---\n> right new\n",
    "define": b"1c1\n< right new\n---\n> new feature\n",
    "bad": b"--- target\n+++ target\n@@ -1 +1,2 @@\n-unmatched\n+bad\n",
    "series": b"--- target\n+++ target\n@@ -1 +1 @@\n-first\n+second\n"
              b"--- target\n+++ target\n@@ -1 +1 @@\n-second\n+third\n",
    "copied": b"*** target\n--- target\n***************\n*** 1 ****\n--- 1,2 ----\n  head\n+ tail\n",
    "indexed": b"    Index: target\n    1c1\n    < head\n    ---\n    > indexed\n",
    "rejected-ed": b"3a\nout of range\n.\n",
    "create": b"--- /dev/null\n+++ fresh\n@@ -0,0 +1 @@\n+fresh contents\n",
    "remove": b"--- fresh\n+++ /dev/null\n@@ -1 +0,0 @@\n-fresh contents\n",
}


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "patch.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "diff", "patch", "cp", "cmp", "cat", "printf", "mkdir"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name, data in fixtures.items():
            add(archive, name, data)
        add(archive, "checks", script)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=60,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout[-300:])
        assert result.stdout == expected, (image, result.stdout, expected)

print("POSIX patch passed diff round-trips, offsets, rejects and backups in both profiles")
