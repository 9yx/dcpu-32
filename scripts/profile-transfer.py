#!/usr/bin/env python3
"""Measure reuse of the wc training profile on independently booted 9P guests."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import re
from shutil import copyfile
import subprocess
import tarfile


ROOT = Path(__file__).resolve().parents[1]
OS_TARGET = ROOT / "target/os"
LIMIT = 4_000_000_000
LINES = 1_048_576


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def make_disk(path, programs, payload):
    with tarfile.open(path, "w", format=tarfile.USTAR_FORMAT) as tar:
        directory = tarfile.TarInfo("bin")
        directory.type = tarfile.DIRTYPE
        directory.mode = 0o755
        tar.addfile(directory)
        for name, data, mode in [
            *((f"bin/{p.name}", p.read_bytes(), 0o755) for p in programs),
            ("data", payload, 0o644),
        ]:
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = mode
            tar.addfile(info, io.BytesIO(data))


def run_checked(argv, state, expected_output):
    p = subprocess.run(argv, capture_output=True)
    stats = re.search(rb"^" + state.encode() + rb" steps=(\d+) retired=(\d+)\b", p.stderr, re.M)
    if (p.returncode == 0) != (state == "Halted") or stats is None or p.stdout != expected_output:
        raise RuntimeError(
            f"{argv[0]} expected {state} and {expected_output!r}, "
            f"got status={p.returncode} stdout={p.stdout!r} stderr={p.stderr!r}"
        )
    return tuple(map(int, stats.groups()))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory for inputs, profiles and results")
    parser.add_argument("--bins", type=Path, default=OS_TARGET / "dcpu32-unknown-none-elf/release")
    parser.add_argument("--image-tool", type=Path, default=OS_TARGET / "release/os-image")
    parser.add_argument("--emulator", type=Path, default=ROOT / "target/release/dcpu32")
    parser.add_argument("--profiler", type=Path, default=ROOT / "target/release/examples/block-profile")
    args = parser.parse_args()
    out = args.output
    out.mkdir(parents=True, exist_ok=False)
    elfs = out / "elf"
    elfs.mkdir()
    guest = []
    for name in ("microkernel", "sh", "posix-server-9p", "archive-server", "wc", "cksum"):
        guest.append(Path(copyfile(args.bins / name, elfs / name)))
    kernel, sh, posix, archive, wc, cksum = guest
    image, disk = out / "shell.bin", out / "disk.ustar"
    subprocess.run([args.image_tool, kernel, sh, posix, image, "--archive", archive, "--env", "HOME=/root"], check=True)
    payload = b"abcdefg\n" * LINES
    make_disk(disk, [wc, cksum], payload)
    checksum = subprocess.run(["cksum"], input=payload, capture_output=True, check=True).stdout.strip()
    base = [args.emulator, "run", image, str(LIMIT), "--disk-ro", disk, "--ram-mib", "16"]
    boot_steps, boot_retired = run_checked(base, "Waiting", b"$ ")
    print(f"boot steps={boot_steps} retired={boot_retired}", flush=True)

    profiles = {}
    counts = {}
    for run, command, expected in [
        ("train", "wc -l /data", f"{LINES} /data".encode()),
        ("repeat", "wc -l /data", f"{LINES} /data".encode()),
        ("holdout", "cksum /data", checksum + b" /data"),
    ]:
        shell_input = command.encode() + b"\nexit\n"
        transcript = b"$ " + command.encode() + b"\n" + expected + b"\n$ exit\nconsole: stopped\n"
        commands, events = out / f"{run}.input", out / f"{run}.events"
        commands.write_bytes(shell_input)
        events.write_text("".join(f"{boot_steps} rx {byte}\n" for byte in shell_input))
        oracle = run_checked([*base, "--events", events], "Halted", transcript)
        print(f"{run}: reference steps={oracle[0]} retired={oracle[1]}", flush=True)
        profiles[run] = out / f"{run}.tsv"
        measured = run_checked([args.profiler, image, disk, str(boot_steps), commands, profiles[run]], "Halted", transcript)
        if measured != oracle:
            raise RuntimeError(f"{run}: reference counts {oracle}, profiling counts {measured}")
        counts[run] = dict(steps=oracle[0], retired=oracle[1])
    artifacts = [kernel, sh, posix, archive, wc, cksum, image, disk, args.emulator, args.profiler]
    manifest = dict(sha256={p.name: sha(p) for p in artifacts}, boot=dict(steps=boot_steps, retired=boot_retired), runs=counts)
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")

    from profile_blocks import analyze
    results = analyze(profiles, kernel, [sh, posix, archive, wc, cksum], out)
    for run, phases in results.items():
        retired = phases["work"]["retired"] + phases["boot"]["retired"]
        if phases["boot"]["retired"] != boot_retired or retired != counts[run]["retired"]:
            raise RuntimeError(f"{run}: phase totals disagree with the ordinary emulator")
        for phase, row in phases.items():
            percentages = " ".join(
                f"top-{n}={100 * count / row['retired']:.2f}%"
                for n, count in row["covered_instructions"].items()
            )
            print(f"{run} {phase} retired={row['retired']} {percentages}")


if __name__ == "__main__":
    main()
