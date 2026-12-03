"""Check POSIX sh -e through the guest shell in both filesystem profiles."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)

cases = (
    (b"sh -e -c 'false; echo unreachable'", b"", 1),
    (b"sh -ec 'false; echo unreachable'", b"", 1),
    (b"sh -ce 'false; echo unreachable'", b"", 1),
    (b"sh -e /fail", b"before\n", 1),
    (b"sh -o errexit -c 'false; echo unreachable'", b"", 1),
    (b"sh -c 'set -e; false; echo unreachable'", b"", 1),
    (b"""sh -Ce -c 'echo "$-"; set +e; false; echo "$-"'""", b"Ce\nC\n", 0),
    (b"sh -e -c 'set +o errexit; false; echo disabled'", b"disabled\n", 0),
    (b"sh -e -c 'set +o >/tmp/errexit; set +e; . /tmp/errexit; false; echo unreachable'", b"", 1),
    (b"sh -e -c 'false && echo unreachable; echo left-and'", b"left-and\n", 0),
    (b"sh -e -c 'true || false; echo left-or'", b"left-or\n", 0),
    (b"sh -e -c 'true && false; echo unreachable'", b"", 1),
    (b"sh -e -c 'false || false; echo unreachable'", b"", 1),
    (b"sh -e -c 'if false; then echo unreachable; elif true; then echo branch; fi'", b"branch\n", 0),
    (b"sh -e -c 'if { false; true; }; then echo tested-group; fi'", b"tested-group\n", 0),
    (b"sh -e -c 'while false; do echo unreachable; done; until true; do echo unreachable; done; echo loops'",
     b"loops\n", 0),
    (b"sh -e -c '{ false && true; }; echo inline-group'", b"inline-group\n", 0),
    (b"sh -e -c '(false && true); echo unreachable'", b"", 1),
    (b"sh -e -c '{ ! true; }; echo negated-group'", b"negated-group\n", 0),
    (b"sh -e -c 'for x in one; do false && true; done; echo for-body'", b"for-body\n", 0),
    (b"sh -e -c 'n=0; while [ \"$n\" = 0 ]; do n=1; false && true; done; echo loop-body'",
     b"loop-body\n", 0),
    (b"sh -e -c 'case x in x) false && true;; esac; echo case-body'", b"case-body\n", 0),
    (b"sh -e -c 'f() { false && true; }; f; echo unreachable'", b"", 1),
    (b"sh -e -c 'f() { false; echo nested; }; if f; then echo tested-function; fi'",
     b"nested\ntested-function\n", 0),
    (b"sh -e -c '(false; echo unreachable) | cat; echo pipeline'", b"pipeline\n", 0),
    (b"sh -e -o pipefail -c 'false | true; echo unreachable'", b"", 1),
    (b"sh -e -o pipefail -c '! (false; echo negated-stage) | cat; echo negated-pipeline'",
     b"negated-stage\nnegated-pipeline\n", 0),
    (b"""sh -e -c 'printf "<%s>\n" "$(false; echo unreachable)"; echo substitution'""",
     b"<>\nsubstitution\n", 0),
    (b"""sh -e -c 'a=$(false; echo unreachable); echo "$a"'""", b"", 1),
    (b"""sh -e -c 'if a=$(false; echo inner); then echo "tested-substitution:$a"; fi'""",
     b"tested-substitution:inner\n", 0),
    (b"""sh -e -c '! a=$(false; echo inner); echo "negated-substitution:$a"'""",
     b"negated-substitution:inner\n", 0),
    (b"sh -e -c 'eval \"false && true\"; echo unreachable'", b"", 1),
    (b"sh -e -c '. /fail; echo unreachable'", b"before\n", 1),
    (b"""sh -e -c 'trap "echo exit:\\$?" EXIT; false; echo unreachable'""", b"exit:1\n", 1),
    (b"""sh -e -c 'trap "exit 17" EXIT; false; echo unreachable'""", b"", 17),
    (b"""sh -e -c 'false & wait "$!" || echo background-failed; echo parent'""",
     b"background-failed\nparent\n", 0),
    (b"""sh -e -c 'false & wait "$!"; echo unreachable'""", b"", 1),
    (b"sh -e -c 'echo unreachable >/missing/child; echo unreachable'",
     b"sh: /missing/child: cannot open output\n", 1),
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "errexit.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "cat", "printf", "echo"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        add(archive, "fail", b"echo before\nfalse\necho unreachable\n")
        add(archive, "checks", b"".join(command + b"\nprintf 'status:%s\\n' \"$?\"\n"
                                      for command, _, _ in cases))

    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events],
            capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        opening = b"$ sh /checks\n"
        assert result.stdout.startswith(opening), result.stdout[:200]
        output = result.stdout[len(opening):]
        for command, data, status in cases:
            expected = data + f"status:{status}\n".encode()
            assert output.startswith(expected), (image, command, expected, output[:240])
            output = output[len(expected):]
        assert output == b"$ exit\nconsole: stopped\n", output

print(f"POSIX errexit passed {len(cases)} cases in each filesystem profile")
