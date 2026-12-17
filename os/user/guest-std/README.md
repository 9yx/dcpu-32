# Single-threaded Rust std experiment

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
