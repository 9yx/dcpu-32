# Guest Rust std profiles

## Single-threaded base profile

[probe.rs](probe.rs) runs the same Rust program on DCPU-32 and on the
ARM64 tablet machine in QEMU. It allocates a string, creates a new file
in /tmp, writes more than one inline message, rewinds a duplicate and
reads the original descriptor. It removes the file and checks for
`ErrorKind::NotFound` before printing `guest std ok`.

Use the [DCPU-32 compiler](../../../tools/rustc-dcpu32/README.md) with its
LLVM plugin, LLVM_CONFIG and matching Rust 1.100 vendored source tree.
Set RUST_LIBRARY to the absolute path of the source tree's library directory
containing std, core and vendor. Use Cargo with build-std support, GNU patch,
Python 3 and the project compiler's shared libraries on the loader path.
For ARM64 also put rust-lld on PATH and install the
[tablet build tools](../../arch/arm64/README.md). Run from the repository root.

```sh
python3 tools/rustc-dcpu32/guest-std.py dc "$RUST_LIBRARY"
make -C os check-std
python3 tools/rustc-dcpu32/guest-std.py arm "$RUST_LIBRARY"
make -C os/arch/arm64 check-std
```

The [builder](../../../tools/rustc-dcpu32/guest-std.py) applies the
[platform patch](../../../tools/rustc-dcpu32/guest-std.patch) inside
target/guest-std. It uses Cargo's internal source override for this compiler
version. Keep the input tree immutable. Changing in-place sources requires a
fresh build directory. The private sysroot and [runtime](runtime.rs) share
a compiler-specific Rust ABI. Link both into a guest application and supply
the platform entry point. The kernel, system services and normal USB image
retain their existing no_std build.

Only use this sysroot in a single-threaded guest with no concurrent entry
from handlers or foreign threads. The patch selects single-threaded locks
and TLS even on targets whose compiler advertises threading. The runtime
supports allocation, basic descriptor I/O, opening, cloning, seeking and
removing files. Other std facilities such as process spawning, directory
iteration, metadata, networking, secure randomness and OS thread creation
remain unsupported. Errors come from individual POSIX replies. There is
no thread-local last OS error. Hash keys use the upstream unsupported
platform fallback.

The ARM64 probe uses the normal POSIX server and 9P exports. Its test
terminal writes to the reserved USB page for inspection by QEMU. **Keep
this image off physical devices.** Use the regular monitor for USB updates.

## Signed ARM64 applications

The application build has its own sysroot under
`target/guest-std/applications`. It links the normal Rust compiler entry
point to [app.rs](app.rs) and reuses the tablet argument and environment
adapter. [port.rs](port.rs) is a static library built with the normal
tablet compiler. Its private C ABI uses pointer-length pairs and integer
results so the compiler versions share no Rust object layouts. The
resulting two-segment ELF uses the running console's POSIX
server and 9P mounts. No kernel update or QEMU image is needed.

Use the compiler, matching vendored library and loader paths described
above. Keep the project's stage1 compiler libraries on LD_LIBRARY_PATH,
put rust-lld on PATH and set RUSTC_BOOTSTRAP=1 for the private compiler.
Use the paired host with its existing target/arm64/monitor.key.

```sh
python3 tools/rustc-dcpu32/guest-std.py arm "$RUST_LIBRARY" --applications
source target/arm64/env.sh
export RUSTC_BOOTSTRAP=1
export PATH="$PWD/target/arm64/tools/rust/lib/rustlib/x86_64-unknown-linux-gnu/bin:$PATH"
make -C os/arch/arm64 std-app check-std-app
cd os/arch/arm64
python3 -B apps.py install stdprobe
python3 -B usb_debug.py run 'stdprobe check'
python3 -B usb_debug.py run 'sh -c stdprobe check'
```

The check-std-app target uses the same private libstd and C ABI to
run the file and thread checks in QEMU. It never signs the test image or
puts it in the USB installation directory.

The [example](stdprobe.rs) uses an ordinary Rust main and returns an
ExitCode. Both commands should print `std main fs env time process threads ok`.
For a local experiment, pass `STD_SOURCE=/absolute/path/to/main.rs` to
`make std-app`. The output still occupies the optional stdprobe slot.
Restore the example before running check_apps.py. The regular apps
build and installation do not include this optional diagnostic.

This profile adds args and read-only environment snapshots, Instant,
SystemTime, directory creation and removal, rename, process IDs, exit,
Command::spawn/status with inherited streams and child wait/try_wait/kill.
As with the guest posix_spawnp interface a failed exec in a spawned child
can produce status 127. Redirection, captured output, changing the child's
working directory and networking remain unsupported.

[fs_check.rs](fs_check.rs) exercises metadata, permissions, set_len,
sync_data, sync_all, copy and read_dir. The client in [port.rs](port.rs)
uses POSIX and the usual 9P exports. Both sync methods use fsync.
DirEntry keeps its directory descriptor alive for fstatat even after a
rename. Creation time and timestamps before the Unix epoch are unavailable.

[threads.rs](threads.rs) schedules Rust threads cooperatively on one ARM64
execution context. The application patch uses the standard library's
key-based TLS and futex-based synchronization. [thread_check.rs](thread_check.rs)
covers spawn, join, scope, TLS destruction, contention and slot reuse.
The signed probe also checks a timed channel receive while a worker sleeps.

* Switch points include yield_now, sleep, join and blocking synchronization.
  CPU loops must yield. A blocking POSIX call stalls all workers. The runtime
  requires exclusive access to the allocator and POSIX buffer during calls.
* The main thread and up to seven workers share the process. Each worker
  uses at least 64 KiB of the 1 MiB heap. Use Builder::spawn to handle
  capacity errors. Stacks have no guard page. Avoid deep recursion and
  large stack locals. There are 127 TLS keys including libstd internals.
* This profile uses panic=abort. A panic or TLS key exhaustion terminates
  the application. Kernel preemption between workers and concurrent entry
  from foreign threads or signal handlers are unsupported.
