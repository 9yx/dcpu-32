[English](README.md) · [Русский](README.ru.md) · 简体中文 · [日本語](README.ja.md)

<a id="rustc-для-dcpu-32"></a>

<a id="rustc-for-dcpu-32"></a>

# 用于 DCPU-32 的 rustc

该移植将内置目标 `dcpu32-unknown-none-elf` 添加到 rustc 1.100.0。外部 LLVM 模块 23.1.6 直接在 rustc 内部生成代码。编译器定义 `target_arch="dcpu32"`、小端序、32 位指针、`target_os="none"`，以及最大原子操作宽度为 32 位。`extern "C"` 约定在 [DCPU-32 ABI](../../docs/abi.zh-Hans.md) 中描述。

<a id="сборка-компилятора"></a>

<a id="building-the-compiler"></a>

## 构建编译器

正在检查的主机是 x86_64 Linux。需要 Python 3、GNU Make、patch、C/C++17、用于主机工具的 Cargo、共享库和 LLVM 工具 **23.1.6**。系统 Rust 构建工具，包括 CMake、Ninja 和链接器，用于引导。引导可能会下载初始 Rust；对于离线构建，请指定 `--stage0 /путь/к/установленному/rust-1.99.0`。[Rust 添加目标指南](https://rustc-dev-guide.rust-lang.org/building/new-target.html)

从仓库根目录运行。脚本将补丁应用到指定的 Rust 源代码目录，因此为其分配单独的副本。构建产物默认位于 `target/rustc-dcpu32`。

```sh
mkdir -p target/rust-source
curl -fL https://static.rust-lang.org/dist/rustc-1.100.0-src.tar.xz \
    -o target/rust-source/rustc-1.100.0-src.tar.xz
(cd target/rust-source && echo '90dab90b8084eb57c35ae2b1d0b70c8e5138ace6023b22c60a5a400f586f63b2  rustc-1.100.0-src.tar.xz' | sha256sum -c - && tar -xf rustc-1.100.0-src.tar.xz)
export LLVM_CONFIG=llvm-config-23
python3 tools/rustc-dcpu32/build.py target/rust-source/rustc-1.100.0-src
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
"$RUSTC" --print target-list | grep -x dcpu32-unknown-none-elf
"$RUSTC" --print cfg --target dcpu32-unknown-none-elf
```

sysroot 包括用于构建脚本和 proc-macro 的主机 `std`、客户机 `core`、`alloc` 和 `compiler_builtins`，以及 LLVM 模块、主机 `dcpu32-ld` 和原生运行时。编译器和模块必须使用相同的共享 LLVM 构建 23.1.6。在系统目录之外安装 LLVM 时，将其共享库目录添加到 `LD_LIBRARY_PATH`。

<a id="запуск"></a>

<a id="running"></a>

## 运行

`guest-build.py` 和 `make -C os` 目标根据项目源检查 LLVM 模块是否最新，包括当 `DCPU32_LLVM_PLUGIN` 指向 `target/llvm-dcpu32/libDCPU32.so` 时。在构建期间，rustc 从带有 SHA-256 的路径加载模块副本。只要模块内容匹配，Cargo 就会重用产物。`DCPU32_LLVM_PLUGIN` 中的不同绝对路径选择预构建模块。构建或模块读取错误会中止运行。在没有此变量的情况下直接调用 rustc 会使用安装在 sysroot 中的模块。

```sh
tools/rustc-dcpu32/guest-build.py build --release --manifest-path guest/hello/Cargo.toml --bin hello \
    --target dcpu32-unknown-none-elf --target-dir target/guest
target/release/dcpu32 asm examples/handler.s target/handler.bin
target/release/dcpu32 run target/handler.bin 100000 \
    --user target/guest/dcpu32-unknown-none-elf/release/hello --arg --upper --arg rust
```

预期输出为`hello: RUST`。要生成汇编或可重定位对象，rustc支持通常的`--emit=asm`和`--emit=obj`。客户机程序使用`#![no_std]`；对于`alloc`，环境提供全局分配器。SDK系统接口使用汇编网关`SYS`。DCPU-32寄存器的内置Rust语法`asm!`不在当前配置文件中。[SDK](../../docs/guest-sdk.zh-Hans.md) · [后端检查与约束](../../docs/llvm.zh-Hans.md)
