"""Boot the tablet Image with a synthetic FDT and inspect physical RAM."""
from pathlib import Path
import hashlib
import re
import subprocess
import sys
import tempfile
import time

SPLASH = 0x5C000000 - 0x40000000
FONT = Path("../../../crates/hgc/assets/mda9.f14").read_bytes()
DTS = """ /dts-v1/;
/ {
    compatible = "qcom,khaje";
    qcom,msm-id = <518 0x10000>;
    #address-cells = <2>;
    #size-cells = <2>;
    soc {
        #address-cells = <1>;
        #size-cells = <1>;
        qcom,spmi@1c40000 {
            compatible = "qcom,spmi-pmic-arb";
            reg = <0x1c40000 0x1100 0x1e00000 0x2000000 0x3e00000 0x100000>;
            qcom,ee = <0>;
        };
        spi@4a80000 {
            reg = <0x4a80000 0x4000>;
            #address-cells = <1>;
            #size-cells = <0>;
            himax_ts@0 { reg = <0>; himax,display-coords = <0 1200 0 2000>; };
        };
    };
    memory@40000000 { device_type = "memory"; reg = <0 0x40000000 0 0x20000000>; };
    reserved-memory {
        #address-cells = <2>;
        #size-cells = <2>;
        ranges;
        cont_splash_region@5c000000 { reg = <0 0x5c000000 0 0xf00000>; };
    };
};
"""


PROCESS_DTS = DTS.replace("    soc {", """
    cpus {
        #address-cells = <1>;
        #size-cells = <0>;
        @CPUS@
    };
    psci { compatible = "arm,psci-0.2"; method = "hvc"; };
    intc: interrupt-controller@8000000 {
        compatible = "arm,gic-v3";
        interrupt-controller;
        #interrupt-cells = <3>;
        #address-cells = <0>;
        reg = <0 0x08000000 0 0x10000 0 0x080a0000 0 0xf60000>;
    };
    timer {
        compatible = "arm,armv8-timer";
        interrupt-parent = <&intc>;
        interrupts = <1 13 4>, <1 14 4>, <1 11 4>, <1 10 4>;
    };
    soc {""")


def expected(scripted, second, board=False, history=None, probe=None):
    data = bytearray(b"\x18\x18\x18\xff" * (1200 * 2000))
    data.extend(bytes(0xf00000 - len(data)))
    lines = [b"DCPU-32   ARM64", b"EL0 IPC 41 -> 42 OK", b"POSIX / 9P2000.L", b"",
             b"UP     00:00:0%d" % second, b"RTC    12:34:56" if scripted else b"Keys unavailable",
             b"VOL +/-  select", b"POWER    run", b"", b"> uname"]
    if board:
        lines[8] = b"USB power off"
    if scripted:
        lines[3] = b"BREAK STEP OK"
        lines[8] = b"USB no device tree"
        lines[9:] = [b"1129056003 11 /tmp/test", b"> echo 123456789012345", b"123456789012345", b"> uname"]
        lines.extend([b"DCPU-32 aarch64", b"> usb", b"USB status above", b"> help",
                      b"uname uptime help usb", b"echo TEXT ls cat rm", b"put NAME TEXT gpi files", b"> help"])
    if history is not None:
        lines[9:] = history
    if probe == "--irq-fault":
        lines = [lines[0], b"KERNEL VECTOR 09 IRQ", b"MPIDR 0000000080000000",
                 b"SPSR  0000000000000000", b"ELR   0000000000000000", b"INTID 0000000000000039"]
    elif probe == "--vector":
        lines = [lines[0], b"KERNEL VECTOR 04 SYNC", b"MPIDR 0000000080000000",
                 b"ESR   00000000F2000321"]
    elif probe:
        marker = 'panic!("QEMU panic probe")' if probe == "--panic" else "crate::fault();"
        path = Path("tb128fu/mod.rs")
        line = next(i for i, s in enumerate(path.read_text().splitlines(), 1)
                    if marker in s)
        lines = [lines[0], b"KERNEL PANIC" if probe == "--panic" else b"KERNEL FAULT", b"arch/arm64/tb128fu/mod.rs"[-24:],
                 b"LINE %010d" % line, b"LAST EXCEPTION"]
    for row, text in enumerate(lines):
        for i, char in enumerate(text):
            for y in range(14):
                bits = FONT[14 * char + y]
                for x in range(9):
                    pixel = b"\xff" * 4 if bits & (128 >> x) else b"\x18\x18\x18\xff"
                    for dy in range(5):
                        offset = ((96 + 86 * row + 5 * y + dy) * 1200 + 80 + 45 * i + 5 * x) * 4
                        data[offset:offset + 20] = pixel * 5
    return data[:(96 + len(lines) * 86) * 1200 * 4] if probe else data


def check_panel(ram):
    # Reviewed BGRA pixels for the scripted terminal sequence. Include the
    # two side margins in the bounds check, independent of the GPI palette.
    empty = "6945c5c38b07319905529fa73b1b49f3f8a36df2b03dc0f2b57e07ce7374b86e"
    # Without a USB node the terminal grows back into the former panel,
    # placing the next prompt on row 14 after the status reply.
    closed = expected(True, 6, history=[
        b"OK", b"> gpi", b"GPI /tmp", b"> usb", b"USB status above", b"> help",
    ])
    closed_pixels = b"".join(closed[y*4800+240:y*4800+4560] for y in range(1290, 1890))
    second_file = "aee5d6dc09de204050824cbb55a1f81e6867ebb9d50aa8e27cc7abd923069927"
    first_file = "78116fa28230d7d3e48eb108cdd037e199c7f7a685adad46cbd49a3fbcf4c1ed"
    preview = "bd4a266ca38a63f3f5fa2963d2145dd36497ce4d084e3715f1e0843a2d334422"
    states = [
        ("empty", empty),
        ("notes.txt", "d3a4e2d7fb2bb7a64ca45b27e4002a99d440608e742411c3c29c70c6566c9fed"),
        ("removed", empty),
        ("16 files", "17532e677399948eb09a806f1af35d3e1dc8066e54d7ef3790c4b60bb57519c8"),
        ("closed", hashlib.sha256(closed_pixels).hexdigest()),
        ("first file", first_file),
        ("second file", second_file),
        ("report-01.txt preview", preview),
        ("back to second file", second_file),
        ("up to first file", first_file),
        ("tap second file", preview),
        ("tap Back", second_file),
    ]
    margin = b"\x18\x18\x18\xff" * 60
    start_text = (96 + 9 * 86) * 4800
    end_text = 1290 * 4800
    history = expected(True, 5, history=[
        b"> rm notes.txt", b"OK", b"> gpi", b"GPI /tmp", b"> help",
    ])[start_text:end_text]
    with ram.open("rb") as f:
        for state, wanted in states:
            # A traced SMP guest may take several host seconds to render
            # one scripted step. Still require every reviewed frame in order.
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                time.sleep(0.06)
                f.seek(SPLASH + 1290 * 4800)
                data = memoryview(f.read(600 * 4800))
                digest = hashlib.sha256()
                for start in range(0, len(data), 4800):
                    row = data[start:start+4800]
                    if row[:240] != margin or row[-240:] != margin:
                        raise RuntimeError("GPI panel changed the screen margins")
                    digest.update(row[240:-240])
                if digest.hexdigest() == wanted:
                    if state == "16 files":
                        f.seek(SPLASH + start_text)
                        if f.read(len(history)) != history:
                            continue
                    break
            else:
                raise RuntimeError(f"GPI mismatch for {state}, got {digest.hexdigest()}")
    print("GPI /tmp panel verified through create, delete, full directory, close, selection, preview and back")


def check_wakes(log, cpus):
    sent, received, completed = ([0] * cpus for _ in range(3))
    grouped = partial = 0
    for targets in re.findall(r"gicv3_icc_generate_sgi .*generating SGI 1 IRM 0 .*targetlist (0x[0-9a-f]+)", log):
        mask = int(targets, 16)
        if not mask or mask >= 1 << cpus or mask & 1:
            raise RuntimeError(f"Invalid worker wake mask {targets}")
        if mask == (1 << cpus) - 2:
            grouped += 1
        elif mask & (mask - 1):
            partial += 1
        for cpu in range(1, cpus):
            sent[cpu] += (mask >> cpu) & 1
    for kind, cpu in re.findall(r"gicv3_icc_(iar1_read|eoir_write) .*cpu (0x[0-9a-f]+) value 0x1\b", log):
        (received if kind == "iar1_read" else completed)[int(cpu, 16)] += 1
    if sent != received or sent != completed or any(n < 2 for n in sent[1:]):
        raise RuntimeError(f"Worker wake mismatch: {sent=} {received=} {completed=}")
    if cpus > 1 and not grouped:
        raise RuntimeError("No independent group wake observed")
    if cpus >= 4 and not partial:
        raise RuntimeError("No independent subset wake observed")
    print(f"{cpus}-CPU worker SGI delivery and EOI verified {sent} {grouped=} {partial=}")


def run(qemu, image, tree, valid, el2=False, scripted=False, board=False, process=False, probe=None, cpus=1):
    with tempfile.TemporaryDirectory() as work:
        ram = Path(work) / "ram"
        machine = "virt,memory-backend=mem" + (",virtualization=on" if el2 else "")
        if process or probe:
            machine += ",gic-version=3"
        command = [qemu, "-machine", machine, "-cpu", "cortex-a53",
                   "-object", f"memory-backend-file,id=mem,size=512M,mem-path={ram},share=on",
                   "-m", "512M", "-nodefaults", "-display", "none", "-kernel", image, "-dtb", tree]
        if process:
            trace = Path(image).parent / ("process-irq.log" if cpus == 1 else f"process-smp-{cpus}.log")
            command.extend(["-smp", str(cpus), "-d", "int,trace:gicv3_icc_iar1_read,trace:gicv3_icc_eoir_write,trace:gicv3_icc_generate_sgi", "-D", str(trace)])
        if scripted:
            package = Path(image).parents[1] / "apps.pkg"
            command.extend(["-device", f"loader,file={package},addr=0x42600000,force-raw=on"])
        with subprocess.Popen(command) as proc:
            try:
                # Process images run the signed ELF suite before the first
                # scripted input. Keep the two framebuffer comparisons exact.
                deadline = time.monotonic() + (20 if process else 6)
                for second in ([0] if probe else [0, 1] if valid else [None]):
                    wanted = expected(scripted, second, board, probe=probe) if valid else bytes(0xf00000)
                    while time.monotonic() < deadline:
                        if proc.poll() is not None:
                            raise RuntimeError("guest exited unexpectedly")
                        time.sleep(0.05)
                        if ram.exists() and valid:
                            with ram.open("rb") as f:
                                f.seek(SPLASH)
                                if f.read(len(wanted)) == wanted:
                                    break
                    else:
                        if valid:
                            raise RuntimeError(f"unexpected console at second {second} for {tree}")
                        with ram.open("rb") as f:
                            for address in (SPLASH - 0x1000000, SPLASH):
                                f.seek(address)
                                if f.read(len(wanted)) != wanted:
                                    raise RuntimeError("unapproved address modified")
                if scripted:
                    check_panel(ram)
                result = "splash untouched"
                if valid:
                    result = "buttons and commands" if scripted else "IPC, POSIX console and uptime"
                if probe:
                    result = f"{probe} diagnostic verified"
                print(f"{tree} EL{2 if el2 else 1}: {result}")
            finally:
                proc.terminate()
        if process:
            log = trace.read_text()
            check_wakes(log, cpus)
            interrupts = re.findall(
                r"Taking exception 5 \[IRQ\] on CPU (\d+)\n.*from EL0 to EL1\n.*\n.*with ELR (0x[0-9a-f]+)",
                log)
            hits = [0] * cpus
            for cpu, pc in interrupts:
                if 0x42000000 <= int(pc, 16) < 0x42200000:
                    hits[int(cpu)] += 1
            if cpus == 1 and hits[0] < 2:
                raise RuntimeError(f"Expected timer preemption in application code, got {hits} IRQs")
            if cpus > 1 and not all(hits[1:]):
                raise RuntimeError(f"Expected application IRQs on every worker, got {hits}")
            print(f"{cpus}-CPU fork overlap and private data verified with application IRQs {hits}")


if __name__ == "__main__":
    qemu, image, *references = sys.argv[1:]
    with tempfile.TemporaryDirectory() as work:
        for name, source in [("valid", DTS), ("wrong", DTS.replace("0x5c000000", "0x5b000000"))]:
            tree = Path(work) / (name + ".dtb")
            diagnostic = references in (["--panic"], ["--fault"], ["--vector"], ["--irq-fault"])
            cpus = {("--process",): 1, ("--process-smp",): 4, ("--process-eight",): 8}.get(tuple(references))
            if diagnostic or cpus:
                nodes = [f'cpu@{cpu} {{ device_type = "cpu"; reg = <{cpu}>; enable-method = "psci"; }};'
                         for cpu in range(cpus or 1)]
                source = PROCESS_DTS.replace("@CPUS@", "\n".join(nodes))
            subprocess.run(["dtc", "-I", "dts", "-O", "dtb", "-o", tree], input=source.encode(), check=True)
            if diagnostic:
                run(qemu, image, tree, True, probe=references[0])
                sys.exit(0)
            if cpus:
                run(qemu, image, tree, True, scripted=True, process=True, cpus=cpus)
                sys.exit(0)
            if references == ["--scripted"]:
                run(qemu, image, tree, True, scripted=True)
                sys.exit(0)
            run(qemu, image, tree, name == "valid")
            if name == "valid":
                run(qemu, image, tree, True, el2=True)
    for tree in references:
        run(qemu, image, tree, True, board=True)
