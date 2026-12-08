"""Verify guest nohup descriptors, status, signals and output files."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]

script = br"""cd /tmp || exit 99
mkdir work fallback nohome
cd work || exit 99
umask 777
nohup -- sh /payload first
printf 'payload:%s\n' "$?"
cat nohup.out
set -- $(ls -ld nohup.out)
printf 'created:%s\n' "$1"
umask 022
chmod 644 nohup.out
nohup sh /payload second
cat nohup.out
set -- $(ls -ld nohup.out)
printf 'existing:%s\n' "$1"

nohup sh /payload separate 2>stderr
cat stderr
nohup sh /payload merged >merged
cat merged
nohup sh /payload kept >out 2>err
cat out err

rm nohup.out
nohup sh -c 'echo stderr-only >&2' 1>&-
cat nohup.out
rm nohup.out
nohup sh -c 'echo stdout-only' 2>&-
cat nohup.out
rm nohup.out
mkdir nohup.out
HOME=/tmp/fallback nohup sh /payload fallback
cat /tmp/fallback/nohup.out
HOME=/tmp/nohome/missing nohup sh -c 'echo wrong >/tmp/unexpected'
printf 'redirect:%s\n' "$?"
test ! -e /tmp/unexpected
printf 'not-invoked:%s\n' "$?"

printf 'stdin preserved\n' | nohup cat >input 2>err
cat input
nohup sh -c 'kill -TERM "$$"; echo wrong' >out 2>err
printf 'term:%s\n' "$?"
test ! -s out
printf 'term-stopped:%s\n' "$?"
nohup missing-command >out 2>err
printf 'missing:%s\n' "$?"
nohup /payload >out 2>err
printf 'unexecutable:%s\n' "$?"
nohup -- >out 2>err
printf 'usage:%s\n' "$?"
"""

payload = br"""kill -HUP "$$"
if test "$1" = first; then
    mkdir /tmp/mask-check
    set -- "$1" $(ls -ld /tmp/mask-check)
    printf 'inherited-mask:%s\n' "$2"
fi
printf 'out:%s\n' "$1"
printf 'err:%s\n' "$1" >&2
exit 23
"""

expected = b"""$ sh /checks
nohup: nohup.out: appending output
payload:23
inherited-mask:d---------
out:first
err:first
created:-rw-------
nohup: nohup.out: appending output
inherited-mask:d---------
out:first
err:first
out:second
err:second
existing:-rw-r--r--
nohup: nohup.out: appending output
err:separate
out:merged
err:merged
out:kept
err:kept
stderr-only
stdout-only
nohup: /tmp/fallback/nohup.out: appending output
out:fallback
err:fallback
nohup: nohup.out: cannot redirect output
redirect:127
not-invoked:0
stdin preserved
term:143
term-stopped:0
missing:127
unexecutable:126
usage:127
$ exit
console: stopped
"""

with TemporaryDirectory() as directory:
    volume = Path(directory) / "nohup.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "nohup", "cat", "printf", "echo", "ls", "chmod", "mkdir", "rm"):
            executable = Path(binaries) / name
            entry = archive.gettarinfo(executable, arcname=f"bin/{name}")
            entry.mode = 0o755
            with executable.open("rb") as program:
                archive.addfile(entry, program)
        for name, content in (("checks", script), ("payload", payload)):
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(content), 0o644
            archive.addfile(entry, BytesIO(content))

    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "550000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected)

print("POSIX nohup passed signal, descriptor, file and exit status checks in both profiles")
