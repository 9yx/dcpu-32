"""Verify shell traps on the guest's live timers and signal delivery."""
from io import BytesIO
from pathlib import Path
from subprocess import TimeoutExpired, run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, binary_dir, *images = sys.argv[1:]
bins = Path(binary_dir)

checks = br"""command -V trap
sh -c 'trap "echo exit:\$?:\$name" EXIT; name=last; exit 29'
echo exit-status:$?
sh -c 'trap "exit 11" EXIT; false'
echo exit-override:$?
sh -c 'trap "echo eof:\$?" 0; false'
echo eof-status:$?
trap 'printf "saved:%s\n" "a'\''b"' USR2
saved=$(trap -p USR2)
trap - USR2
eval "$saved"
kill -USR2 "$$"
echo signal-status:$?
LONG_ACTION=': """ + b"x" * 2048 + br"""; trap "echo long-replaced" USR2; echo long-action'
trap "$LONG_ACTION" USR2 EXIT
saved=$(trap -p USR2)
trap - USR2 EXIT
eval "$saved"
kill -USR2 "$$"
kill -USR2 "$$"
trap - USR2
trap 'echo inherited-exit' EXIT
echo "substitute:$(echo output)"
echo "owned:$(trap 'echo own-exit' EXIT; echo body)"
trap 0
trap '' USR2
sh -c 'trap "echo should-not-run" USR2; kill -USR2 "$$"; echo inherited-ignore'
trap 12
sh -c 'trap ":" TERM; trap 15; kill -TERM "$$"; echo should-not-survive'
echo default-status:$?
trap 'echo on-wait:$?' USR1
sh -c 'while [ ! -f /tmp/wait-release ]; do sleep .02; done' &
job=$!
sh -c 'while [ ! -f /tmp/wait-armed ]; do sleep .02; done; sleep .4; kill -USR1 "$1"' sender "$$" &
: >/tmp/wait-armed
wait "$job"
echo wait-status:$?
: >/tmp/wait-release
wait "$job"
echo waited-again:$?
wait
trap 'echo on-foreground:$?' USR1
sh -c 'while [ ! -f /tmp/fg-ready ]; do sleep .02; done; kill -USR1 "$1"; : >/tmp/fg-sent' sender "$$" &
sh -c ': >/tmp/fg-ready; while [ ! -f /tmp/fg-sent ]; do sleep .02; done; echo foreground; exit 23'
echo foreground-status:$?
wait
trap 'echo child-notice' CHLD
sleep .3 &
wait "$!"
rc=$?
trap - CHLD
echo child-wait:$rc
echo done
"""

expected = [
    b"trap is a special shell builtin", b"exit:29:last", b"exit-status:29",
    b"exit-override:11", b"eof:1", b"eof-status:1",
    b"saved:a'b", b"signal-status:0", b"long-action", b"long-replaced", b"substitute:output",
    b"owned:body", b"own-exit", b"inherited-ignore", b"default-status:143",
    b"on-wait:138", b"wait-status:138", b"waited-again:0",
    b"foreground", b"on-foreground:23", b"foreground-status:23", b"child-notice", b"child-wait:146", b"done",
]

with TemporaryDirectory() as temporary:
    volume = Path(temporary) / "trap.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "sleep", "printf", "echo"):
            binary = bins / name
            entry = archive.gettarinfo(binary, arcname=f"bin/{name}")
            entry.mode = 0o755
            with binary.open("rb") as program:
                archive.addfile(entry, program)
        entry = tarfile.TarInfo("checks")
        entry.size = len(checks)
        archive.addfile(entry, BytesIO(checks))

    for image in images:
        try:
            result = run([emulator, "run", image, "350000000", "--ram-mib", "16", "--console",
                          "--disk-ro", volume], input=b". /checks\nexit 0\n", capture_output=True, timeout=30)
        except TimeoutExpired as error:
            raise AssertionError((image, error.stdout, error.stderr)) from error
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        lines = result.stdout.splitlines()
        assert [line for line in lines if line in expected] == expected, result
        assert all(b"should-not-" not in line and b"inherited-exit" not in line for line in lines), result

print("trap checks EXIT, quoted listing, subshell dispositions and signal-aware waits in both profiles")
