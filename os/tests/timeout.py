"""Verify POSIX timeout using live guest timers and process groups."""
from io import BytesIO
from pathlib import Path
from subprocess import TimeoutExpired, run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, binary_dir, *images = sys.argv[1:]
bins = Path(binary_dir)

checks = br"""MODE=kept PATH=/tools /bin/timeout 8s timed 'two words'
printf 'exit=%s\n' "$?"
timeout 0 sh -c 'exit 19'
printf 'disabled=%s\n' "$?"
timeout .15s sleep 4
printf 'deadline=%s\n' "$?"
timeout -s kill .003m sleep 4
printf 'direct-kill=%s\n' "$?"
programs-probe --timeout-wait-status
printf 'wait-status=%s\n' "$?"
timeout -f -k .15s .7s programs-probe --timeout-target /tmp/timed-grace-ready
printf 'escalation=%s\n' "$?"
test -f /tmp/timed-grace-ready
printf 'escalation-ready=%s\n' "$?"
timeout -k .15s -s stop .3s sleep 4
printf 'stop-escalation=%s\n' "$?"
timeout 0 /missing
printf 'missing=%s\n' "$?"
timeout 0 /blocked
printf 'blocked=%s\n' "$?"
timeout 1.2.3 sh
printf 'invalid=%s\n' "$?"
timeout 0 sh /tree group &
monitor=$!
while [ ! -f /tmp/group-ready ]; do sleep .05; done
kill -TERM "$monitor"
wait "$monitor"
printf 'group-status=%s\n' "$?"
while [ ! -f /tmp/group-result ]; do sleep .05; done
cat /tmp/group-result
timeout -f 0 sh /tree foreground &
monitor=$!
while [ ! -f /tmp/foreground-ready ]; do sleep .05; done
kill -TERM "$monitor"
wait "$monitor"
printf 'foreground-status=%s\n' "$?"
: > /tmp/foreground-release
while [ ! -f /tmp/foreground-result ]; do sleep .05; done
cat /tmp/foreground-result
timeout -f 0 programs-probe --timeout-target /tmp/chld-ready /tmp/chld-release /tmp/chld-result CHLD &
monitor=$!
while [ ! -f /tmp/chld-ready ]; do sleep .05; done
kill -CHLD "$monitor"
sleep .3
: > /tmp/chld-release
wait "$monitor"
printf 'unselected-chld=%s\n' "$(cat /tmp/chld-result)"
timeout -f -s chld -k .8s .8s programs-probe --timeout-target /tmp/selected-ready /tmp/selected-release /tmp/selected-result CHLD
printf 'selected-chld=%s:%s\n' "$?" "$(cat /tmp/selected-result)"
timeout -k .15s 0 programs-probe --timeout-target /tmp/grace-ready &
monitor=$!
while [ ! -f /tmp/grace-ready ]; do sleep .05; done
kill -TERM "$monitor"
wait "$monitor"
printf 'external-grace=%s\n' "$?"
printf 'checks-complete\n'
"""

tree = br"""programs-probe --timeout-target "/tmp/$1-ready" "/tmp/$1-release" "/tmp/$1-result" &
wait
"""

expected = [
    b"exit=37", b"disabled=19", b"deadline=124", b"direct-kill=124", b"wait-status=0",
    b"escalation=124", b"escalation-ready=0", b"stop-escalation=124", b"missing=127", b"blocked=126", b"invalid=125",
    b"group-status=143", b"signal", b"foreground-status=143", b"survived",
    b"unselected-chld=survived", b"selected-chld=124:signal", b"external-grace=137", b"checks-complete",
]

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "timeout.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for name in ("bin", "tools"):
            entry = tarfile.TarInfo(name)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        for name in ("sh", "timeout", "sleep", "printf", "cat", "echo", "programs-probe"):
            binary = bins / name
            entry = archive.gettarinfo(binary, arcname=f"bin/{name}")
            entry.mode = 0o755
            with binary.open("rb") as program:
                archive.addfile(entry, program)
        for name, script, mode in (
            ("checks", checks, 0o644), ("tree", tree, 0o644), ("blocked", b"exit 0\n", 0o644),
            ("tools/timed", b'test "$MODE:$1" = "kept:two words" && exit 37\nexit 99\n', 0o755),
        ):
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(script), mode
            archive.addfile(entry, BytesIO(script))

    for image in images:
        try:
            result = run([emulator, "run", image, "350000000", "--ram-mib", "32", "--console",
                          "--disk-ro", volume], input=b". /checks\nexit 0\n", capture_output=True, timeout=30)
        except TimeoutExpired as error:
            raise AssertionError((image, error.stdout, error.stderr)) from error
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        lines = result.stdout.splitlines()
        assert [line for line in lines if line in expected] == expected, (image, result)

print("timeout checks monotonic deadlines, escalation, signal wait status, and group forwarding in both profiles")
