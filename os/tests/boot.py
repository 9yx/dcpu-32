"""Boot production and fault-test images through the public CLI."""
import subprocess
import sys

emulator, system, isolation = sys.argv[1:]
step_limit = "5000000"
for image, output in [(system, b"microkernel: init\nEBADF ok\nconsole: stopped\n"),
                      (isolation, b"probe: ready\nconsole: stopped\n")]:
    for flags in ([], ["--no-cache"]):
        run = subprocess.run([emulator, "run", image, step_limit, "--ram-mib", "32", *flags],
                             capture_output=True, check=True)
        if run.stdout != output or b"Halted " not in run.stderr:
            sys.exit(f"{image} {flags}: {run.stdout!r}, {run.stderr!r}")

# CPU trace records post-step mode, CSR state and the hardware trap address.
# Identify actual U -> K transitions, not stale CSRs on later supervisor steps.
def traps(image):
    raw = subprocess.check_output([emulator, "trace", image, step_limit, "--ram-mib", "32"])
    in_user = False
    history = []
    for line in raw.splitlines():
        fields = [int(word) for word in line.split()]
        kernel = bool(fields[1])
        if kernel and in_user:
            history.append((fields[23], fields[24], fields[25], fields[26]))
        in_user = not kernel
    return history

for image in (system, isolation):
    history = traps(image)
    spaces = {(root, asid) for _, _, root, asid in history}
    if len({r for r, _ in spaces}) != 2 or len({a for _, a in spaces}) != 2:
        sys.exit("expected two distinct roots and ASIDs")
    faults = [t for t in history if t[0] != 1]
    if image == system:
        if faults:
            sys.exit(f"unexpected system faults: {faults}")
    elif len(faults) != 1 or faults[0][:2] != (9, 0xffff2004) or history[-1][2:] == faults[0][2:]:
        sys.exit(f"expected only client PageWrite, then a surviving server syscall: {history}")
print("Cold boot, two address spaces, console IPC and isolated user page fault passed")
