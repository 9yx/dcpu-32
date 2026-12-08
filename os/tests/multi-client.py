"""Two boot clients with independent descriptors and fault containment."""
from itertools import pairwise
import subprocess
import sys

emulator, image = sys.argv[1:]


def run(mode, *flags):
    return subprocess.run([emulator, mode, image, "5000000", "--ram-mib", "32", *flags],
                          capture_output=True, check=True)


# Both client closes must succeed. One client will then fault on its
# unmapped PIO address. The other must continue to make system calls.
trace = (tuple(map(int, row.split())) for row in run("trace").stdout.splitlines())
transitions = [after for before, after in pairwise(trace) if not before[1] and after[1]]
assert len({row[26] for row in transitions}) == 3, "expected three distinct address spaces"
faults = [row[23:25] for row in transitions if row[23] != 1]
assert faults == [(9, 0xffff3000)], faults
fault_at = next(i for i, row in enumerate(transitions) if row[23] == 9)
first_asid = transitions[0][26]
assert transitions[fault_at][26] != first_asid
assert any(row[26] == first_asid and row[23] == 1 for row in transitions[fault_at + 1:])

for flags in ([], ["--no-cache"]):
    result = run("run", *flags)
    assert result.stdout == (b"first client retains stderr after closing stdout\n"
                             b"console: stopped\n"), result
print("Three isolated address spaces, independent descriptors and client fault recovery passed")
