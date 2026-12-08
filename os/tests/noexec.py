"""Check syntax-only shell mode against the direct and 9P guest profiles."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
syntax_error = b"sh: syntax error: unexpected end of input\n"
cases = (
    (br"""sh -nc 'echo skipped >/tmp/noexec-write; echo "$(echo skipped >/tmp/noexec-expand)"'""", b"", 0),
    (br"""sh -c '! set -n; echo skipped'""", b"", 1),
    (b"sh -o noexec /valid", b"", 0),
    (b"sh -n -s </invalid", syntax_error, 2),
    (b"sh -o noexec +n /valid", b"from here document\n", 0),
    (br"""sh -c 'echo before; set -en; echo skipped'""", b"before\n", 0),
    (br"""sh -c ': && set -o noexec && echo skipped || echo skipped; echo skipped'""", b"", 0),
    (br"""sh -c 'set -n +o noexec; echo resumed'""", b"resumed\n", 0),
    (br"""sh -c 'set +o' | grep -x 'set +o noexec'""", b"set +o noexec\n", 0),
    (b"sh /late-error", b"before\n" + syntax_error, 2),
    (br"""sh -c 'f() { echo function; set -n; echo skipped; }; f; echo skipped'""", b"function\n", 0),
    (br"""sh -c 'while :; do set -n; echo skipped; done; echo skipped'""", b"", 0),
    (br"""sh -c '. /source; echo skipped'""", b"sourced\n", 0),
    (br"""sh -c '. /late-error; echo skipped'""", b"before\n" + syntax_error, 2),
    (br"""sh -c 'eval "echo evaluated; set -n; echo skipped"; echo skipped'""", b"evaluated\n", 0),
    (br"""sh -c '(set -n; echo skipped); echo parent; echo "$(echo child; set -n; echo skipped)"'""",
     b"parent\nchild\n", 0),
    (br"""sh -c 'set -n | cat; echo parent'""", b"parent\n", 0),
    (br"""sh -c 'trap "echo skipped" EXIT; set -n; echo skipped'""", b"", 0),
    (b"test ! -e /tmp/noexec-write && test ! -e /tmp/noexec-expand", b"", 0),
)
interactive = b"set -n; echo interactive\n"


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "noexec.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "cat", "printf", "echo", "grep"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        add(archive, "valid", b"cat <<EOF\nfrom here document\nEOF\n")
        add(archive, "invalid", b"if :; then\n")
        add(archive, "late-error", b"echo before\nset -n; echo skipped\nif :; then\n")
        add(archive, "source", b"echo sourced\nset -n; echo skipped\necho skipped\n")
        add(archive, "checks", b"".join(command + b"\nprintf 'status:%s\\n' \"$?\"\n"
                                      for command, _, _ in cases))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\n" + interactive + b"exit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (
            image, result.returncode, result.stdout[-240:], result.stderr
        )
        opening = b"$ sh /checks\n"
        assert result.stdout.startswith(opening), result.stdout[:200]
        output = result.stdout[len(opening):]
        for command, data, status in cases:
            expected = data + f"status:{status}\n".encode()
            assert output.startswith(expected), (image, command, expected, output[:240])
            output = output[len(expected):]
        assert output == b"$ " + interactive + b"interactive\n$ exit\nconsole: stopped\n", output

print(f"POSIX noexec passed {len(cases)} cases and interactive handling in each profile")
