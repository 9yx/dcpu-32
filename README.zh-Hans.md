[English](README.md) · [Русский](README.ru.md) · 简体中文 · [日本語](README.ja.md)

# DCPU-32

ARM64 是 [DCPU-32 操作系统](os/README.zh-Hans.md) 的主要开发平台。运行 `make -C os arm64-check` 测试共用微内核并在 QEMU 中启动。[Lenovo TB128FU](os/arch/arm64/README.md) 和 DCPU-32 虚拟机共用 Rust 调度器和 IPC 实现。

## DCPU-32 虚拟机

DCPU-32 是一个单处理器 32 位虚拟机，用于应用程序和类 Unix 微内核。该仓库包含模拟器、汇编器、Rust 应用程序 SDK、处理器和虚拟板规范、静态 ELF32 加载器，以及 Lean 4 中的独立可执行模型。指令字长为 4 字节，指针按字节寻址。保留 DCPU 特有的寄存器和伪指令名称。程序需要 DCPU-32 机器码。

对于原生 Rust 和 LLVM IR 编译，可以使用 LLVM 23.1.6 的 DCPU-32 后端。[构建并运行应用程序](docs/llvm.zh-Hans.md)

<a id="где-что-находится"></a>

<a id="what-is-where"></a>

## 什么在哪里

| 如果你想…… | 从这里开始 |
|---|---|
| 运行程序或查看模拟器命令 | [首次运行](#первый-запуск) 和 [CLI](src/main.rs) |
| 理解指令、MMU 和设备 | [ISA 规范](docs/isa.zh-Hans.md)、[虚拟板](docs/platform.zh-Hans.md) 和 [模拟器包边界](docs/architecture.zh-Hans.md) |
| 用 Rust 编写应用程序 | [客户机 SDK 和示例](docs/guest-sdk.zh-Hans.md)、[构建编译器](tools/rustc-dcpu32/README.zh-Hans.md) |
| 运行微内核或跟踪系统调用 | [客户机操作系统](os/README.zh-Hans.md) |
| 查找应用程序的热点函数和栈，或统计其对客户机 POSIX 服务的调用次数 | [bpfprof](os/programs/src/bin/bpfprof.rs) · [运行和解释](docs/linux.zh-Hans.md#профилирование-приложений) |
| 从客户机进程加载 eBPF 过滤器 | [客户机示例](os/user/src/bin/linux-bpf-probe.rs) · [实现和运行](docs/linux.zh-Hans.md#ebpf) |
| 在客户机中测试 IPv4/TCP | [客户机 TCP](os/README.zh-Hans.md#гостевой-tcp) |
| 从客户机程序锁定文件的一段范围 | [范围锁](os/user/README.zh-Hans.md#блокировки-диапазонов) |
| 从客户机程序读写缓冲区列表 | [向量化输入和输出](os/user/README.zh-Hans.md#векторный-ввод-и-вывод) |
| 从 Rust 客户机程序在后台读写文件 | [文件 I/O 和队列](os/README.zh-Hans.md#ввод-вывод-и-очереди) |
| 测量时间或挂起进程 | [POSIX 时钟](os/user/README.zh-Hans.md#часы-posix-и-ожидание) |
| 更新文件的访问或修改时间 | [文件时间戳](os/user/README.zh-Hans.md#временные-метки-файлов) |
| 从 C 客户机程序读取目录 | [目录流](os/user/README.zh-Hans.md#потоки-каталогов-в-c) |
| 获取经过符号链接解析的绝对路径 | [规范路径](os/user/README.zh-Hans.md#канонический-путь) |
| 在 C 中更改客户机程序的环境 | [进程环境](os/user/README.zh-Hans.md#окружение-процесса-в-c) |
| 从程序了解客户机操作系统的限制 | [系统限制](os/user/README.zh-Hans.md#пределы-системы) |
| 测量客户机程序的时间 | [time 命令](os/programs/README.zh-Hans.md#измерение-времени-команды) · [C 和 Rust 接口](os/user/README.zh-Hans.md#процессорное-время) |
| 等待子进程的结果 | [进程创建和等待](os/user/README.zh-Hans.md#создание-процесса-и-ожидание) |
| 通过文件系统读取进程状态 | [/proc 进程目录](os/README.zh-Hans.md#каталог-процессов-proc) |
| 在独立进程之间共享内存 | [POSIX 命名共享内存](os/user/README.zh-Hans.md#именованная-общая-память-posix) |
| 等待来自另一个进程的事件 | [无名信号量](os/user/README.zh-Hans.md#безымянные-семафоры-posix) · [命名信号量](os/user/README.zh-Hans.md#именованные-семафоры-posix) |
| 在 C 中处理字节字符串和缓冲区 | [C 字符串函数](os/user/README.zh-Hans.md#строки-и-буферы-c) |
| 在客户机操作系统中对俄语文本排序 | [LC_COLLATE](os/user/README.zh-Hans.md#сортировка-текста) · [比较模块](os/collation/src/lib.rs) |
| 为客户机区域设置响应规则 | [localedef 示例](os/user/README.zh-Hans.md#локали-и-кодировки) · [编译器](os/programs/src/bin/localedef.rs) |
| 处理信号并了解其来源 | [进程内信号](os/user/README.zh-Hans.md#сигналы-внутри-процесса) |
| 连接文件服务器或理解操作系统命名空间 | [基于 9P 的操作系统架构](os/9p.zh-Hans.md) |
| 在进程之间共享缓冲区或在屏幕上显示帧 | [Sysmem、POSIX 和 9P](os/sysmem.zh-Hans.md) |
| 打开 OpenType 字体并在 GDI 中绘制文本 | [Fontations](os/gdi.zh-Hans.md#fontations-и-opentype) |
| 在 Hercules 上渲染矢量场景 | [Vello CPU](os/gdi.zh-Hans.md#векторная-графика-с-vello-cpu) |
| 在客户机 Rust 中加载共享库 | [动态加载](os/user/README.zh-Hans.md#динамическая-загрузка) |
| 跟踪伪终端对的创建和字节交换 | [伪终端导出](os/9p.zh-Hans.md#экспорт-псевдотерминалов) |
| 使用 exFAT 卷启动客户机操作系统 | [exFAT 服务器和客户机验证](os/9p.zh-Hans.md#корень-exfat) |
| 在单独空间中打开网络树 `/net` 并通过 AF_NETLINK 更改路由 | [客户机示例](os/net/examples/network-route-probe.rs) · [9P 网络服务器的请求处理](os/net/src/ninep/route.rs) · 运行 `make -C os linux-netlink-check` |
| 通过本地套接字在进程之间传输数据 | [流套接字](os/user/README.zh-Hans.md#локальные-потоковые-сокеты) · [数据报](os/user/README.zh-Hans.md#локальные-датаграммы) · [消息边界连接](os/user/README.zh-Hans.md#соединения-с-границами-сообщений) |
| 跟踪 System V 队列中的消息选择 | [队列领域和验证](os/user/README.zh-Hans.md#очереди-сообщений-system-v) |
| 跟踪按优先级选择消息 | [POSIX 命名队列](os/user/README.zh-Hans.md#именованные-очереди-posix) |
| 跟踪 System V 操作数组的阻塞 | [信号量集领域](os/user/README.zh-Hans.md#наборы-семафоров-system-v) |
| 跟踪已附加 System V 段的移除 | [共享内存领域](os/user/README.zh-Hans.md#общая-память-system-v) |
| 运行 shell 或编写客户机实用程序 | [用户程序](os/programs/README.zh-Hans.md) |
| 清除或初始化客户机终端 | [tput 实用程序](os/programs/README.zh-Hans.md#управление-терминалом) |
| 列出客户机目录 | [ls 实用程序](os/programs/README.zh-Hans.md#просмотр-каталогов) |
| 查找使用某文件的进程 | [fuser 实用程序](os/programs/README.zh-Hans.md#поиск-процессов-по-файлу) |
| 高精度计算表达式 | [bc 实用程序](os/programs/README.zh-Hans.md#десятичные-вычисления) |
| 在客户机中处理文本记录 | [awk 工具](os/programs/third-party/one-true-awk/README.md) |
| 在客户机中展开宏 | [m4 工具](os/programs/third-party/openbsd-m4/README.md) |
| 在客户机中生成 C 解析器 | [yacc 工具](os/programs/third-party/openbsd-yacc/README.md) |
| 在客户机中生成 C 词法分析器 | [lex 工具](os/programs/third-party/openbsd-flex/README.md) |
| 查看哪些机器属性已被证明 | [Lean 模型和证明](verification/README.zh-Hans.md) |

<a id="первый-запуск"></a>

<a id="first-launch"></a>

## 首次启动

默认构建需要 Cargo 和 Rust ≥ 1.89。交互式终端无需 SDL 即可工作。从项目根目录运行

```sh
cargo build --release
target/release/dcpu32 asm examples/hello.s /tmp/hello.dcpu
target/release/dcpu32 run /tmp/hello.dcpu
```

在交互式终端中，`Hi` 将出现在琥珀色 VT510 屏幕上。HALT 后，按 Enter 退出。当 stdout 被重定向时，程序输出字节 `Hi\n`。关于 HALT、PC 和已完成指令数的信息打印到 stderr。默认情况下，板获得 64 MiB 内存，从物理地址 0 执行平坦映像，并以 K 模式启动。

<a id="пользовательская-программа"></a>

<a id="user-program"></a>

### 用户程序

```sh
target/release/dcpu32 asm examples/handler.s /tmp/handler.dcpu
target/release/dcpu32 asm-elf examples/argv.s /tmp/argv.elf
target/release/dcpu32 elf-info /tmp/argv.elf
target/release/dcpu32 run /tmp/handler.dcpu 100 --user /tmp/argv.elf --arg Q
```

客户机输出字符 `Q`。程序通过用户 MMU 读取 `argv[1]`。SYS 指令将控制权转移到来自 `handler.s` 的机器码，该机器码向 UART 写入一个字节，通过 ERET 返回，并在第二个 SYS 时停机。这两个服务的编号属于该示例。你自己的操作系统的内核可以通过命令 `run` 从正常复位点加载。

`--user` 参数启用启动测试框架。它根据 ABI 验证静态 ELF，加载具有所需权限页面和零 BSS 的段，分配用户栈，填充启动块，并在启用 IRQ 的情况下将控制权转移到 U。文件名构成 `argv[0]`，重复的 `--arg` 和 `--env` 添加参数和环境。TVEC 指向物理 RAM 中传入处理程序的起始位置，一个单独的页面用作 K 栈。这些物理帧属于内核。命令 `asm-elf` 构建一个静态映像，在虚拟地址 0x00400000 处具有单个 RX 段。加载器也接受多段配置文件映像。

<a id="приложение-на-rust"></a>

<a id="rust-application"></a>

### Rust 应用程序

客户机应用程序由 rustc 使用内置目标 `dcpu32-unknown-none-elf` 构建。首先构建[编译器和客户机核心库](tools/rustc-dcpu32/README.zh-Hans.md)。

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
cargo build --release --workspace --locked
DCPU32_GUEST_CARGO="$PWD/tools/rustc-dcpu32/guest-build.py" \
    target/release/dcpu32-rust build --manifest-path guest/hello/Cargo.toml --bin hello --output /tmp/hello.elf
target/release/dcpu32 asm examples/handler.s /tmp/handler.dcpu
target/release/dcpu32 run /tmp/handler.dcpu 100000 --user /tmp/hello.elf --arg --upper --arg rust
```

客户机输出 `hello: RUST` 和一个换行符。你可以从[hello 源代码](guest/hello/src/main.rs)开始自己的包。[构建和二进制兼容性边界](docs/rust-apps.zh-Hans.md) · [客户机库 API](docs/guest-sdk.zh-Hans.md)

<a id="терминал-dec-vt510"></a>

<a id="dec-vt510-terminal"></a>

### DEC VT510 终端

当 stdin 和 stdout 连接到交互式终端时，`run` 命令选择 VT510。它也可以通过分配了 TTY 的 SSH 工作。对于单独的琥珀色窗口，安装 SDL3 开发库并使用 `--features sdl3` 构建。两种变体使用相同的屏幕、键盘和 DEC 响应模型。示例客户机应用程序读取光标位置响应，然后通过 UART 接受输入。[运行、控制和 VT510 兼容性](docs/vt510.zh-Hans.md)

<a id="цветной-дисплей-virtio-gpu"></a>

<a id="virtio-gpu-color-display"></a>

### VirtIO-GPU 彩色显示

`make -C os virtio-gpu` 加载微内核并打开 SDL3 彩色显示器。客户机示例在 Sysmem 中绘制主帧，并通过 POSIX 和 9P 显示单独的平面。屏幕模式为 2560×1440，每个 RGB 通道 8 位。[运行、平面和客户机驱动程序](docs/virtio-gpu.zh-Hans.md)

该板还支持用于磁盘、键盘和鼠标、声音、主机目录和以太网的 VirtIO。[启动标志、POSIX 接口和客户机检查](docs/virtio-devices.zh-Hans.md)

<a id="видеокарта-hercules"></a>

<a id="hercules-video-card"></a>

### Hercules 显卡

`--hgc` 安装 Hercules GB101 卡并打开单色琥珀色 SDL3 显示器。客户机程序控制 6845 并通过 MMIO 填充视频内存。该卡显示文本 80×25 或图形 720×348。[运行示例和 HGC 寄存器](docs/hgc.zh-Hans.md)

客户机 `MessageBeep` 通过 `/dev/speaker` 发送信号。当 USER 演示以 `--hgc` 和可用的音频输出设备启动时，它会发声。[运行 USER 演示](os/win-user.zh-Hans.md) · [SDL3 音频适配器](src/speaker_audio.rs)

<a id="запуск-и-устройства"></a>

<a id="running-and-devices"></a>

## 运行和设备

`dcpu32 --help` 列出参数。在 `run` 和 `trace` 命令中，映像名称后紧跟的可选数字设置步数限制（默认 10 百万）。一条完成的指令和一次异常进入算作单独的步。在 `run` 模式下，耗尽的限制、未被唤醒的等待和 Fatal 返回错误，CPU 状态输出到 stderr。在 `trace` 模式下，最后的状态（包括 Fatal）保留为跟踪数据。

- `--ram-mib 16` 选择 RAM 大小（以 MiB 为单位）。物理板接受 16 到 1024 MiB。通过 Rust API，允许此范围内任何页的倍数的大小。
- `--vt510` 在 TTY 中显式选择 VT510。`--sdl3` 在使用同名特性构建时打开窗口。在终端中，`Ctrl+]` 关闭会话。
- `--hgc` 在使用 `sdl3` 特性构建时选择 Hercules 显示器。`--hgc-printer NEW_FILE` 将并行端口字节保存到新文件。
- `--console` 启用实时和来自 stdin 的输入。主机时钟以微秒为单位生成 TICK，字节到达 UART FIFO。这允许在 WFI 期间也处理定时器和输入。回显和行输入设置由主机终端决定。
- `--events FILE` 设置确定性的外部事件流。每行包含一个序号边界、一个种类和一个十进制值，例如 `0 rx 65` 或 `12 tick 1000`。边界 0 位于第一条指令之前。行按步号排序；同一边界处的多个事件按文件顺序应用。要在 WFI 后唤醒，事件必须在到达的边界处呈现。在重放模式下，时间仅通过 TICK 推进。
- `--disk FILE` 和 `--disk-ro FILE` 附加一个由 512 字节的完整扇区组成的文件。文件适配器按需读取扇区，并将修改过的扇区保留在内存中，直到会话结束。CLI 将更改刷新到文件，并验证同步结果，即使被限制停止时也是如此。允许并发读取会话；写入会话使用独占锁。对于库会话，调用 `Board::flush_disk()`。刷新出错时，对象保留更改以便重试。主机异常终止可能中断磁盘保存。
- `--ethernet 127.0.0.1:12000 127.0.0.1:12001` 将虚拟以太网 PIO 连接到第二个 UDP 地址上的节点。`cargo test --test ethernet` 检查启动客户机镜像并与本地节点交换帧。[以太网寄存器](docs/platform.zh-Hans.md#ethernet-pio)
- `run --block-cache` 启用解码块缓存。例如，`dcpu32 run image.bin 10000000 --block-cache`。在客户机操作系统上对模式的比较见[模拟器测量](docs/performance.zh-Hans.md)。
- `--no-cache` 禁用 TLB 和解码缓存。`trace IMAGE STEPS` 命令为每个架构步骤写一行。34 字段的顺序与 [Lean 模型](verification/README.zh-Hans.md) 一致。为了进行机器比较，UART 不混入跟踪 stdout。

<a id="структура"></a>

<a id="structure"></a>

## 结构

| 目录 | 职责 |
|---|---|
| [crates/domain](crates/domain/src) | ISA、CPU、MMU 以及 `Bus` 总线契约 |
| [crates/application](crates/application/src) | 通过 `BootMemory` 端口进行机器执行和进程加载 |
| [crates/adapters](crates/adapters/src) | 板卡与设备、文件磁盘和汇编器 |
| [crates/elf](crates/elf/src/lib.rs) | 供链接器和加载器共享的 ELF32 格式 |
| [crates/adapters/src/ethernet.rs](crates/adapters/src/ethernet.rs) / [src/ethernet.rs](src/ethernet.rs) | 以太网 PIO 缓冲区和外部 UDP 传输 |
| [os/net/](os/net/src/bin/network-server.rs) | 基于 9P 的客户机 TCP 服务。启动和验证见 [OS 指南](os/README.zh-Hans.md#гостевой-tcp)。|
| [crates/virtio-gpu](crates/virtio-gpu/src) / [MMIO 传输](crates/adapters/src/virtio_gpu.rs) / [SDL3 窗口](src/virtio_monitor.rs) | VirtIO-GPU 2D 资源、命令队列和彩色屏幕 |
| [crates/hgc](crates/hgc/src) / [src/hgc_monitor.rs](src/hgc_monitor.rs) | Hercules GB101 模型和琥珀色 SDL3 监视器 |
| [crates/adapters/src/speaker.rs](crates/adapters/src/speaker.rs) / [src/speaker_audio.rs](src/speaker_audio.rs) | 板载系统扬声器和通过 SDL3 的音频输出 |
| [crates/vt510](crates/vt510/src) | DEC 流式协议、页面内存和按键编码 |
| [crates/vt510-tty](crates/vt510-tty/src) / [crates/vt510-window](crates/vt510-window/src) | TTY 和 SDL3 窗口中的终端视图 |
| [客户机 Curses](os/user/src/curses) | 通过 POSIX TTY 和 VT510 的文本窗口 · [C API 和启动](os/README.zh-Hans.md#curses) |
| [src](src) | 由具体适配器组装 CLI 以及公共库外观 |
| [tools/dcpu32-rust](tools/dcpu32-rust) | Cargo 项目构建和 DCPU-32 机器码生成 |
| [guest](guest) | 包含 SDK 和 `hello` 应用程序的独立 Cargo 工作区 |
| [os/pmgre](os/pmgre/src/lib.rs) | 基于设备颜色和调色板的 PMGRE 光栅操作 |
| [os/gpi](os/gpi/src/lib.rs) | 呈现空间 OS/2 1.1 · [示例、通过 POSIX 和 9P 的帧路径以及启动](os/gpi.zh-Hans.md) |
| [原生 PM 桌面](os/pm-desktop.zh-Hans.md) | 面向客户机 9P 会话的五个图形工具。运行 `make -C os pm-desktop`。 |
| [在 LPT1 上打印 GPI](os/programs/src/gpi_printer.rs) | 通过 POSIX 和 9P 的直接和缓冲 IBM 4201 输出 · [HDC 打开和验证](os/gpi.zh-Hans.md#текущее-покрытие) |
| [GPI 打印队列](os/programs/src/bin/gpi-spooler.rs) | 用于就绪的 IBM_Q_STD 作业的用户服务 · [启动和客户机验证](os/gpi.zh-Hans.md#служба-очереди-печати) |
| [PMWIN.DLL](os/pmwin.zh-Hans.md) | 原生 Presentation Manager 消息队列 · 通过 POSIX 和 9P 加载 DLL · `make -C os pmwin-check` |
| [PMGRE 段](os/user/src/ninep/gre_segments.rs) | 图形服务共享内存和按 PID 分配 · [客户机分配场景](os/programs/src/bin/gpi-demo.rs)，启动 `make -C os gpi-check` |
| [os/gdi](os/gdi/src) | 32 位上下文、图形对象以及客户机应用程序中的 GDI 光栅化 |
| [os/win-user](os/win-user/src) | 32 位窗口以及通过 GDI 重绘 · [USER 启动、进程间消息和通过 9P 的剪贴板](os/win-user.zh-Hans.md) |
| [os/ne-resources](os/ne-resources/src/lib.rs) | 供 USER 字符串和 GDI 字体共享的 NE 资源表 |
| [GDI 字体目录](os/user/src/ninep/font_session.rs) | 通过 `/dev/gdifontctl` 和 `/dev/gdifonts` 共享的 NE 字体注册 · [客户机启动和场景](os/gdi.zh-Hans.md) |
| [os](os/README.zh-Hans.md) | 微内核、POSIX 服务、9P 服务器和[客户机程序启动](os/README.zh-Hans.md#как-запускается-новая-программа) |
| [procfs 中的文件描述符和 exe](os/user/src/filesystem/proc_links.rs) | 通过 `/proc/self/fd` 重新打开已持有的文件。[客户机验证](os/user/src/bin/linux-proc-probe.rs) — `make -C os linux-proc-check`。|
| [通过 9P 的 cgroups v2](os/user/src/ninep/boot/cgroup.rs) / [调度器](os/kernel/src/scheduler/cgroup.rs) / [页面记账](os/kernel/src/dcpu32/memory/frames.rs) | `/sys/fs/cgroup` 中的 CPU 和 RAM 控制器。[双进程验证](os/user/src/bin/linux-cgroup-probe.rs) — `make -C os linux-cgroup-check`。|
| [io_uring](os/user/src/io_uring) / [POSIX 服务队列](os/user/src/server/io_uring.rs) | 通过 sysmem 进行异步 I/O，由线程和进程共享。[客户机验证](os/user/src/bin/linux-uring-probe.rs) — `make -C os linux-uring-check`。|
| [cgroups v2 控制器](os/kernel/src/scheduler/cgroup.rs) / [9P 服务](os/user/src/ninep/boot/cgroup.rs) | 通过 `/sys/fs/cgroup` 限制进程组的 CPU 和内存。[客户机示例](os/user/src/bin/linux-cgroup-probe.rs) — `make -C os linux-cgroup-check`。|
| [os/rootfs](os/rootfs/etc) | `/etc` 客户机 shell 标准磁盘的文件 · [首次启动](os/README.zh-Hans.md#первый-запуск) |
| [验证](verification/README.zh-Hans.md) | 可执行的 Lean 模型和已证明的性质 |

依赖方向由 Cargo 检查。端口契约和加载顺序见[模拟器架构](docs/architecture.zh-Hans.md)。

<a id="проверка"></a>

<a id="verification"></a>

## 验证

```sh
cargo test --workspace --locked
cargo build --workspace --release --locked
(cd verification && lake build)
python3 scripts/conformance.py
make -C tools/llvm-dcpu32 check
cargo bench --bench performance
```

要检查模型，需要 PATH 中有带 Lake 的 Lean 4.35.0；要比较跟踪，需要 Python 3.10 或更新版本。Rust 测试和模拟器启动是自包含的。测试框架在启用和禁用缓存的情况下比较 Lean 与 Rust，包括在 ASID 切换、COW 后写重放以及设备事件处理上。跟踪比较在此语料库上建立对应关系。通用证明的对象列在 Lean 指南中。

<a id="документация"></a>

<a id="documentation"></a>

## 文档

| 文档 | 内容 |
|---|---|
| [ISA 1.0 草案](docs/isa.zh-Hans.md) | 编码、MMU、CSR、U/K、精确异常 |
| [板卡](docs/platform.zh-Hans.md) | 冷启动、RAM、时钟、UART、扇区 I/O |
| [ABI](docs/abi.zh-Hans.md) | ILP32、IPC 寄存器、栈、参数、程序格式 |
| [汇编器](docs/assembler.zh-Hans.md) | 语法、标签、指令和加载地址 |
| [测试用例](docs/conformance.zh-Hans.md) | 形式化验证的预期状态和边界 |
| [测量](docs/performance.zh-Hans.md) | 客户机工作负载的方法论、主机、已验证结果和原始持续时间 |

客户机操作系统加载静态 ELF，并支持进程、控制台和匿名管道。`make -C os shell` 命令以归档根和可变的 `/tmp` 启动 shell，由单独的 9P2000.L 服务导出。`make -C os exfat-image` 配置文件通过 9P 挂载可变的 exFAT 卷。接口见 [OS 指南](os/README.zh-Hans.md)。

<a id="лицензия"></a>

<a id="license"></a>

## 许可证

本项目在 [MIT 许可证](LICENSE) 下分发。
