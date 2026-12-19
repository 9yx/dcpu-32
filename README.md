English · [Русский](README.ru.md) · [简体中文](README.zh-Hans.md) · [日本語](README.ja.md)

# DCPU-32

[ARM64 v0.1.0-alpha.1 · Build from source and run in QEMU](docs/alpha.md)

ARM64 is the primary target of the [DCPU-32 operating system](os/README.md). Run `make -C os arm64-check` for the shared microkernel tests and a QEMU boot. The [Lenovo TB128FU](os/arch/arm64/README.md) and the DCPU-32 virtual machine use the same Rust scheduler and IPC implementation.

## Repository map

| Task | Start here |
|---|---|
| Boot ARM64 | [Entry and traps](os/arch/arm64/main.rs) · [QEMU](os/arch/arm64/virt.rs) · [Lenovo board](os/arch/arm64/tb128fu/) |
| Test drivers | [IRQ and CPU startup](os/arch/arm64/irq.rs) · [Temperature and frequencies](os/drivers/khaje/src/health.rs) · [Battery](os/drivers/khaje/src/battery.rs) · [Checks](os/arch/arm64/README.md#interrupt-and-sensor-checks) |
| Change microkernel rules | [Kernel guide](os/kernel/README.md) · [Scheduling](os/kernel/src/scheduler.rs) · [IPC](os/kernel/src/ipc.rs) · [Memory](os/kernel/src/memory.rs) · [CPU placement](os/kernel/src/smp.rs) · [Time](os/kernel/src/time.rs) · [ABI](os/abi/src/) |
| Trace a file open | [Application to UFS](os/architecture.md) · [POSIX and 9P](os/user/src/) · [Storage](os/user/arm64/storage/) |
| Change the UI or an application | [Console](os/user/arm64/console.rs) · [Terminal](os/user/arm64/terminal/) · [Programs](os/programs/) · [Loader](os/user/arm64/apps/) |
| Work on graphics | [GPI](os/gpi/) · [Khaje and Adreno drivers](os/drivers/khaje/src/) |
| Develop the virtual machine | [Emulator](crates/) · [CLI](src/main.rs) · [OS port](os/arch/dcpu32/) · [Tools](tools/) |

## The DCPU-32 virtual machine

DCPU-32 is a single-processor 32-bit virtual machine for application programs and a Unix-like microkernel. The repository contains an emulator, an assembler, an SDK for Rust applications, a processor and virtual board specification, a static ELF32 loader, and an independent executable model in Lean 4. Instruction words are 4 bytes long, and pointers address bytes. Register and pseudo-instruction names characteristic of DCPU are preserved. Programs require DCPU-32 machine code.

For native Rust and LLVM IR compilation, a DCPU-32 backend for LLVM 23.1.6 is available. [Building and running an application](docs/llvm.md)

<a id="где-что-находится"></a>

## What is where

| If you want to… | Start here |
|---|---|
| Run a program or view emulator commands | [First run](#первый-запуск) and [CLI](src/main.rs) |
| Understand instructions, the MMU, and devices | [ISA specification](docs/isa.md), [virtual board](docs/platform.md), and [emulator package boundaries](docs/architecture.md) |
| Write an application in Rust | [Guest SDK and example](docs/guest-sdk.md), [building the compiler](tools/rustc-dcpu32/README.md) |
| Run the microkernel or trace a system call | [Guest OS](os/README.md) |
| Run the single-threaded Rust std probe on both CPUs | [Guest std and POSIX](os/user/guest-std/README.md) |
| Trace ARM64 IPC and the TB128FU POSIX console over 9P | [QEMU virt and tablet tests](os/arch/arm64/README.md) |
| Run guest programs and select locales on ARM64 | [Applications](os/arch/arm64/applications.md) |
| Debug the TB128FU client and update boot_b from Linux | [USB monitor](os/arch/arm64/README.md#usb-monitor) |
| Check the TB128FU touchscreen and tap files | [Himax input](os/arch/arm64/README.md#himax-input) |
| Store files on TB128FU UFS through POSIX and 9P | [Persistent storage](os/arch/arm64/README.md#persistent-storage) |
| View /tmp or /data on the tablet using GPI | [GPI file panel](os/arch/arm64/README.md#gpi-file-panel) |
| Inspect Adreno 610 resources and check local firmware | [TB128FU GPU diagnostics](os/arch/arm64/README.md#adreno-610-diagnostics) |
| Find hot functions and stacks of an application or count its calls to the guest POSIX service | [bpfprof](os/programs/src/bin/bpfprof.rs) · [Running and interpretation](docs/linux.md#профилирование-приложений) |
| Load an eBPF filter from a guest process | [Guest example](os/user/src/bin/linux-bpf-probe.rs) · [Implementation and running](docs/linux.md#ebpf) |
| Test IPv4/TCP in the guest | [Guest TCP](os/README.md#гостевой-tcp) |
| Lock a range of a file from a guest program | [Range locks](os/user/README.md#блокировки-диапазонов) |
| Read or write a list of buffers from a guest program | [Vectored input and output](os/user/README.md#векторный-ввод-и-вывод) |
| Read or write a file in the background from a guest program in Rust | [File I/O and queues](os/README.md#ввод-вывод-и-очереди) |
| Measure time or suspend a process | [POSIX clocks](os/user/README.md#часы-posix-и-ожидание) |
| Update a file's access or modification time | [File timestamps](os/user/README.md#временные-метки-файлов) |
| Read a directory from a guest program in C | [Directory streams](os/user/README.md#потоки-каталогов-в-c) |
| Get an absolute path with symlink resolution | [Canonical path](os/user/README.md#канонический-путь) |
| Change the environment of a guest program in C | [Process environment](os/user/README.md#окружение-процесса-в-c) |
| Learn the guest OS limits from a program | [System limits](os/user/README.md#пределы-системы) |
| Measure the time of a guest program | [time command](os/programs/README.md#измерение-времени-команды) · [C and Rust interfaces](os/user/README.md#процессорное-время) |
| Wait for the result of a child process | [Process creation and waiting](os/user/README.md#создание-процесса-и-ожидание) |
| Read process state through the file system | [/proc process directory](os/README.md#каталог-процессов-proc) |
| Share memory between independent processes | [POSIX named shared memory](os/user/README.md#именованная-общая-память-posix) |
| Wait for an event from another process | [Unnamed semaphores](os/user/README.md#безымянные-семафоры-posix) · [Named semaphores](os/user/README.md#именованные-семафоры-posix) |
| Handle byte strings and buffers in C | [C string functions](os/user/README.md#строки-и-буферы-c) |
| Order Russian text in the guest OS | [LC_COLLATE](os/user/README.md#сортировка-текста) · [Comparison module](os/collation/src/lib.rs) |
| Set response rules for the guest locale | [localedef example](os/user/README.md#локали-и-кодировки) · [Compiler](os/programs/src/bin/localedef.rs) |
| Handle a signal and learn its source | [Signals within a process](os/user/README.md#сигналы-внутри-процесса) |
| Connect a file server or understand the OS namespace | [9P-based OS architecture](os/9p.md) |
| Share buffers between processes or display a frame on screen | [Sysmem, POSIX, and 9P](os/sysmem.md) |
| Open an OpenType font and draw text in GDI | [Fontations](os/gdi.md#fontations-и-opentype) |
| Render a vector scene on Hercules | [Vello CPU](os/gdi.md#векторная-графика-с-vello-cpu) |
| Load a shared library in guest Rust | [Dynamic loading](os/user/README.md#динамическая-загрузка) |
| Trace the creation of a pseudoterminal pair and byte exchange | [Pseudoterminal export](os/9p.md#экспорт-псевдотерминалов) |
| Boot the guest OS with an exFAT volume | [exFAT server and guest verification](os/9p.md#корень-exfat) |
| Open the network tree `/net` in a separate space and change routes via AF_NETLINK | [Guest example](os/net/examples/network-route-probe.rs) · [Request handling by the 9P network server](os/net/src/ninep/route.rs) · running `make -C os linux-netlink-check` |
| Transfer data between processes via a local socket | [Stream sockets](os/user/README.md#локальные-потоковые-сокеты) · [Datagrams](os/user/README.md#локальные-датаграммы) · [Message-boundary connections](os/user/README.md#соединения-с-границами-сообщений) |
| Trace message selection in a System V queue | [Queue domain and verification](os/user/README.md#очереди-сообщений-system-v) |
| Trace message selection by priority | [POSIX named queues](os/user/README.md#именованные-очереди-posix) |
| Trace blocking of a System V operation array | [Semaphore set domain](os/user/README.md#наборы-семафоров-system-v) |
| Trace removal of an attached System V segment | [Shared memory domain](os/user/README.md#общая-память-system-v) |
| Run a shell or write a guest utility | [User programs](os/programs/README.md) |
| Clear or initialize the guest terminal | [tput utility](os/programs/README.md#управление-терминалом) |
| List a guest directory | [ls utility](os/programs/README.md#просмотр-каталогов) |
| Find processes using a file | [fuser utility](os/programs/README.md#поиск-процессов-по-файлу) |
| Evaluate an expression with high precision | [bc utility](os/programs/README.md#десятичные-вычисления) |
| Process text records in the guest | [awk utility](os/programs/third-party/one-true-awk/README.md) |
| Expand macro files in the guest | [m4 utility](os/programs/third-party/openbsd-m4/README.md) |
| Generate C parsers in the guest | [yacc utility](os/programs/third-party/openbsd-yacc/README.md) |
| Generate C scanners in the guest | [lex utility](os/programs/third-party/openbsd-flex/README.md) |
| See which machine properties are proven | [Lean model and proofs](verification/README.md) |

<a id="первый-запуск"></a>

## First launch

The default build requires Cargo and Rust ≥ 1.89. The interactive terminal works without SDL. Run from the project root

```sh
cargo build --release
target/release/dcpu32 asm examples/hello.s /tmp/hello.dcpu
target/release/dcpu32 run /tmp/hello.dcpu
```

In the interactive terminal, `Hi` will appear on the amber VT510 screen. After HALT, press Enter to exit. When stdout is redirected, the program outputs the bytes `Hi\n`. Information about HALT, PC, and the number of completed instructions is printed to stderr. By default, the board gets 64 MiB of RAM, executes a flat image from physical address 0, and starts in K.

<a id="пользовательская-программа"></a>

### User program

```sh
target/release/dcpu32 asm examples/handler.s /tmp/handler.dcpu
target/release/dcpu32 asm-elf examples/argv.s /tmp/argv.elf
target/release/dcpu32 elf-info /tmp/argv.elf
target/release/dcpu32 run /tmp/handler.dcpu 100 --user /tmp/argv.elf --arg Q
```

The guest outputs the character `Q`. The program reads `argv[1]` through the user MMU. The SYS instruction transfers control to machine code from `handler.s`, which writes a byte to the UART, returns via ERET, and halts the machine on the second SYS. The numbers of these two services belong to the example. A kernel for your own OS can be loaded from the normal reset point with the command `run`.

The `--user` parameter enables the boot harness. It validates a static ELF according to the ABI, loads segments with pages of the required permissions and zero BSS, allocates a user stack, fills the startup block, and transfers control to U with IRQs enabled. The file name forms `argv[0]`, repeated `--arg` and `--env` add arguments and environment. TVEC points to the start of the passed handler in physical RAM, and a separate page serves as the K stack. These physical frames belong to the kernel. The command `asm-elf` builds a static image with a single RX segment at VA 0x00400000. The loader also accepts multi-segment profile images.

<a id="приложение-на-rust"></a>

### Rust application

Guest applications are built by rustc with the built-in target `dcpu32-unknown-none-elf`. First build the [compiler and guest core library](tools/rustc-dcpu32/README.md).

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
cargo build --release --workspace --locked
DCPU32_GUEST_CARGO="$PWD/tools/rustc-dcpu32/guest-build.py" \
    target/release/dcpu32-rust build --manifest-path guest/hello/Cargo.toml --bin hello --output /tmp/hello.elf
target/release/dcpu32 asm examples/handler.s /tmp/handler.dcpu
target/release/dcpu32 run /tmp/handler.dcpu 100000 --user /tmp/hello.elf --arg --upper --arg rust
```

The guest outputs `hello: RUST` and a newline. You can start your own package from the [hello source](guest/hello/src/main.rs). [Building and binary compatibility boundaries](docs/rust-apps.md) · [Guest library API](docs/guest-sdk.md)

<a id="терминал-dec-vt510"></a>

### DEC VT510 terminal

The `run` command selects VT510 when stdin and stdout are connected to an interactive terminal. It also works over SSH with an allocated TTY. For a separate amber window, install the SDL3 development library and build with `--features sdl3`. Both variants use the same model of the screen, keyboard, and DEC responses. The example guest application reads the cursor position response and then accepts input via the UART. [Running, controls, and VT510 compatibility](docs/vt510.md)

<a id="цветной-дисплей-virtio-gpu"></a>

### VirtIO-GPU color display

`make -C os virtio-gpu` loads the microkernel and opens an SDL3 color monitor. The guest example draws the primary frame in Sysmem and shows a separate plane via POSIX and 9P. The screen mode is 2560×1440, 8 bits per RGB channel. [Running, planes, and the guest driver](docs/virtio-gpu.md)

The board also supports VirtIO for disk, keyboard and mouse, sound, a host directory, and Ethernet. [Launch flags, POSIX interfaces, and guest checks](docs/virtio-devices.md)

<a id="видеокарта-hercules"></a>

### Hercules video card

`--hgc` installs the Hercules GB101 card and opens a monochrome amber SDL3 monitor. The guest program controls 6845 and fills video memory via MMIO. The card displays text 80×25 or graphics 720×348. [Running the example and HGC registers](docs/hgc.md)

The guest `MessageBeep` sends a signal via `/dev/speaker`. It sounds when the USER demo is launched with `--hgc` and an available audio output device. [Running the USER demo](os/win-user.md) · [SDL3 audio adapter](src/speaker_audio.rs)

<a id="запуск-и-устройства"></a>

## Running and devices

`dcpu32 --help` lists the parameters. An optional number immediately after the image name in the `run` and `trace` commands sets the step limit (default 10 million). A completed instruction and an exception entry count as separate steps. In `run` mode, an exhausted limit, an unawakened wait, and Fatal return an error, with the CPU state on stderr. In `trace` mode, the last states, including Fatal, remain as trace data.

- `--ram-mib 16` selects the RAM size in MiB. The physical board accepts from 16 to 1024 MiB. Through the Rust API, any size in this range that is a multiple of a page is allowed.
- `--vt510` explicitly selects VT510 in a TTY. `--sdl3` opens a window when built with the feature of the same name. In the terminal, `Ctrl+]` closes the session.
- `--hgc` selects the Hercules monitor when built with the `sdl3` feature. `--hgc-printer NEW_FILE` saves the parallel port bytes to a new file.
- `--console` enables real time and input from stdin. The host clock generates TICK in microseconds, and bytes arrive in the UART FIFO. This allows the timer and input to be handled also during WFI. Echo and line-input settings are determined by the host terminal.
- `--events FILE` sets a deterministic stream of external events. Each line contains an ordinal boundary, a kind, and a decimal value, for example `0 rx 65` or `12 tick 1000`. Boundary 0 precedes the first instruction. Lines are ordered by step number; multiple events at the same boundary are applied in file order. To wake after WFI, the event must be presented at the reached boundary. In replay mode, time advances only by TICK.
- `--disk FILE` and `--disk-ro FILE` attach a file of whole sectors of 512 bytes. The file adapter reads sectors on demand and keeps modified sectors in memory until the session ends. The CLI flushes changes to the file and verifies the synchronization result even when stopped by the limit. Concurrent read sessions are allowed; a writing session uses an exclusive lock. For a library session, call `Board::flush_disk()`. On a flush error, the object retains the changes for retry. An abnormal host termination may interrupt disk saving.
- `--ethernet 127.0.0.1:12000 127.0.0.1:12001` connects the virtual Ethernet PIO to a node at the second UDP address. The `cargo test --test ethernet` check starts the guest image and exchanges frames with the local node. [Ethernet registers](docs/platform.md#ethernet-pio)
- `run --block-cache` enables the decoded block cache. For example, `dcpu32 run image.bin 10000000 --block-cache`. A comparison of modes on the guest OS is described in [emulator measurements](docs/performance.md).
- `--no-cache` disables the TLB and the decode cache. The `trace IMAGE STEPS` command writes one line per architectural step. The order of the 34 fields is consistent with the [Lean model](verification/README.md). For machine comparison, UART is not mixed into the trace stdout.

<a id="структура"></a>

## Structure

| Directory | Responsibility |
|---|---|
| [crates/domain](crates/domain/src) | ISA, CPU, MMU and the `Bus` bus contract |
| [crates/application](crates/application/src) | Machine execution and process loading through the `BootMemory` port |
| [crates/adapters](crates/adapters/src) | Board and devices, file disk and assembler |
| [crates/elf](crates/elf/src/lib.rs) | Shared ELF32 format for the linker and loader |
| [crates/adapters/src/ethernet.rs](crates/adapters/src/ethernet.rs) / [src/ethernet.rs](src/ethernet.rs) | Ethernet PIO buffers and external UDP transport |
| [os/net/](os/net/src/bin/network-server.rs) | Guest TCP service over 9P. Startup and verification are described in the [OS guide](os/README.md#гостевой-tcp). |
| [crates/virtio-gpu](crates/virtio-gpu/src) / [MMIO transport](crates/adapters/src/virtio_gpu.rs) / [SDL3 window](src/virtio_monitor.rs) | VirtIO-GPU 2D resources, command queue and color screen |
| [crates/hgc](crates/hgc/src) / [src/hgc_monitor.rs](src/hgc_monitor.rs) | Hercules GB101 model and amber SDL3 monitor |
| [crates/adapters/src/speaker.rs](crates/adapters/src/speaker.rs) / [src/speaker_audio.rs](src/speaker_audio.rs) | Board system speaker and audio output via SDL3 |
| [crates/vt510](crates/vt510/src) | DEC streaming protocol, page memory and key encoding |
| [crates/vt510-tty](crates/vt510-tty/src) / [crates/vt510-window](crates/vt510-window/src) | Terminal views in TTY and SDL3 window |
| [Guest Curses](os/user/src/curses) | Text windows via POSIX TTY and VT510 · [C API and startup](os/README.md#curses) |
| [src](src) | CLI assembly from concrete adapters and the public library facade |
| [tools/dcpu32-rust](tools/dcpu32-rust) | Cargo project build and DCPU-32 machine code generation |
| [guest](guest) | Separate Cargo workspace with the SDK and the `hello` application |
| [os/pmgre](os/pmgre/src/lib.rs) | PMGRE raster operations over device color and palette |
| [os/gpi](os/gpi/src/lib.rs) | Presentation space OS/2 1.1 · [example, frame path through POSIX and 9P, and startup](os/gpi.md) |
| [Native PM desktop](os/pm-desktop.md) | Five graphical utilities for the guest 9P session. Run `make -C os pm-desktop`. |
| [GPI printing on LPT1](os/programs/src/gpi_printer.rs) | Direct and buffered IBM 4201 output via POSIX and 9P · [HDC opening and verification](os/gpi.md#текущее-покрытие) |
| [GPI print queue](os/programs/src/bin/gpi-spooler.rs) | User service for ready IBM_Q_STD jobs · [startup and guest verification](os/gpi.md#служба-очереди-печати) |
| [PMWIN.DLL](os/pmwin.md) | Native Presentation Manager message queue · DLL loading via POSIX and 9P · `make -C os pmwin-check` |
| [PMGRE segments](os/user/src/ninep/gre_segments.rs) | Graphics service shared memory and allocation by PID · [guest allocation scenario](os/programs/src/bin/gpi-demo.rs), startup `make -C os gpi-check` |
| [os/gdi](os/gdi/src) | 32-bit contexts, graphics objects and GDI rasterization in guest applications |
| [os/win-user](os/win-user/src) | 32-bit windows and repainting via GDI · [USER startup, interprocess messages and clipboard via 9P](os/win-user.md) |
| [os/ne-resources](os/ne-resources/src/lib.rs) | Shared NE resource table for USER strings and GDI fonts |
| [GDI font directory](os/user/src/ninep/font_session.rs) | Shared NE font registrations via `/dev/gdifontctl` and `/dev/gdifonts` · [guest startup and scenario](os/gdi.md) |
| [os](os/README.md) | Microkernel, POSIX service, 9P servers and [guest program startup](os/README.md#как-запускается-новая-программа) |
| [Descriptors and exe in procfs](os/user/src/filesystem/proc_links.rs) | Reopening a held file via `/proc/self/fd`. [Guest verification](os/user/src/bin/linux-proc-probe.rs) — `make -C os linux-proc-check`. |
| [cgroups v2 via 9P](os/user/src/ninep/boot/cgroup.rs) / [scheduler](os/kernel/src/scheduler/cgroup.rs) / [page accounting](os/arch/dcpu32/memory/frames.rs) | CPU and RAM controllers in `/sys/fs/cgroup`. [Two-process verification](os/user/src/bin/linux-cgroup-probe.rs) — `make -C os linux-cgroup-check`. |
| [io_uring](os/user/src/io_uring) / [POSIX service queues](os/user/src/server/io_uring.rs) | Asynchronous I/O via sysmem, shared by threads and processes. [Guest verification](os/user/src/bin/linux-uring-probe.rs) — `make -C os linux-uring-check`. |
| [cgroups v2 controllers](os/kernel/src/scheduler/cgroup.rs) / [9P service](os/user/src/ninep/boot/cgroup.rs) | Limit CPU and memory of a process group via `/sys/fs/cgroup`. [Guest example](os/user/src/bin/linux-cgroup-probe.rs) — `make -C os linux-cgroup-check`. |
| [os/rootfs](os/rootfs/etc) | Files of the `/etc` guest shell's standard disk · [first startup](os/README.md#первый-запуск) |
| [verification](verification/README.md) | Executable Lean model and proven properties |

The dependency direction is checked by Cargo. Port contracts and load order are described in the [emulator architecture](docs/architecture.md).

<a id="проверка"></a>

## Verification

```sh
cargo test --workspace --locked
cargo build --workspace --release --locked
(cd verification && lake build)
python3 scripts/conformance.py
make -C tools/llvm-dcpu32 check
cargo bench --bench performance
```

To check the model, Lean 4.35.0 with Lake in PATH is required; to compare traces, Python 3.10 or newer. Rust tests and emulator startup are self-contained. The harness compares Lean with Rust with caches enabled and disabled, including on ASID switching, write replay after COW, and device event handling. Trace comparison establishes correspondence on this corpus. The objects of the universal proofs are listed in the Lean guide.

<a id="документация"></a>

## Documentation

| Document | Content |
|---|---|
| [ISA 1.0-draft](docs/isa.md) | Encoding, MMU, CSR, U/K, precise exceptions |
| [Board](docs/platform.md) | Cold boot, RAM, clock, UART, sector I/O |
| [ABI](docs/abi.md) | ILP32, IPC registers, stack, arguments, program format |
| [Assembler](docs/assembler.md) | Syntax, labels, directives and load address |
| [Test cases](docs/conformance.md) | Expected states and boundaries of formal verification |
| [Measurements](docs/performance.md) | Methodology, host, verified results and raw durations of guest workloads |

The guest OS loads static ELFs and supports processes, console and anonymous pipes. The `make -C os shell` command starts the shell with an archive root and a mutable `/tmp`, exported by a separate 9P2000.L service. The `make -C os exfat-image` profile mounts a mutable exFAT volume via 9P. The interfaces are described in the [OS guide](os/README.md).

<a id="лицензия"></a>

## License

The project is distributed under the [MIT license](LICENSE).
