"""Verify process and file identity across both guest filesystem profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
import sys
import tarfile

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)
script = br"""set -e
mkdir /tmp/work
printf 'data\n' >/tmp/work/file
ln /tmp/work/file /tmp/link
mkfifo /tmp/ready /tmp/release
(
    cd /tmp/work
    exec 3<file 4<file
    printf 'ready\n' >/tmp/ready
    read -r message </tmp/release
) &
worker=$!
read -r ready </tmp/ready
test "$ready" = ready
fuser -u /tmp/link >/tmp/pids 2>/tmp/uses
test "$(cat /tmp/pids)" = " $worker"
test "$(cat /tmp/uses)" = "/tmp/link:o(root)"
fuser /tmp/work >/tmp/pids 2>/tmp/uses
test "$(cat /tmp/pids)" = " $worker"
test "$(cat /tmp/uses)" = "/tmp/work:c"
uses=$(fuser -c /tmp 2>/dev/null)
test "$uses" = " $worker"
test -z "$(fuser -f /tmp 2>/dev/null)"
fuser / >/tmp/pids 2>/tmp/uses
test -s /tmp/pids
case $(cat /tmp/uses) in *r*) ;; *) exit 30;; esac
if fuser-nonroot /tmp/link >/tmp/pids 2>/tmp/uses; then exit 31; fi
test ! -s /tmp/pids
test "$(cat /tmp/uses)" = 'fuser: /tmp/link: permission denied'
printf 'release\n' >/tmp/release
wait "$worker"
test -z "$(fuser /tmp/link 2>/dev/null)"
if fuser /tmp/missing /tmp/link >/tmp/pids 2>/tmp/uses; then exit 32; fi
case $(cat /tmp/uses) in */tmp/link:) ;; *) exit 33;; esac
printf 'fuser passed\n'
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "fuser.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for name in ("bin", "etc"):
            entry = tarfile.TarInfo(name)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        files = [(f"bin/{name}", (bins / name).read_bytes(), 0o755, 0)
                 for name in ("sh", "fuser", "cat", "printf", "mkdir", "ln", "mkfifo")]
        files.extend([
            ("bin/fuser-nonroot", (bins / "fuser").read_bytes(), 0o4755, 1001),
            ("etc/passwd", b"root:x:0:0:root:/:/bin/sh\n", 0o644, 0),
            ("checks", script, 0o644, 0),
        ])
        for name, data, mode, uid in files:
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode, entry.uid = len(data), mode, uid
            archive.addfile(entry, BytesIO(data))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit $?\n"))
    for image in direct, ninep:
        result = run([emulator, "run", image, "200000000", "--ram-mib", "32",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == b"$ sh /checks\nfuser passed\n$ exit $?\nconsole: stopped\n", result

print("POSIX fuser passed in both guest profiles")
