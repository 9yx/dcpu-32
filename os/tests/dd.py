"""Exercise guest dd block semantics and filesystem effects in both profiles."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)
large = b"0123456789" * 1300


def stats(blocks_in, blocks_out):
    return f"{blocks_in} records in\n{blocks_out} records out\n".encode()


cases = (
    (b"dd if=/five ibs=2 obs=3", b"ABCDE" + stats("2+1", "1+1"), 0),
    (b"dd obs=3 if=/five bs=2x1", b"ABCDE" + stats("2+1", "2+1"), 0),
    (b"dd if=/five bs=2 skip=1 count=1", b"CD" + stats("1+0", "1+0"), 0),
    (b"printf ABCDE | dd bs=2 skip=1", b"CDE" + stats("1+1", "1+1"), 0),
    (b"dd if=/five ibs=3 obs=4 conv=swab,lcase,sync", b"baced\0" + stats("1+1", "1+1"), 0),
    (b"LC_ALL=C.UTF-8 dd if=/mixed ibs=1 obs=8 conv=ucase",
     "AЖÉ\n".encode() + stats("6+0", "0+1"), 0),
    (b"LC_ALL=ru_RU.CP1251 dd if=/cp1251 ibs=2 obs=8 conv=lcase",
     b"a\xe6\xb8\n" + stats("2+0", "0+1"), 0),
    (b"LC_ALL=C.UTF-8 dd if=/malformed ibs=1 obs=8 conv=lcase",
     b"\xe2a\xcc" + stats("3+0", "0+1"), 0),
    (b"LC_ALL=C.UTF-8 dd if=/wide-record ibs=1 obs=8 cbs=2 conv=block,ucase",
     b"A " + stats("4+0", "0+1") + b"1 truncated record\n", 0),
    (b"LC_ALL=C.UTF-8 dd if=/fixed-wide ibs=1 obs=8 cbs=3 conv=unblock,ucase",
     "I\nЖ\n".encode() + stats("6+0", "0+1"), 0),
    (b"LC_ALL=C.UTF-8 dd if=/characters ibs=1 obs=8 cbs=2 conv=block",
     "A Я  ".encode() + stats("14+0", "0+1") + b"3 truncated records\n", 0),
    (b"LC_ALL=C dd if=/characters ibs=1 obs=8 cbs=2 conv=block",
     b"A\xd0\xd0\xaf\xf0\x9f" + stats("14+0", "0+1") + b"3 truncated records\n", 0),
    (b"dd if=/lines ibs=2 obs=4 cbs=3 conv=block",
     b"ab ABCx  " + stats("5+0", "2+1") + b"1 truncated record\n", 0),
    (b"dd if=/fixed ibs=2 obs=3 cbs=3 conv=unblock", b"ab\nABC\nx\n" + stats("4+1", "3+0"), 0),
    (b"dd if=/alpha ibs=2 cbs=4 conv=ebcdic", b"\xc1\xa9\x40\x40" + stats("1+1", "0+1"), 0),
    (b"dd if=/ebcdic ibs=3 cbs=4 conv=ascii,ucase", b"AZ\n" + stats("1+1", "0+1"), 0),
    (b"dd if=/ibm ibs=3 cbs=4 conv=ibm", b"\x5f\xa1\x40\x40" + stats("1+0", "0+1"), 0),
    (b"printf abcdefghij >/tmp/out; dd if=/five of=/tmp/out bs=2 seek=2 count=1 && cat /tmp/out",
     stats("1+0", "1+0") + b"abcdAB", 0),
    (b"printf abcdefghij >/tmp/out; dd if=/five of=/tmp/out bs=2 seek=2 count=1 conv=notrunc && cat /tmp/out",
     stats("1+0", "1+0") + b"abcdABghij", 0),
    (b"printf ab >/tmp/out; dd if=/five of=/tmp/out bs=2 seek=2 count=0 && cat /tmp/out",
     stats("0+0", "0+0") + b"ab\0\0", 0),
    (b"dd if=/large of=/tmp/large bs=8k count=1 && dd if=/tmp/large bs=8k",
     stats("1+0", "1+0") + large[:8192] + stats("1+0", "1+0"), 0),
    (b"printf keep >/tmp/guard; dd if=/five of=/tmp/guard bs=512 skip=9223372036854775807 || cat /tmp/guard",
     b"dd: skip: invalid operand\nkeep", 0),
    (b"dd if=/five bs=9223372036854775808", b"dd: bs=9223372036854775808: invalid operand\n", 1),
    (b"dd if=/five conv=unblock,block cbs=3", b"dd: conv=unblock,block: invalid operand\n", 1),
    (b"dd conv=noerror <&-", b"dd: stdin: cannot read input\n" + stats("0+0", "0+0"), 1),
    (b"(printf A; sleep .2; printf BCD) | dd bs=4 count=1",
     b"A" + stats("0+1", "0+1"), 0),
    (b"(printf A; sleep .2; printf BCD) | dd bs=4 count=1 iflags=fullblock",
     b"ABCD" + stats("1+0", "1+0"), 0),
    (b"(printf A; sleep .8) | timeout -f -p -s INT .4 dd bs=1",
     b"A" + stats("1+0", "1+0"), 130),
)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode = len(data), mode
    archive.addfile(entry, BytesIO(data))


with TemporaryDirectory() as directory:
    volume = Path(directory) / "dd.ustar"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        for name in ("dd", "cat", "sh", "printf", "sleep", "timeout"):
            add(archive, f"bin/{name}", (bins / name).read_bytes(), 0o755)
        for name, data in (
            ("five", b"ABCDE"), ("lines", b"ab\nABCDE\nx"), ("fixed", b"ab ABCx  "),
            ("alpha", b"Az\n"), ("ebcdic", b"\xc1\xa9\x40\x40"), ("ibm", b"^~\n"), ("large", large),
            ("mixed", "aжé\n".encode()), ("cp1251", b"A\xc6\xa8\n"),
            ("wide-record", "aж\n".encode()), ("fixed-wide", "ı ж ".encode()),
            ("malformed", b"\xe2A\xcc"),
            ("characters", "Aжx\nЯab\n💡".encode()),
        ):
            add(archive, name, data)
        add(archive, "checks", b"".join(command + b"\nprintf 'status:%s\\n' \"$?\"\n"
                                      for command, _, _ in cases))

    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "350000000", "--ram-mib", "32", "--console",
             "--disk-ro", volume],
            input=b"sh /checks\nexit\n", capture_output=True, timeout=30,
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

print(f"POSIX dd passed {len(cases)} cases in each filesystem profile")
