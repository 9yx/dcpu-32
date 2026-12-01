"""Verify the guest C string ABI, guard-page bounds and stderr diagnostics."""
import subprocess
import sys

emulator, *images = sys.argv[1:]
for image in images:
    result = subprocess.run(
        [emulator, "run", image, "30000000", "--ram-mib", "16", "--console"],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=16,
    )
    assert result.returncode == 0, result
    expected = b"strings: No such file or directory\nC strings ok\nconsole: stopped\n"
    assert result.stdout == expected, result
print("Guest C byte strings, guarded buffers, tokenization and error messages passed")
