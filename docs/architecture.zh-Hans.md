[English](architecture.md) · [Русский](architecture.ru.md) · 简体中文 · [日本語](architecture.ja.md)

<a id="архитектура-эмулятора"></a>

<a id="emulator-architecture"></a>

# 模拟器架构

DCPU-32的核心是架构转换`Cpu::step`。它接收端口`Bus`并修改单个CPU的状态。包含此代码的包用`#![no_std]`构建，没有Cargo依赖。这使得相同的ISA规则可以用由测试总线或其他物理内存实现控制的虚拟板来执行。[域](../crates/domain/src/lib.rs) · [总线端口](../crates/domain/src/ports.rs)

<a id="границы-пакетов"></a>

<a id="package-boundaries"></a>

## 包边界

| 包 | 职责 | 允许的直接项目依赖 |
|---|---|---|
| `dcpu32-domain` | 指令、ALU、CPU、MMU、异常和物理总线契约 | 无 |
| `dcpu32-application` | 步进、运行到预算、跟踪和用户进程的初始状态 | `domain` |
| `dcpu32-adapters` | 虚拟板、RAM和MMIO、块介质、汇编器和启动准备 | `application`、`domain`、`elf`、`hgc`、`virtio-gpu` |
| `dcpu32-elf` | 验证和写入ELF32、构建启动块 | 无 |
| `dcpu32-virtio-gpu` | 2D资源、DMA像素传输、帧显示和光标 | 无 |
| `dcpu32-hgc` | Hercules GB101寄存器和6845、视频内存、光栅和并行接口 | 无 |
| `dcpu32-vt510` | DEC模型、页、UART响应和按键编码 | 无 |
| `dcpu32-vt510-tty` | 在主机终端中显示和输入 | `vt510`、crossterm |
| `dcpu32-vt510-window` | 带位图字体的可选窗口 | `vt510`、启用特性时的SDL3 |
| `dcpu32` | CLI构建入口点、稳定库API、端到端测试和测量基准 | `adapters`、`application`、`domain`、`vt510`、`vt510-tty`、可选的`vt510-window`和SDL3 |
| `dcpu32-rust` | 构建客户机Rust程序、ELF链接和从DWARF准备性能分析表 | `elf`、`addr2line`、`gimli` |

域和应用层用`#![no_std]`构建。对于启动错误文本，应用层使用`alloc`。Cargo分别构建每一层。例如，来自`dcpu32-application`的启动脚本源代码可以访问`Bus`，但在此包中导入`dcpu32_adapters::board::Board`将无法解析。向适配器添加反向边将形成循环。链接器和模拟器使用共享的ELF包。客户机程序目录被排除在主机工作区之外。[工作区清单](../Cargo.toml)

<a id="исполнение-и-устройства"></a>

<a id="execution-and-devices"></a>

## 执行与设备

CLI读取映像、创建板并选择缓存模式。对于磁盘映像，它附加`FileDisk`。有序重放事件或来自时钟和终端的事件在客户机步进边界处传递给板。在此构建中，以下契约生效。

使用`run --block-cache`时，`Cpu::run`方法使用最多1024个解码块，每块32个字。在进入块之前，CPU通过执行权限检查翻译虚拟PC。缓存键是块起始的物理地址。取指限于页内，执行限于剩余步进预算。执行器在每条指令前检查允许的IRQ。`FENCEI`标记缓存在下次进入前清除，包括在`step`和`run`之间交替时。两条路径都调用共享的指令实现。Cargo特性`block-cache`在域中添加动态内存分配支持，并在CLI构建中启用。[块执行器](../crates/domain/src/cpu/blocks.rs) · [CPU指令](../crates/domain/src/cpu.rs)

1. **输入操作** — `Machine<B>::step`、`run`和`trace_step`。它们作为类型化库方法提供。CLI和测试直接调用它们。跟踪临时包装总线并观察相同的处理器执行。[场景](../crates/application/src/runtime.rs)
2. **物理总线** — `Bus::ram_word`用于取指和表遍历，`read`和`write`用于数据，`pending`用于中断。CPU检查虚拟地址、权限和访问宽度。总线在副作用之前检查物理地址和MMIO有效性。[CPU](../crates/domain/src/cpu.rs) · [板](../crates/adapters/src/board.rs)
3. **扇区介质** — 一个单独的端口`SectorStore`，由板适配器内的PIO控制器使用。它可以绑定到内存、文件或测试错误源。文件适配器拥有文件描述符、锁和延迟写入。CLI在结束会话前调用`flush_disk`。[介质适配器](../crates/adapters/src/disk.rs) · [CLI构建](../src/main.rs)
4. **Hercules GB101** — 板将MMIO访问转换为对卡端口和VRAM的操作，将`TICK`传递给光栅控制器并接收打印机IRQ。监视器接收一帧强度并通过SDL3显示。[卡模型](../crates/hgc/src/lib.rs) · [SDL3监视器](../src/hgc_monitor.rs) · [客户机契约](hgc.zh-Hans.md)

<a id="форматы-и-запуск-пользовательского-процесса"></a>

<a id="formats-and-launching-the-user-process"></a>

## 格式与启动用户进程

汇编器将文本翻译为机器字，从域ISA描述中获取每条指令的格式。更改解码规则需要更改其在域中的所有者。库和编译器都可以使用类型`dcpu32::isa::Op`。[汇编器](../crates/adapters/src/assembler.rs) · [ISA](../crates/domain/src/isa.rs)

ELF适配器验证头部、段、虚拟范围、启动块和页权限。启动适配器将结果转换为内存区域、入口点和初始寄存器。`boot::start`场景取得一个准备好加载的总线的所有权，通过端口`BootMemory`放置页并创建`Machine<B>`。在设置错误时，部分准备的机器保留在调用内部并被销毁。该场景没有文件名、系统时钟或具体板类型。[ELF](../crates/elf/src/lib.rs) · [启动准备](../crates/adapters/src/user.rs) · [加载](../crates/application/src/boot.rs)

根包重新导出以前的模块`assembler`、`board`、`cpu`、`elf`、`isa`、`ports`、`runtime`和`user`。因此依赖程序可以访问以前的路径，包括`dcpu32::user::load`。[外观](../src/lib.rs)

<a id="проверка-границ"></a>

<a id="boundary-verification"></a>

## 边界验证

从工作区根目录运行

```sh
cargo metadata --locked --offline --format-version 1
python3 scripts/check-architecture.py
cargo tree --workspace --depth 1 --edges normal
cargo test --locked --offline
```

Cargo输出中的`resolve.nodes`数组给出实际的构建边。默认情况下，测试外观、三个层、客户机程序构建工具及其文档。要运行特定程序，可以用命令`cargo run -p dcpu32`或`cargo run -p dcpu32-rust`显式选择它。
