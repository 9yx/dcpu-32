"""Check shell nounset in normal commands, nested processes and interactive input."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)

missing = b"sh: U_MISSING: parameter is unset\n"
cases = (
    (br"""sh -u -c 'echo "$U_MISSING"; echo unreachable'""", missing, 2),
    (br"""sh -uc ': "${U_MISSING}"'""", missing, 2),
    (br"""sh -o nounset -c ': "$U_MISSING"'""", missing, 2),
    (br"""sh -c 'set -u; : "$U_MISSING"'""", missing, 2),
    (br"""sh -u -c 'set +u; printf "<%s>\n" "$U_MISSING"'""", b"<>\n", 0),
    (br"""sh -u -c 'set +o nounset; printf "<%s>\n" "$U_MISSING"'""", b"<>\n", 0),
    (b"sh -u -n /fail", b"", 0),
    (br"""sh -u -c 'set +o >/tmp/nounset; set +u; . /tmp/nounset; : "$U_MISSING"'""", missing, 2),
    (br"""sh -eu -c 'echo "$-"; set +u; echo "$-"'""", b"eu\ne\n", 0),
    (br"""sh -u -c 'U_EMPTY=; printf "<%s> <%s> <%s>\n" "$U_EMPTY" "${U_MISSING:-default}" "${U_MISSING+skip}"'""",
     b"<> <default> <>\n", 0),
    (br"""sh -u -c 'printf "%s %s\n" "${U_MISSING:=set}" "$U_MISSING"'""", b"set set\n", 0),
    (br"""sh -u -c 'printf "%s\n" "${U_MISSING:-$U_OTHER}"'""", b"sh: U_OTHER: parameter is unset\n", 2),
    (br"""sh -u -c ': "${U_MISSING:?custom message}"'""", b"sh: U_MISSING: custom message\n", 2),
    (br"""sh -u -c 'printf "%s\n" "${#U_MISSING}"'""", missing, 2),
    (br"""sh -u -c ': "${U_MISSING#$(echo unwanted >&2)}"'""", missing, 2),
    (br"""sh -u -c 'U_EMPTY=; printf "<%s>\n" "${U_EMPTY#*}"'""", b"<>\n", 0),
    (br"""sh -u -c ': "$1"'""", b"sh: 1: parameter is unset\n", 2),
    (br"""sh -u -c ': "${20}"'""", b"sh: 20: parameter is unset\n", 2),
    (br"""sh -u -c ': "$!"'""", b"sh: !: parameter is unset\n", 2),
    (br"""sh -u -c 'printf "<%s>\n" "$*"; f() { echo "$#"; }; f "$@"'""", b"<>\n0\n", 0),
    (br"""sh -u -c 'printf "<%s>\n" "$1"' name ''""", b"<>\n", 0),
    (br"""sh -u -c 'echo "$((U_MISSING + 1))"'""", missing, 2),
    (br"""sh -u -c 'echo "$((0 && U_MISSING)):$((N=2)):$((N+1))"'""", b"0:2:3\n", 0),
    (br"""sh -u -c 'echo "$((0 && $U_MISSING))"'""", missing, 2),
    (br"""sh -u -c 'echo "$((U_MISSING += 1))"'""", missing, 2),
    (br"""sh -u -c 'if echo "$U_MISSING"; then echo yes; else echo no; fi'""", missing, 2),
    (br"""sh -u -c ': "$U_MISSING" | cat; echo parent'""", missing + b"parent\n", 0),
    (br"""sh -u -c 'echo "$(echo "$U_MISSING")"; echo parent'""", missing + b"\nparent\n", 0),
    (br"""sh -eu -c 'x=$(echo "$U_MISSING"); echo unreachable'""", missing, 2),
    (br"""sh -u -c 'echo unreachable >"$U_MISSING"; echo unreachable'""", missing, 2),
    (b"sh -u /here", missing + b"child-expansion:2\n", 0),
    (b"sh -u /here-builtin", missing, 2),
    (b"sh -u /literal", b"$U_MISSING\n", 0),
    (b"sh -u -c '. /fail; echo unreachable'", b"before\n" + missing, 2),
    (br"""sh -u -c 'trap "echo exit:\$?" EXIT; : "$U_MISSING"'""", missing + b"exit:2\n", 2),
    (br"""sh --wordexp 2 '"$U_MISSING"'""", b"", 2),
    (br"""sh --wordexp 2 '"$((U_MISSING + 1))"'""", b"", 2),
    (br"""sh --wordexp 2 '"${U_MISSING:-fallback}"'""", b"fallback\0", 0),
    (br"""sh --wordexp 0 '"$(exec /bin/printf "%4097s" x)"'""", b"", 4),
)

interactive = (
    b"set -u\n"
    b'echo "$U_MISSING"; echo unreachable\n'
    b'printf "interactive:%s\\n" "$?"\n'
    b"set +u\n"
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


def main():
    with TemporaryDirectory() as directory:
        volume = Path(directory) / "nounset.ustar"
        events = Path(directory) / "uart.events"
        with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
            entry = tarfile.TarInfo("bin")
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
            for name in ("sh", "cat", "printf", "echo"):
                add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
            add(archive, "fail", b'echo before\n: "$U_MISSING"\necho unreachable\n')
            add(archive, "here", b'cat <<EOF\n$U_MISSING\nEOF\necho "child-expansion:$?"\n')
            add(archive, "here-builtin", b": <<EOF\n$U_MISSING\nEOF\necho unreachable\n")
            add(archive, "literal", b"cat <<'EOF'\n$U_MISSING\nEOF\n")
            add(archive, "checks", b"".join(command + b"\nprintf 'status:%s\\n' \"$?\"\n"
                                          for command, _, _ in cases))

        inputs = b"sh /checks\n" + interactive + b"exit\n"
        events.write_text("".join(f"0 rx {byte}\n" for byte in inputs))
        for image in direct, ninep:
            result = subprocess.run(
                [emulator, "run", image, "600000000", "--ram-mib", "32",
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
            assert output == (
                b'$ set -u\n$ echo "$U_MISSING"; echo unreachable\n' + missing
                + b'$ printf "interactive:%s\\n" "$?"\ninteractive:2\n'
                + b"$ set +u\n$ exit\nconsole: stopped\n"
            ), output

    print(f"POSIX nounset passed {len(cases)} cases and interactive recovery in each profile")


if __name__ == "__main__":
    main()
