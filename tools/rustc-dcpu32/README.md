English · [Русский](README.ru.md) · [简体中文](README.zh-Hans.md) · [日本語](README.ja.md)

<a id="rustc-для-dcpu-32"></a>

# rustc for DCPU-32

The port adds the built-in target `dcpu32-unknown-none-elf` to rustc 1.100.0. The external LLVM module 23.1.6 generates code directly inside rustc. The compiler defines `target_arch="dcpu32"`, little-endian, 32-bit pointers, `target_os="none"`, and a maximum atomic operation width of 32 bits. The `extern "C"` convention is described in [DCPU-32 ABI](../../docs/abi.md).

<a id="сборка-компилятора"></a>

## Building the compiler

The host being checked is x86_64 Linux. Requires Python 3, GNU Make, patch, C/C++17, Cargo for host utilities, a shared library and LLVM tools **23.1.6**. System Rust build tools, including CMake, Ninja and the linker, are used for bootstrap. Bootstrap may download an initial Rust; for an offline build, specify `--stage0 /путь/к/установленному/rust-1.99.0`. [Rust guide to adding targets](https://rustc-dev-guide.rust-lang.org/building/new-target.html)

Run from the repository root. Use a disposable Rust source tree outside this Cargo workspace so Cargo can build Rust's standalone bootstrap package. Build artifacts are located by default in `target/rustc-dcpu32`.

```sh
mkdir -p ../rust-source
curl -fL https://static.rust-lang.org/dist/rustc-1.100.0-src.tar.xz \
    -o ../rust-source/rustc-1.100.0-src.tar.xz
(cd ../rust-source && echo '90dab90b8084eb57c35ae2b1d0b70c8e5138ace6023b22c60a5a400f586f63b2  rustc-1.100.0-src.tar.xz' | sha256sum -c - && tar -xf rustc-1.100.0-src.tar.xz)
export LLVM_CONFIG=llvm-config-23
python3 tools/rustc-dcpu32/build.py ../rust-source/rustc-1.100.0-src
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
"$RUSTC" --print target-list | grep -x dcpu32-unknown-none-elf
"$RUSTC" --print cfg --target dcpu32-unknown-none-elf
```

The sysroot includes the host `std` for build scripts and proc-macro, the guest `core`, `alloc` and `compiler_builtins`, as well as the LLVM module, the host `dcpu32-ld` and the native runtime. The compiler and the module must use the same shared LLVM build 23.1.6. When installing LLVM outside system directories, add its shared library directory to `LD_LIBRARY_PATH`.

<a id="запуск"></a>

## Running

`guest-build.py` and the `make -C os` targets check that the LLVM module is up to date against the project sources, including when `DCPU32_LLVM_PLUGIN` points to `target/llvm-dcpu32/libDCPU32.so`. During the build, rustc loads a copy of the module from a path with SHA-256. Cargo reuses artifacts as long as the module contents match. A different absolute path in `DCPU32_LLVM_PLUGIN` selects a prebuilt module. A build or module read error aborts the run. Calling rustc directly without this variable uses the module installed in the sysroot.

```sh
tools/rustc-dcpu32/guest-build.py build --release --manifest-path guest/hello/Cargo.toml --bin hello \
    --target dcpu32-unknown-none-elf --target-dir target/guest
target/release/dcpu32 asm examples/handler.s target/handler.bin
target/release/dcpu32 run target/handler.bin 100000 \
    --user target/guest/dcpu32-unknown-none-elf/release/hello --arg --upper --arg rust
```

Expected output is `hello: RUST`. To produce assembly or a relocatable object, rustc supports the usual `--emit=asm` and `--emit=obj`. Guest programs use `#![no_std]`; for `alloc` the environment provides a global allocator. The SDK system interface uses the assembly gateway `SYS`. The built-in Rust syntax `asm!` for DCPU-32 registers is outside the current profile. [SDK](../../docs/guest-sdk.md) · [Backend checks and constraints](../../docs/llvm.md)

The built-in target uses LLVM's emulated TLS for `#[thread_local]`. A guest program that uses this unstable Rust attribute needs the `__emutls_get_address` runtime from `dcpu32-user` or `libdcpu32c.a`. With the updated compiler, `make -C os pthread-emutls-check` checks Rust and C TLS together in two guest threads and across `fork`.
