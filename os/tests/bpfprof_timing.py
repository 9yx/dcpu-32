"""A delayed pipe reply and a native sleep account to different wait categories."""
import re

TIMING_SCRIPT = b"""/bin/echo timing_start
/bin/bpfprof --cpu --timing /bin/profile-latency 2>/tmp/latency
/bin/echo latency_exit=$?
/bin/cat /tmp/latency
/bin/echo partial_start
/bin/profile-latency linger &
linger=$!
/bin/profile-latency delay
/bin/bpfprof -p "$linger" --timing --duration 125 2>/tmp/inflight
/bin/echo partial_exit=$?
/bin/cat /tmp/inflight
wait "$linger"
/bin/echo timing_end
"""


def check_timing(report):
    report, clipped = report.split("partial_start\n", 1)
    assert "partial_exit=0\n" in clipped, clipped
    pending = re.search(r"^1 (\d+) (\d+) (\d+) (\d+) (\d+) CLOCK_SLEEP_US\(34\)\[partial\]$", clipped, re.M)
    assert pending and 100_000 <= int(pending[5]) < 750_000, clipped
    assert "latency_exit=0\n" in report, report
    columns = "COUNT ELAPSED_US SYSTEM_US IPC_WAIT_US READY_US BLOCKED_US"
    operations = report.split(columns + " OPERATION\n")[1].split(columns + " TID OPERATION ROOT;...;LEAF\n")[0]
    rows = []
    for line in operations.splitlines():
        count, elapsed, system, ipc, ready, blocked, op = line.split()
        values = tuple(map(int, (count, elapsed, system, ipc, ready, blocked)))
        assert values[0] > 0 and values[1] == sum(values[2:]), line
        rows.append((op, *values))
    assert any(op.startswith(("READ(", "READ_BUFFER(")) and ipc >= 50_000
               for op, _, _, _, ipc, _, _ in rows), rows
    assert any(op.startswith("CLOCK_SLEEP_US(") and blocked >= 70_000
               for op, _, _, _, _, _, blocked in rows), rows
    assert sum(row[3] for row in rows) > 0 and sum(row[5] for row in rows) > 0, rows
    assert re.search(r"^\d+ \d+ \d+ \d+ \d+ \d+ \d+ READ(?:_BUFFER)?\(\d+\) [^\n]*\bprofile_latency_read\b[^\n]*$", report, re.M), report
