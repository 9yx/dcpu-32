English · [Русский](rust-apps.ru.md) · [简体中文](rust-apps.zh-Hans.md) · [日本語](rust-apps.ja.md)

<a id="компиляция-rust-для-dcpu-32"></a>

# Compiling Rust for DCPU-32

The project rustc 1.100.0 recognizes `dcpu32-unknown-none-elf` by name. Applications use `#![no_std]`, `core` and, if an allocator is present, `alloc`, built for DCPU-32. The `#[cfg(target_arch = "dcpu32")]` condition applies both in the application and in its dependencies. [Building the compiler and sysroot](../tools/rustc-dcpu32/README.md)

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
tools/rustc-dcpu32/guest-build.py build --release --target dcpu32-unknown-none-elf \
    --manifest-path guest/hello/Cargo.toml --bin hello --target-dir target/guest
```

The executable is located in `target/guest/dcpu32-unknown-none-elf/release/hello`. To obtain a copy at the specified path, use `dcpu32-rust build --manifest-path APP/Cargo.toml --bin NAME --output APP.elf` with the variable `DCPU32_GUEST_CARGO="$PWD/tools/rustc-dcpu32/guest-build.py"`. Rustc generates native code via LLVM 23.1.6, and `dcpu32-ld` resolves references between the application, libraries and runtime. The static ELF is loaded in user mode. [ABI conventions](abi.md) · [Example with output and arguments](guest-sdk.md)

Host build scripts and Cargo proc-macros run on the developer's machine. Application files, processes and networking require guest OS services. The basic guest SDK provides a startup block and system calls of the demo kernel.

```sh
make -C tools/llvm-dcpu32 check
```
