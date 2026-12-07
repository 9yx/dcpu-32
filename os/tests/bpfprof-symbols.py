"""The timer interrupts an inlined loop inside a dlopen'ed guest ET_DYN."""
import io
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile

emulator, binaries, image, library = sys.argv[1:]
binaries = Path(binaries)
with tempfile.TemporaryDirectory() as work:
    volume = Path(work) / "volume.ustar"
    events = Path(work) / "events"
    events.write_text("".join(f"0 rx {b}\n" for b in b"sh /checks\nexit\n")
                      + "".join(f"{n} tick 1000\n" for n in range(50000, 256000000, 50000)))
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        directory = tarfile.TarInfo("bin")
        directory.type, directory.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(directory)
        for file in ("sh", "cat", "echo", "bpfprof", "examples/profile-library"):
            path = binaries / file
            item = archive.gettarinfo(path, arcname=f"bin/{path.name}")
            item.mode = 0o755
            with path.open("rb") as stream:
                archive.addfile(item, stream)
        archive.add(library, arcname="libhot.so")
        script = b"/bin/bpfprof --cpu /bin/profile-library 2>/tmp/report\n/bin/echo status=$?\n/bin/cat /tmp/report\n"
        entry = tarfile.TarInfo("checks")
        entry.size = len(script)
        archive.addfile(entry, io.BytesIO(script))
    result = subprocess.run([emulator, "run", image, "256000000", "--ram-mib", "32",
                             "--disk-ro", volume, "--events", events], capture_output=True, timeout=180)
    report = result.stdout.decode(errors="replace")
    print(report, end="", flush=True)
    assert result.returncode == 0, result.stderr
    assert "status=37\n" in report
    source = Path(__file__).with_name("profile-library.rs").read_text().splitlines()
    def line_of(fragment):
        return next(n for n, line in enumerate(source, 1) if fragment in line)
    outer = line_of("word = profile_inline_mix(word)")
    inner = line_of("black_box(word.rotate_left")
    assert re.search(rf"^[1-9]\d* .*profile_library_leaf@[^;\n]*profile-library.rs:{outer};"
                     rf"[^;\n]*profile_inline_mix@[^;\n]*profile-library.rs:{inner}(?:;|$)", report, re.M), report
    assert re.search(r"^[1-9]\d* .*profile_library_caller;profile_library_leaf$", report, re.M), report
print("bpfprof shared-library and DWARF source profile passed")
