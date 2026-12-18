"""Build individual guest binaries and install them over paired USB."""
from concurrent.futures import ThreadPoolExecutor
import ctypes
import hmac
from pathlib import Path
import subprocess
import sys
import time

from usb_debug import Control, OUT, connect, transfer, run_line

BLOCK = 2048
HERE = Path(__file__).resolve().parent
COMMANDS = (HERE / "commands.txt").read_text().split()
LIBRARIES = ["libtable.so", "libcrc.so", "libtls.so"]
COMMANDS.extend(["dltest", "proctest", "execprobe"])
ARTIFACTS = LIBRARIES + COMMANDS
OPTIONAL = ["stdprobe", "adrenofw"]
FIXTURES = "pmcpl env xargs execprobe proctest dltest libtls.so libtable.so libcrc.so cksum cmp echo false grep mkdir rmdir sync true unlink".split()


def package(image, key, generation, name):
    if not 4096 < len(image) <= 0x200000 - 56 or len(key) != 32 or name not in ARTIFACTS + OPTIONAL:
        raise ValueError("Invalid executable, command or key size")
    body = (image + bytes(-(len(image) + 56) % BLOCK) + name.encode().ljust(16, b"\0")
            + generation.to_bytes(8, "little"))
    return body + hmac.digest(key, b"DC32-ARM64-ELF-v1" + body, "sha256")


def build(root, names):
    target = "aarch64-unknown-none-softfloat"
    release = root / "user" / target / "release"
    key = (root / "monitor.key").read_bytes()
    (root / "bin").mkdir(exist_ok=True)

    scripts = HERE / "../../user/arm64"
    if set(names).intersection([*LIBRARIES, "cksum"]):
        host = Path(subprocess.check_output(["rustc", "--print", "target-libdir"], text=True).strip())
        required = set(names)
        if "cksum" in required:
            required.add("libcrc.so")
        if "libcrc.so" in required:
            required.add("libtable.so")
        for name in LIBRARIES:
            if name not in required:
                continue
            stem = Path(name).stem
            obj = root / (stem + ".o")
            shared = root / name
            inputs = [root / "libtable.so"] if name == "libcrc.so" else []
            subprocess.run(["rustc", "--edition", "2021", "--target", target, "--crate-type=lib",
                            "--emit=obj", "-Crelocation-model=pic", "-Copt-level=s", "-Cpanic=abort",
                            scripts / "libtls.rs" if name == "libtls.so" else
                            HERE / f"../../programs/src/bin/cksum/{stem}.rs", "-o", obj], check=True)
            subprocess.run([host.parent / "bin/rust-lld", "-flavor", "gnu", "-shared", "-z", "defs",
                            "--hash-style=sysv", f"--soname={name}", "-z", "max-page-size=4096",
                            "-T", scripts / "dynamic.ld", obj, *inputs, "-o", shared], check=True)
            if name in names:
                (root / "bin" / name).write_bytes(package(shared.read_bytes(), key, time.time_ns(), name))

    def compile_one(name):
        if name in LIBRARIES:
            return root / "bin" / name
        link = [f"-Clink-arg=-T{scripts}/apps.ld"]
        if name == "cksum":
            link = [f"-Clink-arg=-T{scripts}/dynamic.ld", "-Clink-arg=-eapp_main",
                    "-Clink-arg=--hash-style=sysv", f"-Clink-arg={root}/libcrc.so"]
        output = root / "bin" / name
        subprocess.run(["rustc", "--edition", "2021", "--target", target, "-Copt-level=s",
                        "-Cpanic=abort", "-Cstrip=symbols", "-Clink-arg=-zmax-page-size=4096",
                        *link,
                        "--extern", f"dcpu32_gpi={release}/libdcpu32_gpi.rlib",
                        "--extern", f"dcpu32_programs={release}/libdcpu32_programs.rlib",
                        "--extern", f"dcpu32_collation={release}/libdcpu32_collation.rlib",
                        "--extern", f"num_bigint={release}/libnum_bigint.rlib",
                        "--extern", f"miniz_oxide={release}/libminiz_oxide.rlib",
                        "--extern", f"dcpu32_user={release}/libdcpu32_user.rlib",
                        "-L", f"dependency={root}/user/release/deps",
                        "-L", f"dependency={release}/deps", "--crate-name", "app_" + name.replace("-", "_"),
                        scripts / (name + ".rs") if name in ("dltest", "proctest", "execprobe") else
                        HERE / f"../../programs/src/pm_apps/{name}.rs" if name in ("pmcpl", "pmexec", "pmfile", "pmshell", "pmspool") else
                        HERE / f"../../programs/src/generators/{name}_main.rs" if name in ("lex", "yacc") else
                        HERE / f"../../programs/src/{name}/main.rs" if name in ("awk", "m4") else
                        HERE / f"../../programs/src/bin/{name}.rs", "-o", output], check=True)
        output.write_bytes(package(output.read_bytes(), key, time.time_ns(), name))
        return output

    with ThreadPoolExecutor(max_workers=2) as pool:
        return list(pool.map(compile_one, names))


def build_std(source, *, fixture=False, name="stdprobe"):
    """Compile the supplied Rust binary as an optional signed diagnostic."""
    root = HERE.parents[2]
    base = root / "target/guest-std/applications"
    target = "aarch64-unknown-none-softfloat"
    release = OUT / "user" / target / "release"
    port = base / ("libfixture.a" if fixture else "libport.a")
    mode = ["--cfg", "guest_std_probe"] if fixture else []
    subprocess.run(["rustc", "--edition=2021", "--target", target, "-Copt-level=s",
                    "-Cpanic=abort", "--crate-type=staticlib",
                    "--extern", f"dcpu32_user={release}/libdcpu32_user.rlib",
                    "--extern", f"dcpu32_programs={release}/libdcpu32_programs.rlib",
                    "-L", f"dependency={release}/deps",
                    "-L", f"dependency={OUT}/user/release/deps",
                    *mode, root / "os/user/guest-std/port.rs", "-o", port], check=True)
    compiler = root / "target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
    runtime = base / ("libfixture_rt.rlib" if fixture else "libtablet_rt.rlib")
    flags = [compiler, "--sysroot", base / "sysroot", "--target", target,
             "--edition=2021", "-Copt-level=s", "-Cpanic=abort",
             "-Zunstable-options", "-Zcrate-attr=feature(restricted_std)"]
    subprocess.run([*flags, "--crate-name", "tablet_rt", "--crate-type=rlib",
                    root / "os/user/guest-std/app.rs", "-o", runtime], check=True)
    if fixture:
        # Never sign the test monitor or put it in the USB installation tree.
        subprocess.run([*flags, "--cfg", "app_fixture",
                        "--extern", f"force:tablet_rt={runtime}",
                        "-Clink-arg=--undefined=user_entry", f"-Clink-arg={port}",
                        f"-Clink-arg=-T{root}/os/user/arm64/console.ld",
                        source, "-o", base / (target + "-probe")], check=True)
        return
    elf = base / name
    subprocess.run([*flags, "--extern", f"force:tablet_rt={runtime}",
                    "-Clink-arg=--undefined=app_main", f"-Clink-arg={port}",
                    "-Cstrip=symbols", "-Clink-arg=-zmax-page-size=4096",
                    f"-Clink-arg=-T{root}/os/user/arm64/apps.ld", source, "-o", elf], check=True)
    key = (OUT / "monitor.key").read_bytes()
    (OUT / "bin").mkdir(exist_ok=True)
    (OUT / "bin" / name).write_bytes(package(elf.read_bytes(), key, time.time_ns(), name))


def upload(fd, data):
    if len(data) % BLOCK or not 4096 < len(data) <= 0x200000:
        raise ValueError("Invalid executable size")
    name = data[-56:-40].rstrip(b"\0").decode("ascii")
    if name not in ARTIFACTS + OPTIONAL:
        raise ValueError("Invalid command name")
    generation = str(int.from_bytes(data[-40:-32], "little"))
    for index in range(len(data) // BLOCK):
        chunk = ctypes.create_string_buffer(data[index * BLOCK:(index + 1) * BLOCK])
        if transfer(fd, Control(0x40, 0x5c, index, 0, BLOCK, 5000, ctypes.addressof(chunk))) != BLOCK:
            raise OSError("Short USB app transfer")
    if run_line(fd, "install-app") != "OK":
        raise RuntimeError("Executable was not installed")
    if run_line(fd, "app-id " + name) != generation:
        raise RuntimeError("Installed executable did not match upload")


if __name__ == "__main__":
    action, *args = sys.argv[1:]
    if action in ("build", "fixture"):
        root = Path(args.pop(0))
        names = FIXTURES if action == "fixture" else args
        if not names or not set(names) <= set(ARTIFACTS):
            raise SystemExit("Unknown command")
        outputs = build(root, names)
        if action == "fixture":
            blob = b"".join(p.stat().st_size.to_bytes(4, "little") + p.read_bytes() for p in outputs)
            if len(blob) + 4 > 0x200000:
                raise ValueError("QEMU fixture is too large")
            (root / "apps.pkg").write_bytes(blob + bytes(4))
    elif action == "fixture-std" and not args:
        build_std(HERE / "../../user/guest-std/probe.rs", fixture=True)
    elif action == "build-std" and len(args) == 1:
        build_std(Path(args[0]))
    elif action == "build-adreno" and not args:
        import os
        subprocess.run(["sha256sum", "-c", HERE / "adreno.sha256"],
                       cwd=os.environ["ADRENO_DIR"], check=True)
        build_std(HERE / "../../user/arm64/adreno_firmware.rs", name="adrenofw")
    elif action == "install" and set(args) <= set(ARTIFACTS + OPTIONAL):
        with connect() as port:
            for name in args or ARTIFACTS:
                print(name, flush=True)
                upload(port, (OUT / "bin" / name).read_bytes())
    else:
        raise SystemExit("Usage: apps.py install [command ...] | build-std SOURCE")
