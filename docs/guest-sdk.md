English · [Русский](guest-sdk.ru.md) · [简体中文](guest-sdk.zh-Hans.md) · [日本語](guest-sdk.ja.md)

<a id="rust-приложения-для-dcpu-32"></a>

# Rust applications for DCPU-32

The [guest SDK](../guest/sdk/src/lib.rs) provides an entry point into the user program, reading of command-line arguments, and invocation of a microkernel service. The [hello application](../guest/hello/src/main.rs) uses these interfaces to output via the UART. Guest packages have a separate [Cargo workspace](../guest/Cargo.toml) and are built without third-party crates.

<a id="собрать-и-запустить"></a>

## Build and run

Build the project rustc with the built-in target `dcpu32-unknown-none-elf` and its library `core`. The variable `RUSTC` selects this compiler for Cargo. [Toolchain build](../tools/rustc-dcpu32/README.md)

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

The bytes `hello: ALPHA BETA\n` arrive at the UART. Without `--arg --upper`, the response equals `hello: alpha beta\n`. Without additional arguments, the program prints `hello:\n`. The path to the ELF is passed in `argv[0]`. In `--manifest-path`, the manifest of the **package with the binary** is specified, here `guest/hello/Cargo.toml`. Cargo passes the target `dcpu32-unknown-none-elf` to rustc. The native backend and the linker `dcpu32-ld` produce the executable DCPU32-ELF1.

<a id="своё-приложение"></a>

## Your own application

The dependency `dcpu32-guest` is specified by the path to `guest/sdk`. The binary has `#![no_std]`, `#![no_main]`, and the call `entry!`. When placing the Cargo package independently, set `panic = "abort"` in the release profile of the root manifest. Example:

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

The macro defines `_start` and the panic handler. It receives the address of the start block, checks the version, and passes a safe object `Args` to the function. The method `get` checks the index, `iter` enumerates all arguments. Both provide bytes without a trailing NUL; the empty string and arbitrary bytes are preserved. User code can parse UTF-8 according to its own rules. Pointers and lifetimes of the source strings are provided by the loader according to the [process ABI](abi.md). The example is suitable for Rust editions 2021 and 2024.

Returning from the function invokes `dev::halt()`. The panic handler writes `guest panic\n` and stops execution. `dev::write` and `dev::halt` use specifically the interface of the [demo kernel](../examples/handler.s): service 1 outputs the low byte of B, service 0 terminates execution. The call `dev::read_byte()` (service 2) waits for a UART byte and returns it from B; the wait is performed by the WFI instruction. [Interactive VT510 program](../guest/hello/src/bin/vt510.rs). Profile `DCPU32-ELF1` permits other microkernels with their own service numbers.

<a id="обёртка-sys"></a>

## SYS wrapper

`unsafe fn syscall(service, endpoint, words: [u32; 4]) -> Reply` takes the number in EX, the endpoint in A, and the message in B, C, X, Y. The result fields are the signed `status` from EX, `endpoint` from A, and four response words. Guest code must satisfy the specific service's memory requirements if it passes addresses. The SDK passes a pointer to six words to the native procedure `__dcpu32_syscall`. It loads the registers, executes `SYS`, and writes the response to the same buffer. The remaining registers are preserved by the kernel.

In the application `hello`, the choice of `--upper` determines the address of the byte conversion function. The indirect call works through a table of pointers in constant data. The function processes arguments in chunks via a local buffer on the stack. The separator is stored in initialized writable data. The counter of printed arguments in BSS must start at zero — the position of the colon depends on it. The SDK unit test checks reading of a normal, empty, and non-UTF-8 argument, the index boundary, and the block version:

```sh
cargo test --manifest-path guest/Cargo.toml -p dcpu32-guest
```
