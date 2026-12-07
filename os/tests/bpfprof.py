"""Profile real guest applications through fork, tracepoint attachment and exec."""
import io
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile
from bpfprof_timing import TIMING_SCRIPT, check_timing

emulator, binaries, image = sys.argv[1:]
script = b"""/bin/bpfprof /bin/cat /data >/tmp/one 2>/tmp/p1
/bin/echo first=$?
/bin/bpfprof /bin/cat /data /data >/tmp/two 2>/tmp/p2
/bin/echo second=$?
/bin/cat /tmp/one /tmp/two
/bin/cat /tmp/p1
/bin/cat /tmp/p2
/bin/bpfprof /bin/sh -c 'exit 37' 2>/tmp/pexit
/bin/echo exit=$?
/bin/bpfprof --cpu /bin/profile-hot 2>/tmp/cpu
/bin/echo cpu_exit=$?
/bin/cat /tmp/cpu
/bin/echo stream_begin
/bin/bpfprof --cpu --follow --stack-bytes 2048 --interval 500 /bin/profile-hot threads 2>/tmp/stream
/bin/echo stream_exit=$?
/bin/cat /tmp/stream
/bin/echo stream_end
/bin/profile-hot threads &
target=$!
/bin/bpfprof -p "$target" --duration 400 2>/tmp/attach
/bin/echo attach_exit=$?
wait "$target"
/bin/echo target_exit=$?
/bin/cat /tmp/attach
/bin/echo attach_end
"""
with tempfile.TemporaryDirectory() as tmp:
    volume = Path(tmp) / "prof.ustar"
    events = Path(tmp) / "uart.events"
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit\n")
                      + "".join(f"{step} tick 1000\n" for step in range(50000, 720000000, 50000)))
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as disk:
        directory = tarfile.TarInfo("bin")
        directory.type, directory.mode = tarfile.DIRTYPE, 0o755
        disk.addfile(directory)
        for name in ("bpfprof", "profile-hot", "profile-latency", "sh", "cat", "echo"):
            path = Path(binaries) / name
            if name in ("profile-hot", "profile-latency"):
                path = Path(binaries) / "examples" / name
            entry = disk.gettarinfo(path, arcname=f"bin/{name}")
            entry.mode = 0o755
            with path.open("rb") as source:
                disk.addfile(entry, source)
        for name, data in [("checks", script), ("timing-checks", TIMING_SCRIPT), ("data", b"profile-data\n")]:
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), 0o644
            disk.addfile(entry, io.BytesIO(data))
    # When all guest tasks sleep, only a clock independent of retired instructions
    # can wake them. Exercise native sleep and a blocked pipe on the live board.
    timing = subprocess.run([emulator, "run", image, "720000000", "--ram-mib", "32",
                             "--disk-ro", volume, "--console"], input=b"sh /timing-checks\nexit\n",
                            capture_output=True, timeout=300)
    timing_report = timing.stdout.decode(errors="replace")
    print(timing_report, end="", flush=True)
    assert timing.returncode == 0, timing.stderr
    check_timing(timing_report.split("timing_start\n", 1)[1].split("timing_end\n", 1)[0])
    result = subprocess.run([emulator, "run", image, "720000000", "--ram-mib", "32",
                             "--disk-ro", volume, "--events", events], capture_output=True, timeout=300)
    report = result.stdout.decode(errors="replace")
    print(report, end="", flush=True)
    assert result.returncode == 0, result.stderr
    assert "first=0\nsecond=0\n" in report and "exit=37\n" in report
    report, streaming = report.split("stream_begin\n", 1)
    stream, attached = streaming.split("stream_end\n", 1)
    assert "stream_exit=37" in stream and "bpfprof: live PID " in stream, stream
    final = stream.rsplit("bpfprof: PID ", 1)[1]
    pid, captured = map(int, re.match(r"(\d+), cpu_samples (\d+)", final).groups())
    # This fixed tick replay used to retain 71 samples with one IPC per record.
    # Keep headroom from the batched reader's observed 132 samples.
    assert captured >= 100, final
    threads = final.split("SAMPLES PID TID IMAGE ROOT;...;LEAF\n", 1)[1].split("USER_US PID", 1)[0]
    hot = [(int(n), int(p), int(t)) for n, p, t in
           re.findall(r"^(\d+) (\d+) (\d+) [^\n]*profile_hot_leaf$", threads, re.M)]
    assert len({t for _, p, t in hot if p == pid}) >= 2, hot
    assert any(p != pid for _, p, _ in hot), hot
    assert "attach_exit=0" in attached and "target_exit=37" in attached, attached
    assert re.search(r"cpu_samples [1-9]\d*", attached) and "profile_hot_leaf" in attached, attached
    assert report.count("profile-data\n") == 3
    profiles = re.findall(r"bpfprof: PID (\d+), guest POSIX requests\nCOUNT OPERATION\n((?:\d+ \w+ \(\d+\)\n)+)", report)
    assert len(profiles) == 2 and profiles[0][0] != profiles[1][0], profiles
    timings = re.findall(r"elapsed_us (\d+)  user_us (\d+)  system_us (\d+)", report)
    assert len(timings) >= 2 and all(int(wall) > 0 and int(user) + int(system) > 0
                                     for wall, user, system in timings), timings
    reads = []
    for _, rows in profiles:
        counts = [int(row.split()[0]) for row in rows.splitlines()]
        assert counts == sorted(counts, reverse=True)
        reads.append(sum(int(count) for count in re.findall(r"^(\d+) (?:READ|READ_BUFFER|READ_VECTOR) ", rows, re.M)))
    assert 0 < reads[0] < reads[1], reads
    assert "cpu_exit=37\n" in report
    samples, lost = map(int, re.search(r"cpu_samples (\d+) dropped (\d+)", report).groups())
    assert samples > 0, (samples, lost)
    times, rest = report.split("SAMPLED_USER_US FUNCTION\n")[1].split("SAMPLED_USER_US ROOT;...;LEAF\n")
    stack_times, rest = rest.split("SELF_SAMPLES FUNCTION\n")
    functions, stacks = rest.split("STACK_SAMPLES ROOT;...;LEAF\n")
    def counts(rows):
        return [(int(n), name) for n, name in re.findall(r"^(\d+) ([^\n]+)$", rows, re.M)]
    assert any(n > 0 and name == "profile_hot_leaf" for n, name in counts(times)), times
    expected = "profile_hot_outer;profile_hot_middle;profile_hot_leaf"
    assert any(n > 0 and stack.endswith(expected) for n, stack in counts(stack_times)), stack_times
    assert sum(n for n, _ in counts(times)) == sum(n for n, _ in counts(stack_times))
    own = counts(functions)
    assert sum(count for count, name in own) == samples, own
    leaf = next(count for count, name in own if name == "profile_hot_leaf")
    assert leaf > samples / 2, own
    callchains = counts(stacks)
    assert sum(count for count, name in callchains) == samples, callchains
    assert any(stack.endswith(expected)
               for count, stack in callchains if count > 0), callchains
print("eBPF application profiler passed")
