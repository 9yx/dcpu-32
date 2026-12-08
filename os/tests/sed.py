"""Exercise the POSIX stream editor in both DCPU-32 filesystem profiles."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
invalid = b"sed: invalid editing script\n"
cases = (
    (br"""sed 's/^\([[:alpha:]]*\) \([0-9][0-9]*\)$/\2:\1/' /words""", b"42:alpha\n8:beta\n", 0),
    (br"""sed -E 's/^([[:alpha:]]+) ([0-9]+)$/\2:\1/' /words""", b"42:alpha\n8:beta\n", 0),
    (br"""printf 'a a a\n' | sed 's/a/x/2'""", b"a x a\n", 0),
    (br"""printf 'aaa\nb\n' | sed 's/a*/X/g'""", b"X\nXbX\n", 0),
    (br"""printf 'a\n\n' | sed 's/^/X/g'""", b"Xa\nX\n", 0),
    (br"""printf 'NOTE\nnote\n' | sed -n 's/note/[&]/ip'""", b"[NOTE]\n[note]\n", 0),
    (br"""printf 'a%%b\n' | sed 's%[%]%\&%g'""", b"a&b\n", 0),
    (br"""printf 'x/y\n' | sed 's/x\/y/\/&/'""", b"/x/y\n", 0),
    (br"""printf 'a(b\nxx\n' | sed 's(a\(b(X('""", b"X\nxx\n", 0),
    (br"""printf 'a)b\nxx\n' | sed -n '\)a\)b)p'""", b"a)b\n", 0),
    (br"""printf 'a{b\nxx\n' | sed 's{a\{b{X{'""", b"X\nxx\n", 0),
    (br"""printf 'a(b\nxx\n' | sed -E 's(a\(b(X('""", b"X\nxx\n", 0),
    (br"""sed '/^alpha/s//A/' /words""", b"A 42\nbeta 8\n", 0),
    (br"""sed -n '/^start$/,/^end$/p' /range""", b"start\nmiddle\nend\nstart\nend\n", 0),
    (br"""sed -n '3,2p' /range""", b"middle\n", 0),
    (br"""sed -n -e '3p' -e '$p' /one /empty /two""", b"three\nfour\n", 0),
    (br"""sed -n '/alpha/{s/ /:/;p;}' /words""", b"alpha:42\n", 0),
    (br"""sed -e 's/alpha/A/' -f /edit -e 's/42/forty-two/' /words""", b"Z forty-two\nbeta 8\n", 0),
    (br"""sed -f /quiet /words""", b"beta 8\n", 0),
    (br"""sed -f /branch /words""", b"matched 42\nother beta 8\n", 0),
    (br"""sed -f /loop /words""", b"lph 42\nbet 8\n", 0),
    (br"""sed '1!G;h;$!d' /one /two""", b"four\nthree\ntwo\none\n", 0),
    (br"""sed -n '1h;2{x;G;p;g;p;}' /one""", b"one\ntwo\ntwo\n", 0),
    (br"""sed -n 'H;${g;s/^\n//;p;}' /one""", b"one\ntwo\n", 0),
    (br"""sed -n '$!N;P;D' /one /two""", b"one\ntwo\nthree\nfour\n", 0),
    (br"""sed 'n;s/./X/g' /one""", b"one\nXXX\n", 0),
    (br"""printf 'single\n' | sed 'N;p'""", b"", 0),
    (br"""sed '2q' /one /two""", b"one\ntwo\n", 0),
    (br"""sed '1q' /one /missing""", b"one\n", 0),
    (br"""(sed -n '1q'; cat) </one""", b"two\n", 0),
    (br"""(sed -n '$p;1q'; cat) </lookahead""", b"x" * 4100 + b"\nlast\n", 0),
    (br"""(sed -n '$p;2q'; cat) </range""", b"middle\nend\nstart\nend\noutside\n", 0),
    (br"""(sed -n '$p;1q' /single -; cat) </two""", b"three\nfour\n", 0),
    (br"""cat /one | sed '1q'""", b"one\n", 0),
    (br"""printf 'abcd\n' | sed 'y/abc/XYZ/'""", b"XYZd\n", 0),
    (br"""printf 'a\011\007\134\n' | sed -n 'l'""", b"a\\t\\a\\\\$\n", 0),
    (br"""sed -n '2=' /one /two""", b"2\n", 0),
    (br"""sed -f /text /range""", b"outside\nheader\nstart\nfooter\nchanged\nstart\nend\noutside\n", 0),
    (br"""sed -e '1a\' -e more /one""", b"one\nmore\ntwo\n", 0),
    (br"""sed -f /read-write /one && cat /tmp/sed-writes""", b"one\ninserted\nTWO\none\nTWO\n", 0),
    (br"""sed -e '1r /does-not-exist' /one""", b"one\ntwo\n", 0),
    (br"""sed 'w /tmp/sed-empty' /empty && test -f /tmp/sed-empty && test ! -s /tmp/sed-empty""", b"", 0),
    (br"""sed 's/{/b/' /empty""", b"", 0),
    (br"""sed 's/[x/y/' /one""", invalid, 1),
    (br"""sed -e 'b missing' /one""", invalid, 1),
    (r"""printf 'Ж🙂\nxy\n' | LC_ALL=C.UTF-8 sed -n 's/^\([[:alpha:]]\)\(.\)$/\2:\1/p'""".encode(),
     "🙂:Ж\ny:x\n".encode(), 0),
    (r"""printf 'é🙂\n' | LC_ALL=C.UTF-8 sed -E 's/(.)/[\1]/g'""".encode(), "[é][🙂]\n".encode(), 0),
    (r"""printf 'é🙂\n' | LC_ALL=C.UTF-8 sed 's/x*/-/g'""".encode(), "-é-🙂-\n".encode(), 0),
    (r"""printf 'Ж\nж\n' | LC_ALL=C.UTF-8 sed -n '/^ж$/p;s/ж/X/ip'""".encode(), "X\nж\nX\n".encode(), 0),
    (br'''printf '\300\n' | LC_ALL=ru_RU.CP1251 sed "s/$(printf '\340')/X/i"''', b"X\n", 0),
    (r"""printf 'é\n' | LC_ALL=C LC_CTYPE=C.UTF-8 sed 's/./X/g'""".encode(), b"XX\n", 0),
    (b"localedef -i /collation -f UTF-8 /tmp/sed-locale >/dev/null && "
     br"""printf 'ch\nc\n' | LOCPATH=/tmp LC_COLLATE=sed-locale sed 's/^[[.ch.]]$/X/'""",
     b"X\nc\n", 0),
    (r"""printf 'é🙂a!\n' | LC_ALL=C.UTF-8 sed 'y/é🙂a/🙂éB/'""".encode(), "🙂éB!\n".encode(), 0),
    (r"""printf 'ééx\n' | LC_ALL=C.UTF-8 sed 'y/é/Z/'""".encode(), b"ZZx\n", 0),
    (r"""printf 'a\nb\n' | LC_ALL=C.UTF-8 sed 'N;y/\n/é/'""".encode(), "aéb\n".encode(), 0),
    (r"""printf 'a§n\n' | LC_ALL=C.UTF-8 sed 'y§a\§n§XYz§'""".encode(), b"XYz\n", 0),
    (r"""LC_ALL=C.UTF-8 sed 'y/é/xy/' /empty""".encode(), invalid, 1),
    (r"""printf 'é¿x\néx\n' | LC_ALL=C.UTF-8 sed 's¿é\¿x¿Y\¿¿'""".encode(), "Y¿\néx\n".encode(), 0),
    (r"""printf 'a🙂b\nax\n' | LC_ALL=C.UTF-8 sed -n '\🙂[🙂]🙂p'""".encode(), "a🙂b\n".encode(), 0),
    (br'''printf '\300\301\n' | LC_ALL=ru_RU.CP1251 sed "y/$(printf '\300\301')/XY/"''', b"XY\n", 0),
    (r"""printf 'é🙂\n' | LC_ALL=C.UTF-8 sed -n l""".encode(), "é🙂$\n".encode(), 0),
    (br"""printf '\300\n' | LC_ALL=ru_RU.CP1251 sed -n l""", b"\xc0$\n", 0),
    (r"""printf 'é\n' | LC_ALL=C LC_CTYPE=C.UTF-8 sed -n l""".encode(), b"\\303\\251$\n", 0),
    (br"""printf 'x\302\205\377\n' | LC_ALL=C.UTF-8 sed -n l""", b"x\\302\\205\\377$\n", 0),
    (br"""printf 'a\nb\n' | LC_ALL=C.UTF-8 sed -n 'N;l'""", b"a\\012b$\n", 0),
    (br"""printf 'x$\n' | sed -n l""", b"x$$\n", 0),
    (f"printf '{'界' * 35}\\n' | LC_ALL=C.UTF-8 sed -n l".encode(),
     ("界" * 34 + "\\\n界$\n").encode(), 0),
)

files = {
    "words": b"alpha 42\nbeta 8\n",
    "range": b"outside\nstart\nmiddle\nend\nstart\nend\noutside\n",
    "one": b"one\ntwo\n",
    "two": b"three\nfour\n",
    "single": b"single\n",
    "lookahead": b"first\n" + b"x" * 4100 + b"\nlast\n",
    "empty": b"",
    "edit": b"s/A/Z/\n",
    "quiet": b"#n\n2p\n",
    "branch": b"s/^alpha/matched/\nt end\ns/^/other /\n:end\n",
    "loop": b":again\ns/a//\nt again\n",
    "text": b"2i\\\nheader\n2a\\\nfooter\n3,4c\\\nchanged\n",
    "read-write": b"1r /insert\n1w /tmp/sed-writes\n2s/two/TWO/w /tmp/sed-writes\n",
    "insert": b"inserted\n",
    "collation": b'LC_COLLATE\ncollating-element <ch> from "ch"\n'
                 b'order_start\n<c>\n<h>\n<ch>\nUNDEFINED\norder_end\nEND LC_COLLATE\n',
}


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "sed.ustar"
    events = Path(directory) / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("sh", "sed", "printf", "cat", "localedef"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name, data in files.items():
            add(archive, name, data)
        add(archive, "checks", b"".join(
            command + b"\nprintf 'status:%s\\n' \"$?\"\n" for command, _, _ in cases
        ))

    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "1000000000", "--ram-mib", "32",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=30,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout[-300:])
        opening = b"$ sh /checks\n"
        assert result.stdout.startswith(opening), result.stdout[:100]
        output = result.stdout[len(opening):]
        for command, data, status in cases:
            expected = data + f"status:{status}\n".encode()
            assert output.startswith(expected), (image, command, expected, output[:240])
            output = output[len(expected):]
        assert output == b"$ exit\nconsole: stopped\n", output

print(f"POSIX sed passed {len(cases)} guest cases in each filesystem profile")
