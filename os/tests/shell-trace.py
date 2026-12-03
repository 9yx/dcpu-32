"""Check POSIX verbose input and execution tracing in both guest profiles."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)

verbose_file = br"""# input comment
printf '%s\n' \
 'two words'
cat <<EOF
here text
EOF
"""
toggle_file = b"set -v\necho visible\nset +v\necho quiet\n"
long_input = b"# " + b"comment " * 40 + b"\necho last"
trace_file = br"""A='two words'
printf '<%s>|<%s>|<%s>\n' "$A" "a'b" ""
false
:
set +x
echo quiet
"""
verbose_nested = br"""eval 'echo evaluated'
. /source
echo "$(echo captured)"
"""
trace_nested = br"""for item in one 'two words'; do echo "$item"; done
case 'two words' in 'two words') :;; esac
f() { echo function; }
f
echo "$(echo nested)"
"""
cases = (
    (b"sh -v /verb 2>/tmp/vtrace; cat /tmp/vtrace", b"two words\nhere text\n" + verbose_file),
    (b"sh -n -v /verb 2>/tmp/vtrace; cat /tmp/vtrace", verbose_file),
    (b"sh -v </long-input 2>/tmp/vtrace; cat /tmp/vtrace", b"last\n" + long_input),
    (b"sh /toggle 2>/tmp/vtrace; cat /tmp/vtrace", b"visible\nquiet\necho visible\nset +v\n"),
    (b"sh -o verbose /verbose-nested 2>/tmp/vtrace; cat /tmp/vtrace",
     b"evaluated\nsourced\ncaptured\n"
     b"eval 'echo evaluated'\necho evaluated. /source\necho sourced\necho \"$(echo captured)\"\n"),
    (br"""PS4='trace:$?: ' sh -x /trace 2>/tmp/xtrace; cat /tmp/xtrace""",
     b"<two words>|<a'b>|<>\nquiet\n"
     b"trace:0: A='two words'\n"
     b"trace:0: printf '<%s>|<%s>|<%s>\\n' 'two words' 'a'\\''b' ''\n"
     b"trace:0: false\ntrace:1: :\ntrace:0: set +x\n"),
    (br"""sh -o xtrace -c 'X=value :; echo done' 2>/tmp/xtrace; cat /tmp/xtrace""",
     b"done\n+ X=value\n+ :\n+ echo done\n"),
    (br"""sh -x -c 'echo visible 2>/tmp/external; : 2>/tmp/builtin' 2>/tmp/xtrace; cat /tmp/external /tmp/builtin /tmp/xtrace""",
     b"visible\n+ echo visible\n+ :\n"),
    (br"""sh -x -c 'echo stage | cat' 2>/tmp/xtrace; cat /tmp/xtrace""",
     (b"stage\n+ echo stage\n+ cat\n", b"stage\n+ cat\n+ echo stage\n")),
    (b"sh -x /trace-nested 2>/tmp/xtrace; cat /tmp/xtrace",
     b"one\ntwo words\nfunction\nnested\n"
     b"+ for item in one 'two words'\n+ echo one\n+ echo 'two words'\n+ case 'two words' in\n"
     b"+ :\n+ f\n+ echo function\n+ echo nested\n+ echo nested\n"),
    (br"""PS4='' sh -x -c 'echo prefixless' 2>/tmp/xtrace; cat /tmp/xtrace""", b"prefixless\necho prefixless\n"),
    (br"""sh -vxc 'echo "$-"' 2>/tmp/trace; cat /tmp/trace""", b'vx\necho "$-"+ echo vx\n'),
    (b"sh -n -x /trace 2>/tmp/xtrace; cat /tmp/xtrace", b""),
    (br"""sh -x -c 'echo survive' 2>&-""", b"survive\n"),
    (br"""sh -c 'set -o xtrace; echo on; set +o xtrace; echo off' 2>/tmp/xtrace; cat /tmp/xtrace""",
     b"on\noff\n+ echo on\n+ set +o xtrace\n"),
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "shell-trace.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "cat", "printf", "echo"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        for name, data in (
            ("verb", verbose_file), ("toggle", toggle_file), ("trace", trace_file), ("long-input", long_input),
            ("verbose-nested", verbose_nested), ("trace-nested", trace_nested),
            ("source", b"echo sourced\n"),
        ):
            add(archive, name, data)
        add(archive, "checks", b"".join(command + b"\nprintf 'status:%s\\n' \"$?\"\n"
                                      for command, _ in cases))

    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        opening = b"$ sh /checks\n"
        assert result.stdout.startswith(opening), result.stdout[:200]
        output = result.stdout[len(opening):]
        for command, expected in cases:
            variants = (expected,) if isinstance(expected, bytes) else expected
            for data in variants:
                if output.startswith(data + b"status:0\n"):
                    output = output[len(data) + len(b"status:0\n"):]
                    break
            else:
                raise AssertionError((image, command, expected, output[:240]))
        assert output == b"$ exit\nconsole: stopped\n", output

print(f"POSIX verbose and xtrace passed {len(cases)} cases in each filesystem profile")
