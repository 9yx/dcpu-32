"""Check UART interrupt delivery without a reader, plus shell prompt recovery."""
import os
from pathlib import Path
import pty
import re
import select
import subprocess
import sys
import tempfile
import termios


emulator, jobs, shell = sys.argv[1:]


def run(mode, image, budget, *args):
    return subprocess.run(
        [emulator, mode, image, str(budget), "--ram-mib", "32", *args],
        capture_output=True,
    )


def rx(step, data):
    return "".join(f"{step} rx {byte}\n" for byte in data)


with tempfile.TemporaryDirectory() as tmp:
    events = Path(tmp) / "uart.events"
    quantum = 5_000

    def ticks(lower, upper):
        return "".join(f"{step} tick 10000\n" for step in range(lower, upper, quantum))

    prefix = b"free\nrestart\nignore\nblocked\nresumed\nforeground ready\n"
    for start in (4_000_000, 8_000_000, 16_000_000, 32_000_000, 64_000_000):
        before = ticks(quantum, start)
        events.write_text(before)
        probe = run("run", jobs, start, "--events", str(events))
        assert prefix.startswith(probe.stdout) and b"Running " in probe.stderr, probe
        if probe.stdout == prefix:
            break
    else:
        raise AssertionError(probe)
    quit_step = start + 12_000_000
    interrupt = before + rx(start, b"old\n\x03") + ticks(start, quit_step)
    events.write_text(interrupt)
    quitting = run("run", jobs, quit_step, "--events", str(events))
    prefix += b"quit ready\n"
    assert quitting.stdout == prefix and b"Running " in quitting.stderr, quitting
    limit = quit_step + 12_000_000
    signal = interrupt + rx(quit_step, b"discard!")
    events.write_text(signal + ticks(quit_step, limit))
    suspended = run("run", jobs, limit, "--events", str(events))
    prefix += b"reader resumed\n"
    assert suspended.stdout == prefix and b"Waiting " in suspended.stderr, suspended
    input_step = int(re.search(rb"Waiting steps=(\d+)", suspended.stderr)[1])
    finish = limit + 1_000_000
    events.write_text(signal + ticks(quit_step, input_step) + rx(input_step, b"new\n")
                      + ticks(input_step, finish))
    for cache in ([], ["--no-cache"]):
        result = run("run", jobs, finish, "--events", str(events), *cache)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == prefix + b"new\nconsole: stopped\n", result

    prefix = rx(0, b"discard")
    events.write_text(prefix)
    shell_budget = 8_000_000
    trace = run("trace", shell, shell_budget, "--events", str(events)).stdout.splitlines()
    assert trace and trace[-1].split()[1:4] == [b"1", b"0", b"1"], "shell did not wait"
    step = len(trace)
    interrupted = prefix + rx(step, b"\x03")
    events.write_text(interrupted)
    trace = run("trace", shell, shell_budget, "--events", str(events)).stdout.splitlines()
    assert len(trace) > step and trace[-1].split()[1:4] == [b"1", b"0", b"1"]
    events.write_text(interrupted + rx(len(trace), b"exit 0\n"))
    result = run("run", shell, shell_budget, "--events", str(events))
    assert result.returncode == 0, result
    assert result.stdout == b"$ discard\n$ exit 0\nconsole: stopped\n", result

def wait_for_text(fd, text):
    data = b""
    while text not in data:
        ready, _, _ = select.select([fd], [], [], 5)
        assert ready, (text, data)
        data += os.read(fd, 1024)
    return data


master, slave = pty.openpty()
settings = termios.tcgetattr(slave)
try:
    command = [emulator, "run", shell, str(shell_budget), "--ram-mib", "32", "--console"]
    with subprocess.Popen(command, stdin=slave, stdout=slave, stderr=subprocess.PIPE) as running:
        try:
            wait_for_text(master, b"$ ")
            os.write(master, b"discard")
            wait_for_text(master, b"discard")
            os.write(master, b"\x03")
            wait_for_text(master, b"$ ")
            os.write(master, b"exit 0\n")
            assert running.wait(timeout=5) == 0, running.stderr.read()
            assert termios.tcgetattr(slave) == settings, "host terminal settings leaked"
        finally:
            if running.poll() is None:
                running.kill()
                running.wait()
finally:
    os.close(slave)
    os.close(master)

print("Foreground SIGWINCH/SIGINT/SIGQUIT, background SIGTTIN/SIGTTOU, TOSTOP and shell prompt recovery passed")
