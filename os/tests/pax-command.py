"""Exchange archives with the guest and exercise confined extraction."""
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, binaries = sys.argv[1:]
script = b"""set -e
pax -f /input.tar tree >/tmp/selected
cmp /selected /tmp/selected
pax -d -f /input.tar tree >/tmp/directory
cmp /tmp/directory /directory-only
cd /tmp
cat /input.tar | pax -r
cmp tree/sub/file /payload
cmp tree/alias /payload
cmp tree/link /payload
printf 'local\n' >tree/sub/file
pax -rk -f /input.tar
cmp tree/sub/file /local
pax -r -f /extended.tar
cmp extended/path /payload
mkdir outside quarantine
cd quarantine
if pax -r -f /hostile.tar; then exit 90; fi
if cat ../outside/escaped; then exit 91; fi
if cat ../escaped; then exit 92; fi
cmp intact /payload
cd ..
pax -w -f saved.tar tree
pax -aw -f saved.tar extended
cat saved.tar >saved-copy.tar
if pax -aw -f saved.tar missing; then exit 93; fi
cmp saved.tar saved-copy.tar
cat /truncated.tar >truncated.tar
if pax -aw -f truncated.tar extended; then exit 94; fi
cmp truncated.tar /truncated.tar
if pax -r -f /truncated.tar; then exit 95; fi
if cat truncated-file; then exit 96; fi
pax -f saved.tar extended >/tmp/appended
cmp /appended /tmp/appended
if pax -rw tree .; then exit 97; fi
cmp tree/sub/file /local
mkdir duplicate
printf 'tree\nextended\n' | pax -rw duplicate
cmp duplicate/tree/sub/file /local
cmp duplicate/tree/link /local
cmp duplicate/extended/path /payload
printf 'ARCHIVE_START\n'
cat saved.tar
printf 'ARCHIVE_END\n'
printf 'pax passed\n'
"""


def add(archive, name, data=b"", mode=0o644, kind=tarfile.REGTYPE, target="", headers=None):
    entry = tarfile.TarInfo(name)
    entry.size, entry.mode, entry.type, entry.linkname = len(data), mode, kind, target
    if headers:
        entry.pax_headers = headers
    archive.addfile(entry, BytesIO(data))


def fixture(fmt, write):
    data = BytesIO()
    with tarfile.open(fileobj=data, mode="w", format=fmt) as archive:
        write(archive)
    return data.getvalue()


payload = b"pax data\x00\n" * 1234
component = "p" * 85 + "/" + "f" * 30


def regular(archive):
    add(archive, "tree", mode=0o755, kind=tarfile.DIRTYPE)
    add(archive, "tree/alias", kind=tarfile.LNKTYPE, target="tree/sub/file")
    add(archive, "tree/sub", mode=0o755, kind=tarfile.DIRTYPE)
    add(archive, "tree/sub/file", payload)
    add(archive, "tree/link", kind=tarfile.SYMTYPE, target="sub/file")
    add(archive, "tree/" + component, payload)


def hostile(archive):
    add(archive, "gate", kind=tarfile.SYMTYPE, target="/tmp/outside")
    add(archive, "gate/escaped", b"confined")
    add(archive, "../escaped", b"confined")
    add(archive, "/tmp/outside/escaped", b"confined")
    add(archive, "intact", payload)


with TemporaryDirectory() as directory:
    work = Path(directory)
    volume = work / "fixtures.ustar"
    events = work / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        add(archive, "bin", mode=0o755, kind=tarfile.DIRTYPE)
        for name in ("sh", "pax", "cat", "cmp", "mkdir", "printf"):
            add(archive, f"bin/{name}", (Path(binaries) / name).read_bytes(), 0o755)
        for name, data in {
            "checks": script,
            "input.tar": fixture(tarfile.USTAR_FORMAT, regular),
            "hostile.tar": fixture(tarfile.USTAR_FORMAT, hostile),
            "truncated.tar": fixture(tarfile.USTAR_FORMAT, lambda tar: add(
                tar, "truncated-file", payload,
            ))[:1024],
            "extended.tar": fixture(tarfile.PAX_FORMAT, lambda tar: add(
                tar, "fallback", payload, headers={"path": "extended/path", "mtime": "123.25"},
            )),
            "local": b"local\n",
            "payload": payload,
            "directory-only": b"tree/\n",
            "selected": ("tree/\ntree/alias\ntree/sub/\ntree/sub/file\ntree/link\ntree/" + component + "\n").encode(),
            "appended": b"extended\nextended/path\n",
        }.items():
            add(archive, name, data)
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n"))
    for image in direct, ninep:
        result = subprocess.run(
            [emulator, "run", image, "850000000", "--ram-mib", "16",
             "--disk-ro", volume, "--events", events], capture_output=True, timeout=90,
        )
        assert result.returncode == 0 and b"Halted " in result.stderr, (image, result.stderr, result.stdout[:2000])
        before, separator, data = result.stdout.partition(b"ARCHIVE_START\n")
        assert separator and b"cannot open destination directory" in before, (image, before[:2000])
        assert before.count(b"unsafe archive pathname") == 2, (image, before[:2000])
        archive, separator, after = data.partition(b"ARCHIVE_END\n")
        assert separator and after == b"pax passed\n$ exit\nconsole: stopped\n", (image, after[:2000])
        with tarfile.open(fileobj=BytesIO(archive)) as tar:
            assert tar.getmember("tree/link").linkname == "sub/file"
            assert tar.getmember("tree/alias").islnk() or tar.getmember("tree/sub/file").islnk()
            assert tar.extractfile("tree/sub/file").read() == b"local\n"
            assert tar.extractfile("tree/" + component).read() == payload
            assert tar.extractfile("extended/path").read() == payload

print("pax passed archive exchange, copy and confined extraction in both guest profiles")
