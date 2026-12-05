[English](rust-apps.md) · [Русский](rust-apps.ru.md) · 简体中文 · [日本語](rust-apps.ja.md)

<a id="компиляция-rust-для-dcpu-32"></a>

<a id="compiling-rust-for-dcpu-32"></a>

# 为 DCPU-32 编译 Rust

项目 rustc 1.100.0 按名称识别 `dcpu32-unknown-none-elf`。应用程序使用 `#![no_std]`、`core`，以及（如果存在分配器）`alloc`，它们为 DCPU-32 构建。`#[cfg(target_arch = "dcpu32")]` 条件在应用程序及其依赖项中都适用。[构建编译器和 sysroot](../tools/rustc-dcpu32/README.zh-Hans.md)

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
tools/rustc-dcpu32/guest-build.py build --release --target dcpu32-unknown-none-elf \
    --manifest-path guest/hello/Cargo.toml --bin hello --target-dir target/guest
```

可执行文件位于 `target/guest/dcpu32-unknown-none-elf/release/hello`。要在指定路径获得副本，请使用 `dcpu32-rust build --manifest-path APP/Cargo.toml --bin NAME --output APP.elf` 和变量 `DCPU32_GUEST_CARGO="$PWD/tools/rustc-dcpu32/guest-build.py"`。Rustc 通过 LLVM 23.1.6 生成原生代码，`dcpu32-ld` 解析应用程序、库和运行时之间的引用。静态 ELF 在用户模式下加载。[ABI 约定](abi.zh-Hans.md) · [带输出和参数的示例](guest-sdk.zh-Hans.md)

主机构建脚本和 Cargo proc-macro 在开发者的机器上运行。应用程序文件、进程和网络需要客户机操作系统服务。基本客户机 SDK 提供启动块和演示内核的系统调用。

```sh
make -C tools/llvm-dcpu32 check
```
