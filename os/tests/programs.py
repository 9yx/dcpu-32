"""Exercise the native shell and utilities on a real DCPU-32 file service."""
import argparse
import hashlib
import io
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
from time import perf_counter


def disk(path, programs, files):
    with tarfile.open(path, "w", format=tarfile.USTAR_FORMAT) as archive:
        for directory in ("bin", "tools"):
            entry = tarfile.TarInfo(directory)
            entry.type = tarfile.DIRTYPE
            archive.addfile(entry)
        for name, data in programs.items():
            add_file(archive, name, data, 0o755)
        for name, data in files.items():
            add_file(archive, name, data, 0o644)


def add_file(archive, name, data, mode):
    entry = tarfile.TarInfo(name)
    entry.mode = mode
    entry.size = len(data)
    archive.addfile(entry, io.BytesIO(data))


def run(image, volume, limit, *flags):
    return subprocess.run(
        [args.emulator, "run", image, str(limit), "--ram-mib", "16", "--disk-ro", volume, *flags],
        capture_output=True,
    )


def expect(result, stdout):
    assert result.returncode == 0, result
    assert result.stdout == stdout + b"console: stopped\n", result
    assert b"Halted " in result.stderr, result


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("emulator")
parser.add_argument("image")
parser.add_argument("bins", type=Path)
parser.add_argument("--shell-image")
parser.add_argument("--large", action="store_true")
args = parser.parse_args()
programs = {
    f"bin/{name}": (args.bins / name).read_bytes() for name in ("sh", "cat", "wc")
}
programs["tools/count"] = programs["bin/wc"]

with tempfile.TemporaryDirectory() as directory:
    temp = Path(directory)
    volume = temp / "test.ustar"
    if args.large:
        payload = b"abcdefg\n" * 1_048_576
        disk(volume, programs, {"data": payload, "script": b"wc -l /data\n"})
        digest = hashlib.sha256(volume.read_bytes()).hexdigest()
        before = perf_counter()
        result = run(args.image, volume, 4_000_000_000)
        duration = perf_counter() - before
        expect(result, b"1048576 /data\nshell status 0\n")
        print(f"wc -l: 1048576 LF from {len(payload)} bytes; guest exit 0")
        print("wc and dcpu32-user 0.1.0; static no_std Rust; file buffer 4096 bytes; disk sector 512 bytes")
        print(f"ustar sha256 {digest}")
        print(f"wc ELF sha256 {hashlib.sha256(programs['bin/wc']).hexdigest()}")
        print(f"RAM image sha256 {hashlib.sha256(Path(args.image).read_bytes()).hexdigest()}")
        print(re.search(rb"Halted steps=\d+ retired=\d+", result.stderr)[0].decode())
        print(f"whole emulator run: {duration:.3f} s, {8 / duration:.3f} MiB/s")
    else:
        programs["tools/check-cwd"] = (args.bins / "programs-probe").read_bytes()
        files = {"sample": b"one two\nlast", "empty": b"", "data file": b"abcdefg\n" * 1600,
                 "tools/note": b"hello"}
        cases = [
            ("script", b"""
# The stream exceeds the pipe capacity and traverses two pipes.
cat "data file" | cat | wc -l
count -lw < 'sample'
wc -l /sample /empty
wc -m < /sample
exit $?
""", b"1600\n1 3\n1 /sample\n0 /empty\n1 total\n12\nshell status 0\n"),
            ("command", b"cat /sample|/bin/wc -l\n:|missing\nexit $?",
             b"1\nsh: missing: not found\nshell status 127\n"),
            ("script", b"missing | :\nexit $?\n",
             b"sh: missing: not found\nshell status 0\n"),
            ("script", b"cat 'data file' | :\nexit $?\n",
             b"cat: cannot write stdout\nshell status 0\n"),
            ("command", b"/sample\nexit $?", b"sh: /sample: cannot execute\nshell status 126\n"),
            ("command", b"cat | | wc\nwc -l /sample",
             b"sh: syntax error\nshell status 2\n"),
            ("script", b"""
pwd
cd tools
pwd -P
./count -c note
check-cwd --cwd-environment
cd missing/..
pwd
cd / | :
pwd | /bin/wc -l
pwd
cd -
pwd
cd
pwd
cd ../..
pwd
exit $?
""", b"/\n/tools\n/tools\n5 note\nPWD=/tools\nOLDPWD=/\n"
     b"cd: missing/..: cannot change directory\n/tools\n1\n/tools\n"
     b"/\n/\n/tools\n/\nshell status 0\n"),
        ]
        for entry, command, expected in cases:
            disk(volume, programs, files | {entry: command})
            for cache in ([], ["--no-cache"]):
                expect(run(args.image, volume, 45_000_000, *cache), expected)
        if args.shell_image:
            disk(volume, programs, files)
            events = temp / "uart.events"
            events.write_text("".join(f"0 rx {byte}\n" for byte in b"wc -l /sample\nexit\n"))
            expect(run(args.shell_image, volume, 4_000_000, "--events", events),
                   b"$ wc -l /sample\n1 /sample\n$ exit\n")
        print("native sh, cat and wc passed with PATH, cwd, quotes, redirection, pipelines and exit status")
