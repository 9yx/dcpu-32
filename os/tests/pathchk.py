"""Verify pathname portability and namespace checks in a guest."""
from io import BytesIO
from pathlib import Path
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, image_tool, binary_dir, *formatter = sys.argv[1:]
bins = Path(binary_dir)


def execute(image, volume, events=None):
    flags = [] if events is None else ["--events", str(events)]
    result = run([emulator, "run", str(image), "180000000", "--ram-mib", "32",
                  "--disk-ro", str(volume), *flags], capture_output=True, timeout=30)
    assert result.returncode == 0 and b"Halted " in result.stderr, result
    return result.stdout


def image_for(path, program, server, archive=None, args=()):
    options = [] if archive is None else ["--archive", str(bins / archive)]
    for argument in args:
        options.extend(("--arg", argument))
    run([image_tool, str(bins / "microkernel"), str(bins / program), str(bins / server),
         str(path), *options], check=True)


def verify_exfat(directory, exfat_tool):
    volume = directory / "pathchk.exfat"
    image = directory / "pathchk-exfat.bin"
    run([exfat_tool, "new", str(volume), "16", "DCPU"], check=True, capture_output=True)
    image_for(image, "pathchk", "posix-server-9p", "exfat-server",
              args=("/missing", "/bad:name", "/missing/bad:name", "/missing/../bad:name"))
    output = execute(image, volume)
    assert output == (b"pathchk: /bad:name: invalid filename for this filesystem\n"
                      b"pathchk: /missing/bad:name: invalid filename for this filesystem\n"
                      b"pathchk: /missing/../bad:name: invalid filename for this filesystem\n"
                      b"console: stopped\n"), output
    print("pathchk validates exFAT names through 9P, including missing directories")


def verify_boot_profiles(directory):
    volume = directory / "pathchk.ustar"
    events = directory / "uart.events"
    events.write_text("".join(f"0 rx {byte}\n" for byte in b". /checks\nexit 0\n"))
    short_path = b"a/" * 127 + b"a"
    long_path = short_path + b"a"
    checks = br"""pathchk / /tmp/absent/child /tmp/absent/../candidate /tmp/absent/child/ /tmp/-dash /alias/child
echo $?
pathchk /tmp/12345678901
echo $?
pathchk /proc/12345678901 /missing/../proc/12345678901 /payload/child /loop/child
echo $?
pathchk -p /secret/child a.b/_c-9 12345678901234
echo $?
pathchk -p 123456789012345 'has space'
echo $?
pathchk -p -- -dash
echo $?
pathchk -P /tmp/-dash
echo $?
pathchk -pP -- -dash ''
echo $?
""" + b"pathchk -p " + short_path + b"\necho $?\npathchk -p " + long_path + b"\necho $?\n" + br"""probe --unprivileged-directories
echo $?
"""
    permission_checks = br"""pathchk /search/file /secret/file
echo $?
pathchk -p /secret/file
echo $?
"""
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        for name, mode in (("bin", 0o755), ("search", 0o111), ("secret", 0o700)):
            entry = tarfile.TarInfo(name)
            entry.type = tarfile.DIRTYPE
            entry.mode = mode
            archive.addfile(entry)
        for name, binary in (("pathchk", "pathchk"), ("probe", "programs-probe"), ("echo", "echo"), ("sh", "sh")):
            data = (bins / binary).read_bytes()
            entry = tarfile.TarInfo(f"bin/{name}")
            entry.mode = 0o755
            entry.size = len(data)
            archive.addfile(entry, BytesIO(data))
        for name, data in (("checks", checks), ("directories-work", permission_checks), ("payload", b"x")):
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            archive.addfile(entry, BytesIO(data))
        for name, target in (("alias", "/tmp"), ("loop", "loop")):
            entry = tarfile.TarInfo(name)
            entry.type = tarfile.SYMTYPE
            entry.linkname = target
            archive.addfile(entry)
    prefix = b"""$ . /checks
0
0
"""
    proc = b"""pathchk: /proc/12345678901: component exceeds the filesystem name limit
pathchk: /missing/../proc/12345678901: component exceeds the filesystem name limit
"""
    suffix = b"""pathchk: /payload/child: a path component is not a directory
pathchk: /loop/child: too many symbolic links
1
0
pathchk: 123456789012345: component exceeds _POSIX_NAME_MAX
pathchk: has space: non-portable filename character
1
0
pathchk: /tmp/-dash: component begins with a hyphen
1
pathchk: -dash: component begins with a hyphen
pathchk: empty pathname
1
0
pathchk: """ + long_path + b""": pathname exceeds _POSIX_PATH_MAX
1
pathchk: /secret/file: directory is not searchable
1
0
0
$ exit 0
console: stopped
"""
    for server, archive in (("posix-server", None), ("posix-server-9p", "archive-server")):
        image = directory / f"pathchk-{server}.bin"
        image_for(image, "sh", server, archive)
        output = execute(image, volume, events)
        expected = prefix + (proc if archive else b"") + suffix
        assert output == expected, (server, output, expected)
    print("pathchk checks portability, mount limits, missing paths and search permissions in both profiles")


with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    if formatter:
        verify_exfat(directory, *formatter)
    else:
        verify_boot_profiles(directory)
