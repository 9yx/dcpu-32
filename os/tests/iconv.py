"""Exercise the installed iconv utility using files and shell pipelines."""
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


emulator, bins, *images = sys.argv[1:]
bins = Path(bins)
legacy_encodings = (
    (b"CP1251", "cp1251"),
    (b"CSKOI8R", "koi8-r"),
    (b"IBM866", "cp866"),
    (b"ISO-IR-144", "iso8859-5"),
    (b"CP1252", "cp1252"),
    (b"LATIN-9", "iso8859-15"),
)

checks = (
    (b"iconv -l", b"UTF-8\nUTF8\nISO-8859-1\nISO8859-1\nLATIN1\nASCII\nUS-ASCII\n"
     b"UTF-16LE\nUTF16LE\nUTF-16BE\nUTF16BE\nUTF-32LE\nUTF32LE\nUTF-32BE\nUTF32BE\n"
     b"WINDOWS-1251\nCP1251\nKOI8-R\nKOI8R\nCSKOI8R\n"
     b"CP866\nIBM866\n866\nCSIBM866\nISO-8859-5\nISO8859-5\n"
     b"CYRILLIC\nISO-IR-144\nCSISOLATINCYRILLIC\nWINDOWS-1252\nCP1252\nCSWINDOWS1252\n"
     b"ISO-8859-15\nISO8859-15\nISO_8859-15\nLATIN-9\nLATIN9\nCSISO885915\nUTF-16\nUTF16\nUTF-32\nUTF32\n"),
    (b"iconv -tUTF-8 /latin1 >/tmp/out && cmp -s /tmp/out /utf8 && echo expanded", b"expanded\n"),
    (b"iconv -futf8 /boundary >/tmp/out && cmp -s /tmp/out /decoded && echo boundary", b"boundary\n"),
    (b"cat /latin1 | iconv -t UTF-8 >/tmp/out && cmp -s /tmp/out /utf8 && echo pipe", b"pipe\n"),
    (b"LANG=C.UTF-8 LC_CTYPE= LC_ALL= iconv -t ISO-8859-1 /utf8 >/tmp/out && "
     b"cmp -s /tmp/out /latin1 && echo default-source", b"default-source\n"),
    (b"LC_CTYPE=ru_RU.CP1251 iconv -t UTF-8 /cp1251 >/tmp/out && "
     b"cmp -s /tmp/out /cp1251-utf8 && echo cp1251-locale", b"cp1251-locale\n"),
    (b"LANG=C.UTF-8 LC_CTYPE=C LC_ALL=C.UTF-8 iconv -f ISO-8859-1 /latin1 >/tmp/out && "
     b"cmp -s /tmp/out /utf8 && echo default-target", b"default-target\n"),
    (b"LANG=C.UTF-8 LC_CTYPE=C LC_ALL= iconv -t UTF-8 /latin1 >/tmp/out && "
     b"cmp -s /tmp/out /utf8 && echo category-override", b"category-override\n"),
    (b"LC_CTYPE=unsupported iconv -t UTF-8 /latin1; echo status=$?",
     b"iconv: unsupported: unsupported locale\nstatus=1\n"),
    (b"LC_CTYPE=unsupported iconv -f ASCII -t UTF-8 /first", b"first\n"),
    (b"iconv -f ASCII -t UTF-8 /first - /last </middle", b"first\nmiddle\nlast\n"),
    (b"iconv -f UTF-8 -t ASCII /malformed; echo status=$?",
     b"A?B?C?iconv: /malformed: invalid or unrepresentable characters\nstatus=1\n"),
    (b"iconv -cs -f UTF-8 -t ASCII /malformed; echo status=$?", b"ABCstatus=1\n"),
    (b"iconv -s -f UTF-8 -t UTF-8 /truncated /continuation; echo status=$?", b"x??ystatus=1\n"),
    (b"iconv -f UTF-16LE -t UTF-16BE /utf16le >/tmp/out && cmp -s /tmp/out /utf16be && echo endian",
     b"endian\n"),
    (b"iconv -f UTF-16BE -t UTF-8 /utf16be >/tmp/out && cmp -s /tmp/out /utf16-text && echo surrogate",
     b"surrogate\n"),
    (b"iconv -f utf32le -t UTF-32BE /utf32le >/tmp/out && cmp -s /tmp/out /utf32be && echo utf32-endian",
     b"utf32-endian\n"),
    (b"iconv -f UTF-32BE -t UTF-8 /utf32be >/tmp/out && cmp -s /tmp/out /utf32-text && echo utf32-decoded",
     b"utf32-decoded\n"),
    (b"iconv -f UTF-8 -t UTF-32LE /utf32-text >/tmp/out && cmp -s /tmp/out /utf32le && echo utf32-encoded",
     b"utf32-encoded\n"),
    (b"iconv -s -f UTF-32LE -t UTF-8 /utf32-invalid; echo status=$?", b"A?B??status=1\n"),
    (b"iconv -cs -f UTF-32LE -t UTF-8 /utf32-invalid; echo status=$?", b"ABstatus=1\n"),
    (b"iconv -s -f UTF-8 -t UTF-32BE /truncated >/tmp/out; echo status=$?; "
     b"cmp -s /tmp/out /utf32-replacement && echo utf32-replacement", b"status=1\nutf32-replacement\n"),
    (b"iconv -f UTF-32 -t UTF-8 /utf32le /utf32be /utf32-no-bom >/tmp/out && "
     b"cmp -s /tmp/out /utf32-joined && echo utf32-input-bom", b"utf32-input-bom\n"),
    (b"iconv -f UTF-8 -t UTF32 /utf32-text /first >/tmp/out && "
     b"cmp -s /tmp/out /utf32-marked-output && echo utf32-output-bom", b"utf32-output-bom\n"),
    (b"iconv -f UTF-16 -t UTF-8 /utf16-marked >/tmp/out && "
     b"cmp -s /tmp/out /utf16-text && echo utf16-input-bom", b"utf16-input-bom\n"),
    (b"iconv -f UTF-8 -t UTF-16 /utf16-text >/tmp/out && "
     b"cmp -s /tmp/out /utf16-big-marked && echo utf16-output-bom", b"utf16-output-bom\n"),
    (b"iconv -s -f UTF-8 -t UTF-32 /continuation-byte-only >/tmp/out; echo status=$?; "
     b"cmp -s /tmp/out /utf32-marked-replacement && echo utf32-marked-replacement",
     b"status=1\nutf32-marked-replacement\n"),
    (b"iconv -s -f CP1251 -t UTF-8 /undefined; echo status=$?", b"A?Bstatus=1\n"),
    (b"iconv -s -f CP1252 -t UTF-8 /cp1252-undefined; echo status=$?", b"A?????Bstatus=1\n"),
    (b"iconv -s -f UTF-8 -t UTF-16BE /truncated >/tmp/out; echo status=$?; "
     b"cmp -s /tmp/out /utf16-replacement && echo replacement", b"status=1\nreplacement\n"),
    (b"iconv -cs -f UTF-8 -t ASCII /missing; echo status=$?",
     b"iconv: /missing: cannot read input\nstatus=1\n"),
    (b"iconv -f /from.map -t /to.map /mapped >/tmp/out && "
     b"cmp -s /tmp/out /mapped-expected && echo symbol-join", b"symbol-join\n"),
    (b"iconv -s -f /from.map -t /to.map /unmapped; echo status=$?", b"!!!status=1\n"),
    (b"iconv -cs -f /from.map -t /to.map /unmapped; echo status=$?", b"status=1\n"),
)
for name, codec in legacy_encodings:
    path = b"/" + codec.encode()
    checks += (
        (b"iconv -f " + name + b" -t UTF-8 " + path + b" >/tmp/out && "
         b"cmp -s /tmp/out " + path + b"-utf8 && echo decoded-" + name, b"decoded-" + name + b"\n"),
        (b"iconv -f UTF-8 -t " + name + b" " + path + b"-utf8 >/tmp/out && "
         b"cmp -s /tmp/out " + path + b" && echo encoded-" + name, b"encoded-" + name + b"\n"),
    )

with tempfile.TemporaryDirectory() as work:
    directory = Path(work)
    volume = directory / "iconv.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        def add(name, data, mode):
            entry = tarfile.TarInfo(name)
            entry.mode = mode
            entry.size = len(data)
            archive.addfile(entry, io.BytesIO(data))

        folder = tarfile.TarInfo("bin")
        folder.type = tarfile.DIRTYPE
        folder.mode = 0o755
        archive.addfile(folder)
        for name in ("iconv", "cat", "cmp", "echo"):
            add(f"bin/{name}", (bins / name).read_bytes(), 0o755)
        add("checks", b"".join(command + b"\n" for command, _ in checks), 0o644)
        for name, data in {
            "latin1": b"\xe9" * 512 + b"\n",
            "utf8": b"\xc3\xa9" * 512 + b"\n",
            "boundary": b"x" * 511 + b"\xc3\xa9\n",
            "decoded": b"x" * 511 + b"\xe9\n",
            "first": b"first\n",
            "middle": b"middle\n",
            "last": b"last\n",
            "malformed": b"A\xffB\xc3\xa9C\xe2\x82",
            "truncated": b"x\xc3",
            "continuation": b"\xa9y",
            "utf16le": ("x" * 255 + "🦀А\0").encode("utf-16-le"),
            "utf16be": ("x" * 255 + "🦀А\0").encode("utf-16-be"),
            "utf16-text": ("x" * 255 + "🦀А\0").encode(),
            "utf16-replacement": "x?".encode("utf-16-be"),
            "utf32le": ("\ufeff" + "x" * 126 + "🦀А\0").encode("utf-32-le"),
            "utf32be": ("\ufeff" + "x" * 126 + "🦀А\0").encode("utf-32-be"),
            "utf32-text": ("\ufeff" + "x" * 126 + "🦀А\0").encode(),
            "utf32-invalid": b"A\0\0\0\0\xd8\0\0B\0\0\0\0\0\x11\0C\0\0",
            "utf32-replacement": "x?".encode("utf-32-be"),
            "utf32-no-bom": "end".encode("utf-32-be"),
            "utf32-joined": (("x" * 126 + "🦀А\0") * 2 + "end").encode(),
            "utf32-marked-output": ("\ufeff\ufeff" + "x" * 126 + "🦀А\0\ufefffirst\n").encode("utf-32-be"),
            "utf16-marked": ("\ufeff" + "x" * 255 + "🦀А\0").encode("utf-16-le"),
            "utf16-big-marked": ("\ufeff" + "x" * 255 + "🦀А\0").encode("utf-16-be"),
            "continuation-byte-only": b"\xe2",
            "utf32-marked-replacement": "\ufeff?".encode("utf-32-be"),
            "undefined": b"A\x98B",
            "cp1252-undefined": b"A\x81\x8d\x8f\x90\x9dB",
            "from.map": (b'<code_set_name> "DEMO-SOURCE"\n<mb_cur_max> 2\nCHARMAP\n'
                         b'<a-alias> \\x61\n<x> \\x61\n<r01>...<r02> \\x81\\x40\n'
                         b'<source-only> \\x63\nEND CHARMAP\n'),
            "to.map": (b'<code_set_name> "DEMO-TARGET"\n<escape_char> /\nCHARMAP\n'
                       b'<x> /d98\n<r01>...<r02> /160\n<question-mark> /x21\nEND CHARMAP\n'),
            "mapped": b"a" * 511 + b"\x81\x40\x81\x41",
            "mapped-expected": b"b" * 511 + b"pq",
            "unmapped": b"c\xff\x81",
        }.items():
            add(name, data, 0o644)
        for _, codec in legacy_encodings:
            undefined = {"cp1251": b"\x98", "cp1252": b"\x81\x8d\x8f\x90\x9d"}.get(codec, b"")
            data = bytes(byte for byte in range(256) if byte not in undefined)
            add(codec, data, 0o644)
            add(f"{codec}-utf8", data.decode(codec).encode(), 0o644)

    commands = b". /checks\nexit\n"
    expected = b"$ . /checks\n" + b"".join(output for _, output in checks)
    expected += b"$ exit\nconsole: stopped\n"
    feed = directory / "uart.events"
    feed.write_text("".join(f"0 rx {byte}\n" for byte in commands))
    for image in images:
        result = subprocess.run(
            [emulator, "run", image, "750000000", "--ram-mib", "32",
             "--events", str(feed), "--disk-ro", str(volume)],
            timeout=30, capture_output=True,
        )
        assert result.returncode == 0, (image, result)
        assert b"Halted " in result.stderr, (image, result)
        assert result.stdout == expected, (image, result)
print("iconv file conversion, streaming, recovery and exit statuses passed in both boot profiles")
