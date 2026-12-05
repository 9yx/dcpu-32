#!/usr/bin/env python3
"""Compare interpreter and block-cache CLI runs on a saved profile-transfer fixture."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import resource
import statistics
import subprocess
import time


SCENARIOS = {
    "wc": ("train", b"$ wc -l /data\n1048576 /data\n$ exit\nconsole: stopped\n"),
    "cksum": ("holdout", b"$ cksum /data\n95167439 8388608 /data\n$ exit\nconsole: stopped\n"),
}


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(argv, transcript, counts):
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    start = time.perf_counter_ns()
    proc = subprocess.run(argv, capture_output=True, check=True)
    wall_ns = time.perf_counter_ns() - start
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    found = re.fullmatch(rb"Halted steps=(\d+) retired=(\d+) PC=0x[0-9a-f]+ A=0x[0-9a-f]+ cause=0x[0-9a-f]+ badaddr=0x[0-9a-f]+\n", proc.stderr)
    if proc.stdout != transcript or not found or tuple(map(int, found.groups())) != counts:
        raise ValueError(f"Unexpected execution result: {proc.stdout!r} {proc.stderr!r}")
    cpu_ns = round(1e9 * ((after.ru_utime - before.ru_utime) + (after.ru_stime - before.ru_stime)))
    return {"wall_ns": wall_ns, "cpu_ns": cpu_ns, "state": proc.stderr.decode().strip()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("emulator", type=Path)
    parser.add_argument("scenario", choices=SCENARIOS)
    parser.add_argument("output", type=Path, help="new JSONL results file")
    parser.add_argument("--cpu", required=True, type=int)
    args = parser.parse_args()
    os.sched_setaffinity(0, {args.cpu})
    kind, transcript = SCENARIOS[args.scenario]
    manifest = json.loads((args.fixture / "manifest.json").read_text())
    image, disk, events = (args.fixture / s for s in ("shell.bin", "disk.ustar", kind + ".events"))
    argv = [str(args.emulator.resolve()), "run", str(image), "4000000000", "--ram-mib", "16",
            "--disk-ro", str(disk), "--events", str(events)]
    counts = tuple(manifest["runs"][kind][k] for k in ("steps", "retired"))
    hashes = {p.name: sha(p) for p in (args.emulator, disk, image, events)}
    for path in (disk, image):
        if hashes[path.name] != manifest["sha256"][path.name]:
            raise ValueError(f"Fixture changed: {path}")
    with args.output.open("x", buffering=1) as out:
        def save(row):
            print(json.dumps(row, separators=(",", ":")), file=out)

        policy = Path(f"/sys/devices/system/cpu/cpu{args.cpu}/cpufreq")
        save({"command": argv, "hashes": hashes, "logical_cpu": args.cpu, "host": platform.platform(),
              "model": next(line.partition(":")[2].strip() for line in Path("/proc/cpuinfo").read_text().splitlines() if line.startswith("model name")),
              "governor": (policy / "scaling_governor").read_text().strip() if policy.exists() else None,
              "steps": counts[0], "retired": counts[1]})
        expected_state = None
        for series in ("candidate", "control1", "control2"):
            pairs = []
            for i in range(18):
                pair = {}
                for label in (("base", "candidate") if i % 2 == 0 else ("candidate", "base")):
                    block = series == "candidate" and label == "candidate"
                    result = run(argv + (["--block-cache"] if block else []), transcript, counts)
                    state = result.pop("state")
                    if expected_state is None:
                        expected_state = state
                    if state != expected_state:
                        raise ValueError(f"Final architectural state changed: {state}, expected {expected_state}")
                    pair[label] = result
                save({"series": series, "pair": i + 1, "warmup": i < 3, "runs": pair})
                if i >= 3:
                    pairs.append(pair)
            ratios = {metric: statistics.median(p["candidate"][metric] / p["base"][metric] for p in pairs)
                      for metric in ("wall_ns", "cpu_ns")}
            save({"series": series, "median_ratio": ratios})
            print(args.scenario, series, ratios, flush=True)
        if hashes[args.emulator.name] != sha(args.emulator):
            raise ValueError("Measured executable changed during the experiment")


if __name__ == "__main__":
    main()
