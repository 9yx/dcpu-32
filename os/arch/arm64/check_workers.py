"""Exercise the installed POSIX scheduler on a paired TB128FU without flashing."""
import argparse
import contextlib
import io
import re
import time

from usb_debug import connect, run_line, status


def check(fd, seconds):
    def run(command):
        with contextlib.redirect_stdout(io.StringIO()):
            return run_line(fd, command).strip()

    def counters(command, labels):
        reply = run(command)
        fields = reply.split()
        if len(fields) != 8 or any(not re.fullmatch(label + r"=[0-9A-F]{8}", field)
                                   for label, field in zip(labels, fields)):
            raise RuntimeError(f"{command}: {reply!r}")
        return [int(field[2:], 16) for field in fields]

    def pair(command, first, second):
        reply = run(command)
        match = re.fullmatch(first + r"=([0-9A-F]{8}) " + second + r"=([0-9A-F]{8})", reply)
        if not match:
            raise RuntimeError(f"{command}: {reply!r}")
        return [int(value, 16) for value in match.groups()]

    def pipeline():
        reply = run("smppipe")
        match = re.fullmatch(r"RUN=([0-9A-F]{8}) HELD=([0-9A-F]{8}) IRQ=([0-9A-F]{8})", reply)
        if not match:
            raise RuntimeError(f"smppipe: {reply!r}")
        return [int(value, 16) for value in match.groups()]

    def activity():
        return pair("smpfull", "ALL", "I0") + counters("smpstat", "O1234567")[1:]

    def counter(command, label):
        reply = run(command)
        match = re.fullmatch(label + r"=([0-9A-F]{8})", reply)
        if not match:
            raise RuntimeError(f"{command}: {reply!r}")
        return int(match[1], 16)

    state, _, build, _ = status(fd)
    if state:
        raise RuntimeError("Client stopped")
    print(f"build={build.hex()} {run('health')}", flush=True)
    before = activity()
    previous = pair("smppower", "ON", "OFF")
    wake = pair("smpipi", "TX", "RX")
    # Run before the first fork. A CPU timer can appear to work even on a
    # cooperative kernel if its expiration is noticed at the next syscall.
    initial = counter("smpsolo", "LOCAL")
    runtime = counters("smptime", "01234567")
    yields = counters("smpyield", "01234567")
    steals = counters("smpsteal", "01234567")
    moved = counter("smpload", "MOVED")
    reply = run("proctest cputimer")
    code = run("status")
    local = (counter("smpsolo", "LOCAL") - initial) % (1 << 32)
    if reply or code != "0" or local < 2:
        raise RuntimeError(f"proctest cputimer: {reply!r}, status={code}, IRQs={local}")
    if (activity() != before or counters("smptime", "01234567") != runtime
            or counters("smpyield", "01234567") != yields
            or counters("smpsteal", "01234567") != steals
            or pair("smppower", "ON", "OFF") != previous
            or pair("smpipi", "TX", "RX") != wake):
        raise RuntimeError("Single-process test used workers")
    print(f"CPU 0 local IRQs={local}", flush=True)
    start = time.monotonic()
    rounds = 0
    _, queued = pair("smpqueue", "MASK", "RUN")
    initial_local, _ = pair("smplocal", "CPU0", "RUN")
    _, capped = pair("smpbudget", "RUN", "CAP")
    total_queued = 0
    totals = [0] * len(before)
    runtime_us = [0] * 8
    resumed = [0] * 8
    migrated = [0] * 8
    initial_extra = counters("smpextra", "01234567")
    initial_repeats = counters("smprepeat", "01234567")
    initial_detached = counters("smpdetach", "01234567")
    initial_redis = counters("smpredis", "01234567")
    initial_starts, skipped = pair("smpstart", "FAST", "SKIP")
    initial_pipeline = pipeline()
    initial_returns = pair("smpfinish", "EARLY", "ALL")
    initial_early = pair("smpearly", "MOVE", "QUEUE")
    while rounds < 2 or time.monotonic() - start < seconds:
        command = "proctest queues" if rounds % 2 else "proctest workers"
        reply = run(command)
        code = run("status")
        if reply or code != "0":
            raise RuntimeError(f"{command}: {reply!r}, status={code}")
        mask, current_queued = pair("smpqueue", "MASK", "RUN")
        extra = (current_queued - queued) % (1 << 32)
        if mask != 0xfe or (rounds % 2 and not extra):
            raise RuntimeError(f"{command}: {mask=} {extra=}")
        current_yields = counters("smpyield", "01234567")
        returns = [(b - a) % (1 << 32) for a, b in zip(yields, current_yields)]
        current_steals = counters("smpsteal", "01234567")
        moves = [(b - a) % (1 << 32) for a, b in zip(steals, current_steals)]
        # The nine participants yield repeatedly before computing. None
        # should keep winning the extra turn throughout that sequence.
        if (sum(returns) > extra or sum(returns) + sum(moves) > 8 + rounds % 2
                or not any(moves)):
            raise RuntimeError(f"{command}: {returns=} {moves=} {extra=}")
        resumed = [a + b for a, b in zip(resumed, returns)]
        migrated = [a + b for a, b in zip(migrated, moves)]
        steals = current_steals
        yields = current_yields
        completed, limited = pair("smpbudget", "RUN", "CAP")
        if completed != current_queued or (extra and limited == capped):
            raise RuntimeError(f"{command}: {completed=} {current_queued=} {limited=} {capped=}")
        capped = limited
        queued = current_queued
        total_queued += extra
        after = activity()
        delta = [(b - a) % (1 << 32) for a, b in zip(before, after)]
        if not all(delta):
            raise RuntimeError(f"missing overlap or IRQs: {delta}")
        current_runtime = counters("smptime", "01234567")
        elapsed = [(b - a) % (1 << 32) for a, b in zip(runtime, current_runtime)]
        if not all(elapsed):
            raise RuntimeError(f"missing CPU runtime: {elapsed}")
        runtime_us = [a + b for a, b in zip(runtime_us, elapsed)]
        runtime = current_runtime
        if counters("cores", "01234567") != [0] + [1] * 7:
            raise RuntimeError("Workers still online after foreground exit")
        current_power = pair("smppower", "ON", "OFF")
        transitions = [(b - a) % (1 << 32) for a, b in zip(previous, current_power)]
        if transitions != [7, 7]:
            raise RuntimeError(f"expected one start and stop per worker: {transitions}")
        previous = current_power
        current_wake = pair("smpipi", "TX", "RX")
        sent, received = [(b - a) % (1 << 32) for a, b in zip(wake, current_wake)]
        if sent != received or sent <= 7:
            raise RuntimeError(f"Expected targeted dispatch and shutdown: {sent=} {received=}")
        wake = current_wake
        state, _, current, _ = status(fd)
        if state or current != build:
            raise RuntimeError("USB monitor changed")
        rounds += 1
        totals = [a + b for a, b in zip(totals, delta)]
        before = after
        if rounds <= 2 or rounds % 25 == 0:
            print(f"{rounds=} {delta=} {transitions=} {sent=} {received=} {run('health')}", flush=True)
    final_local, completed = pair("smplocal", "CPU0", "RUN")
    starts, rejected = pair("smpstart", "FAST", "SKIP")
    independent = (starts - initial_starts) % (1 << 32)
    if independent < rounds or rejected != skipped:
        raise RuntimeError(f"independent launch: {independent=} {rounds=} {skipped=} {rejected=}")
    print(f"{independent=} skipped=0")
    runs, held, retired = [(b - a) % (1 << 32) for a, b in zip(initial_pipeline, pipeline())]
    if ((seconds >= 60 and not runs) or not runs <= held <= 7 * runs
            or not 0 < retired <= sum(totals[1:])):
        raise RuntimeError(f"deferred traps: {runs=} {held=} {retired=} {totals=}")
    print(f"{runs=} {held=} {retired=}")
    redispatched = [(b - a) % (1 << 32) for a, b in zip(initial_redis, counters("smpredis", "01234567"))]
    if (redispatched[0] or any(a > b for a, b in zip(redispatched, migrated))
            or (seconds >= 60 and not any(redispatched))):
        raise RuntimeError(f"worker redispatch: {redispatched=} {migrated=}")
    print(f"{redispatched=}")
    early, peers = [(b - a) % (1 << 32) for a, b in
                    zip(initial_returns, pair("smpfinish", "EARLY", "ALL"))]
    moved_early, queued_early = [(b - a) % (1 << 32) for a, b in
                                 zip(initial_early, pair("smpearly", "MOVE", "QUEUE"))]
    # Gated batches can now return early too. Count all non-queue peers.
    if (not 0 < early <= peers or not 0 <= early - queued_early <= peers - total_queued
            or independent > peers - total_queued):
        raise RuntimeError(f"peer completion: {early=} {independent=} {peers=}")
    if (moved_early > min(early, sum(migrated)) or queued_early > total_queued
            or (seconds >= 60 and not (moved_early and queued_early))):
        raise RuntimeError(f"early completion: {moved_early=} {queued_early=} {early=}")
    detached = [(b - a) % (1 << 32) for a, b in zip(initial_detached, counters("smpdetach", "01234567"))]
    # Each all-remote launch includes at most one selected task in
    # addition to at least one peer. Queue jobs have no mailbox.
    if detached[0] or not 0 < sum(detached) <= 2 * (peers - total_queued):
        raise RuntimeError(f"mailbox release: {detached=} {peers=} {total_queued=}")
    print(f"{early=} {peers=} {moved_early=} {queued_early=} {detached=}")
    cpu0_queued = (final_local - initial_local) % (1 << 32)
    if completed != queued or not 0 < cpu0_queued <= total_queued:
        raise RuntimeError(f"boot CPU queue: {cpu0_queued=} {total_queued=} {completed=} {queued=}")
    redirected = (counter("smpload", "MOVED") - moved) % (1 << 32)
    if not 0 < redirected <= total_queued:
        raise RuntimeError(f"load placement: {redirected=} {total_queued=}")
    backlog = [(b - a) % (1 << 32) for a, b in zip(initial_extra, counters("smpextra", "01234567"))]
    repeats = [(b - a) % (1 << 32) for a, b in zip(initial_repeats, counters("smprepeat", "01234567"))]
    if ((seconds >= 60 and not any(repeats))
            or any(r > max(0, m - 1) for r, m in zip(repeats, migrated))):
        raise RuntimeError(f"multiple steals: {repeats=} {migrated=}")
    # A short smoke test may miss this race. Require coverage in a full run.
    if ((seconds >= 60 and not (any(backlog) and migrated[0] and any(migrated[1:])))
            or backlog[0] > total_queued - cpu0_queued or sum(backlog) > total_queued
            or any(b > m for b, m in zip(backlog, migrated))):
        raise RuntimeError(f"backlog migration: {backlog=} {migrated=} {total_queued=}")
    print(f"{runtime_us=} {redirected=} {resumed=} {migrated=} {backlog=} {repeats=}")
    print(f"{rounds=} seconds={time.monotonic() - start:.1f} overlap={totals[0]} "
          f"{total_queued=} {cpu0_queued=} IRQs={totals[1:]}")
    for mode, command, label in [("denials", "smpdeny", "DENY"), ("queries", "smpquery", "READ"),
                                 ("clocks", "smpquery", "READ")]:
        initial = pair(command, label, "IRQ")
        reply = run(f"proctest {mode}")
        code = run("status")
        final = pair(command, label, "IRQ")
        calls, interrupted = [(b - a) % (1 << 32) for a, b in zip(initial, final)]
        if reply or code != "0" or not interrupted or calls <= interrupted:
            raise RuntimeError(f"proctest {mode}: {reply!r} {code=} {calls=} {interrupted=}")
        if counters("cores", "01234567") != [0] + [1] * 7:
            raise RuntimeError(f"Workers still online after {mode} test")
        print(f"{mode} {calls=} {interrupted=}")
    for mode in ("calls", "duo"):
        starts, skipped = pair("smpstart", "FAST", "SKIP")
        initial = counter("smpcall", "CALL")
        reply = run(f"proctest {mode}")
        code = run("status")
        submitted = (counter("smpcall", "CALL") - initial) % (1 << 32)
        if reply or code != "0" or not submitted or counters("cores", "01234567") != [0] + [1] * 7:
            raise RuntimeError(f"proctest {mode}: {reply!r} {code=} {submitted=}")
        final_starts, rejected = pair("smpstart", "FAST", "SKIP")
        launches = (final_starts - starts) % (1 << 32)
        if not launches or skipped != rejected:
            raise RuntimeError(f"{mode}: {launches=} {skipped=} {rejected=}")
        print(f"IPC {mode} {submitted=} {launches=}")

    # A worker may take the last job before CPU 0 polls. Check the
    # aggregate over multiple rounds, never demand a particular winner.
    initial = counters("smpextra", "01234567")
    initial_jobs = counters("smprejob", "01234567")
    initial_wakes = counters("smpredis", "01234567")
    local, total = pair("smplocal", "CPU0", "RUN")
    for _ in range(12):
        reply = run("proctest refill")
        code = run("status")
        if reply or code != "0" or counters("cores", "01234567") != [0] + [1] * 7:
            raise RuntimeError(f"proctest refill: {reply!r} {code=}")
    moves = [(b - a) % (1 << 32) for a, b in zip(initial, counters("smpextra", "01234567"))]
    here, jobs = [(b - a) % (1 << 32) for a, b in zip((local, total), pair("smplocal", "CPU0", "RUN"))]
    if not 0 < moves[0] <= jobs - here or not any(moves[1:]) or sum(moves) > jobs:
        raise RuntimeError(f"backlog ownership: {moves=} {here=} {jobs=}")
    requeued = [(b - a) % (1 << 32) for a, b in zip(initial_jobs, counters("smprejob", "01234567"))]
    wakes = [(b - a) % (1 << 32) for a, b in zip(initial_wakes, counters("smpredis", "01234567"))]
    if (requeued[0] or not any(requeued) or
            any(n > min(m, w) for n, m, w in zip(requeued, moves, wakes))):
        raise RuntimeError(f"refill redispatch: {requeued=} {moves=} {wakes=}")
    print(f"refill {moves=} {here=} {jobs=} {wakes=} {requeued=}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=60)
    args = parser.parse_args()
    with connect() as device:
        check(device, args.seconds)
