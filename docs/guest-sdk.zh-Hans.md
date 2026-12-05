[English](guest-sdk.md) · [Русский](guest-sdk.ru.md) · 简体中文 · [日本語](guest-sdk.ja.md)

<a id="rust-приложения-для-dcpu-32"></a>

<a id="rust-applications-for-dcpu-32"></a>

# 用于 DCPU-32 的 Rust 应用程序

[客户机 SDK](../guest/sdk/src/lib.rs) 提供进入用户程序的入口点、读取命令行参数以及调用微内核服务。[hello 应用程序](../guest/hello/src/main.rs) 使用这些接口通过 UART 输出。客户机包有单独的 [Cargo 工作区](../guest/Cargo.toml)，并且不使用第三方 crate 构建。

<a id="собрать-и-запустить"></a>

<a id="build-and-run"></a>

## 构建和运行

使用内置目标 `dcpu32-unknown-none-elf` 及其库 `core` 构建项目 rustc。变量 `RUSTC` 为 Cargo 选择此编译器。[工具链构建](../tools/rustc-dcpu32/README.zh-Hans.md)

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
cargo build --release -p dcpu32 -p dcpu32-rust
DCPU32_GUEST_CARGO="$PWD/tools/rustc-dcpu32/guest-build.py" \
    target/release/dcpu32-rust build --manifest-path guest/hello/Cargo.toml \
    --bin hello --output target/hello.elf --target-dir target/guest-build
target/release/dcpu32 asm examples/handler.s target/hello-handler.bin
target/release/dcpu32 run target/hello-handler.bin 3000000 \
    --user target/hello.elf --arg --upper --arg alpha --arg beta
```

字节 `hello: ALPHA BETA\n` 到达 UART。没有 `--arg --upper` 时，响应等于 `hello: alpha beta\n`。没有额外参数时，程序打印 `hello:\n`。ELF 的路径在 `argv[0]` 中传递。在 `--manifest-path` 中，指定**包含二进制的包**的清单，这里是 `guest/hello/Cargo.toml`。Cargo 将目标 `dcpu32-unknown-none-elf` 传递给 rustc。原生后端和链接器 `dcpu32-ld` 生成可执行文件 DCPU32-ELF1。

<a id="своё-приложение"></a>

<a id="your-own-application"></a>

## 你自己的应用程序

依赖 `dcpu32-guest` 由指向 `guest/sdk` 的路径指定。二进制具有 `#![no_std]`、`#![no_main]` 和调用 `entry!`。独立放置 Cargo 包时，在根清单的 release 配置中设置 `panic = "abort"`。示例：

```rust
#![no_std]
#![no_main]

use dcpu32_guest::{dev, entry, Args};

entry!(app);

fn app(args: &Args<'_>) {
    if let Some(first) = args.get(1) {
        let _ = dev::write(first);
        let _ = dev::write(b"\n");
    }
}
```

该宏定义 `_start` 和 panic 处理程序。它接收起始块的地址，检查版本，并将安全对象 `Args` 传递给函数。方法 `get` 检查索引，`iter` 枚举所有参数。两者都提供不带尾部 NUL 的字节；空字符串和任意字节都保留。用户代码可以根据自己的规则解析 UTF-8。源字符串的指针和生命周期由加载器根据 [进程 ABI](abi.zh-Hans.md) 提供。该示例适用于 Rust 版本 2021 和 2024。

从函数返回会调用 `dev::halt()`。panic 处理程序写入 `guest panic\n` 并停止执行。`dev::write` 和 `dev::halt` 专门使用 [演示内核](../examples/handler.s) 的接口：服务 1 输出 B 的低字节，服务 0 终止执行。调用 `dev::read_byte()`（服务 2）等待 UART 字节并从 B 返回它；等待由 WFI 指令执行。[交互式 VT510 程序](../guest/hello/src/bin/vt510.rs)。配置文件 `DCPU32-ELF1` 允许具有自己服务号的其他微内核。

<a id="обёртка-sys"></a>

<a id="sys-wrapper"></a>

## SYS 包装器

`unsafe fn syscall(service, endpoint, words: [u32; 4]) -> Reply` 在 EX 中取编号，在 A 中取端点，在 B、C、X、Y 中取消息。结果字段是来自 EX 的有符号 `status`、来自 A 的 `endpoint` 以及四个响应字。如果客户机代码传递地址，必须满足特定服务的内存要求。SDK 将指向六个字的指针传递给原生过程 `__dcpu32_syscall`。它加载寄存器，执行 `SYS`，并将响应写入同一缓冲区。其余寄存器由内核保留。

在应用程序`hello`中，`--upper`的选择决定了字节转换函数的地址。间接调用通过常量数据中的指针表进行。该函数通过栈上的本地缓冲区按块处理参数。分隔符存储在已初始化的可写数据中。BSS 中已打印参数的计数器必须从零开始——冒号的位置取决于它。SDK 单元测试检查对普通、空和非 UTF-8 参数的读取、索引边界以及块版本：

```sh
cargo test --manifest-path guest/Cargo.toml -p dcpu32-guest
```
