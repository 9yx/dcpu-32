"""Exercise the installed man catalog through the guest 9P root."""
from io import BytesIO
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
import sys
import tarfile

emulator, image, binaries = sys.argv[1:]
catalog = Path(__file__).resolve().parents[1] / "rootfs/usr/share/man/commands.tsv"
checks = br"""set -e
cd /tmp
PAGER=false man cksum cat >pages
grep -q '^cksum - Print checksums' pages
grep -q '^cat - Copy files' pages
grep -q '^    cksum \[file\.\.\.\]' pages
man -k '^CAT .*STANDARD OUTPUT$' '^tty -' >summary
printf '%s\n' 'cat - Copy files to standard output' 'tty - Print the terminal name for standard input' >expected
cmp summary expected
if man -k '^there-is-no-command$'; then exit 31; fi
if man -k '['; then exit 32; fi
if man missing cksum >partial; then exit 33; fi
grep -q '^cksum -' partial
man -k '^realpath -' '^unlink -' >summary
printf '%s\n' 'realpath - Print a canonical absolute pathname' 'unlink - Remove one directory entry' >expected
cmp summary expected
man realpath unlink >pages
grep -q '^    realpath \[-E|-e\] file$' pages
grep -q '^    unlink file$' pages
PAGER='cat; printf "pager called\n"' man tty
printf 'man passed\n'
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "man.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for folder in ("bin", "usr", "usr/share", "usr/share/man"):
            entry = tarfile.TarInfo(folder)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        files = [(f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
                 for name in ("sh", "man", "cat", "cmp", "false", "grep", "printf")]
        files += [("checks", checks, 0o644),
                  ("usr/share/man/commands.tsv", catalog.read_bytes(), 0o644)]
        for name, data, mode in files:
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), mode
            archive.addfile(entry, BytesIO(data))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit $?\n"))
    result = run([emulator, "run", image, "260000000", "--ram-mib", "32",
                  "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
    assert result.returncode == 0 and b"Halted " in result.stderr, result
    assert b"tty - Print the terminal name for standard input\n" in result.stdout, result
    assert b"pager called\nman passed\n" in result.stdout, result
print("Guest man read the 9P catalog, matched EREs and piped terminal output to PAGER")
