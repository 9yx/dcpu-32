"""Interrupt each boot process while both are ready and verify register restoration."""
from pathlib import Path
import subprocess
import sys
import tempfile

emu, image = sys.argv[1:]


def run(mode, events):
    # The trace only needs the first user bursts. The UART comparison needs
    # the complete boot, including the POSIX server's initialization.
    limit = "500000" if mode == "trace" else "5000000"
    args = [emu, mode, image, limit, "--ram-mib", "32"]
    with tempfile.TemporaryDirectory() as tmp:
        if events:
            path = Path(tmp) / "timer.events"
            path.write_text("".join(f"{at} tick 10000\n" for at in events))
            args += ["--events", str(path)]
        return subprocess.run(args, check=True, capture_output=True).stdout


def trace(events):
    return [tuple(map(int, row.split())) for row in run("trace", events).splitlines()]


# Trace rows contain the state after each completed step. Choose a point
# inside the first user burst, before the application could yield with SYS.
def user_burst(rows, start):
    first = next(i for i in range(start, len(rows)) if rows[i][1] == 0)
    last = first + 5
    assert all(row[1] == 0 for row in rows[first:last + 1]), "burst too short to probe"
    return last + 1  # event times are counts of completed steps


def context(row):
    return (row[0], row[4:20], row[25:27])  # PC, user GPRs, PTBR and ASID


baseline = trace([])
first_tick = user_burst(baseline, 0)
single = trace([first_tick])
second_tick = user_burst(single, first_tick)
both = trace([first_tick, second_tick])

for at in (first_tick, second_tick):
    before, interrupted = both[at - 1], both[at]
    assert before[1] == 0 and interrupted[1] == 1
    assert interrupted[23] == 0x80000000 and interrupted[21] == before[0], "wrong trap or EPC"

first, second = context(both[first_tick - 1]), context(both[second_tick - 1])
assert first[2][0] != second[2][0] and first[2][1] != second[2][1], "no preemptive handoff"
for saved in (first, second):
    resumed = next(row for row in both[second_tick:] if row[1] == 0 and row[26] == saved[2][1])
    assert context(resumed) == saved, "preemption changed user PC, registers or address space"
assert run("run", [first_tick, second_tick]) == run("run", []), "timer changed UART output"
print("Two timer quanta switched processes and restored both interrupted user contexts")
