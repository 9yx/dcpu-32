"""Boot the tablet Image with a synthetic FDT and inspect physical RAM."""
from pathlib import Path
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


def expected(scripted, second, board=False):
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
        lines[9:] = [b"> echo 123456789012345", b"123456789012345", b"> uname"]
        lines.extend([b"DCPU-32 aarch64", b"> usb", b"USB status above", b"> help",
                      b"uname uptime help usb", b"echo TEXT ls cat rm", b"put NAME TEXT", b"> help"])
    for row, text in enumerate(lines):
        for i, char in enumerate(text):
            for y in range(14):
                bits = FONT[14 * char + y]
                for x in range(9):
                    pixel = b"\xff" * 4 if bits & (128 >> x) else b"\x18\x18\x18\xff"
                    for dy in range(5):
                        offset = ((96 + 86 * row + 5 * y + dy) * 1200 + 80 + 45 * i + 5 * x) * 4
                        data[offset:offset + 20] = pixel * 5
    return data


def run(qemu, image, tree, valid, el2=False, scripted=False, board=False):
    with tempfile.TemporaryDirectory() as work:
        ram = Path(work) / "ram"
        machine = "virt,memory-backend=mem" + (",virtualization=on" if el2 else "")
        command = [qemu, "-machine", machine, "-cpu", "cortex-a53",
                   "-object", f"memory-backend-file,id=mem,size=512M,mem-path={ram},share=on",
                   "-m", "512M", "-nodefaults", "-display", "none", "-kernel", image, "-dtb", tree]
        with subprocess.Popen(command) as proc:
            try:
                deadline = time.monotonic() + 6
                for second in ([0, 1] if valid else [None]):
                    wanted = expected(scripted, second, board) if valid else bytes(0xf00000)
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
                result = "splash untouched"
                if valid:
                    result = "buttons and commands" if scripted else "IPC, POSIX console and uptime"
                print(f"{tree} EL{2 if el2 else 1}: {result}")
            finally:
                proc.terminate()


if __name__ == "__main__":
    qemu, image, *references = sys.argv[1:]
    with tempfile.TemporaryDirectory() as work:
        for name, source in [("valid", DTS), ("wrong", DTS.replace("0x5c000000", "0x5b000000"))]:
            tree = Path(work) / (name + ".dtb")
            subprocess.run(["dtc", "-I", "dts", "-O", "dtb", "-o", tree], input=source.encode(), check=True)
            if references == ["--scripted"]:
                run(qemu, image, tree, True, scripted=True)
                sys.exit(0)
            run(qemu, image, tree, name == "valid")
            if name == "valid":
                run(qemu, image, tree, True, el2=True)
    for tree in references:
        run(qemu, image, tree, True, board=True)
