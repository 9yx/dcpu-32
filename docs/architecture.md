English · [Русский](architecture.ru.md) · [简体中文](architecture.zh-Hans.md) · [日本語](architecture.ja.md)

<a id="архитектура-эмулятора"></a>

# Emulator architecture

At the center of DCPU-32 is the architectural transition `Cpu::step`. It takes port `Bus` and modifies the state of a single CPU. The package with this code is built with `#![no_std]` and has no Cargo dependencies. This allows the same ISA rules to be executed with a virtual board controlled by a test bus or another physical memory implementation. [Domain](../crates/domain/src/lib.rs) · [Bus port](../crates/domain/src/ports.rs)

<a id="границы-пакетов"></a>

## Package boundaries

| Package | Responsibility | Allowed direct project dependencies |
|---|---|---|
| `dcpu32-domain` | Instructions, ALU, CPU, MMU, exceptions and the physical bus contract | None |
| `dcpu32-application` | Step, run to budget, trace and initial state of the user process | `domain` |
| `dcpu32-adapters` | Virtual board, RAM and MMIO, block media, assembler and boot preparation | `application`, `domain`, `elf`, `hgc`, `virtio-gpu` |
| `dcpu32-elf` | Validation and writing of ELF32, construction of the start block | None |
| `dcpu32-virtio-gpu` | 2D resources, DMA pixel transfer, frame display and cursor | None |
| `dcpu32-hgc` | Hercules GB101 registers and 6845, video memory, raster and parallel interface | None |
| `dcpu32-vt510` | DEC model, pages, UART responses and key encoding | None |
| `dcpu32-vt510-tty` | Display in the host terminal and input | `vt510`, crossterm |
| `dcpu32-vt510-window` | Optional window with a bitmap font | `vt510`, SDL3 when the feature is enabled |
| `dcpu32` | CLI build entry point, stable library API, end-to-end tests and measurement bench | `adapters`, `application`, `domain`, `vt510`, `vt510-tty`, optionally `vt510-window` and SDL3 |
| `dcpu32-rust` | Building guest Rust programs, ELF linking and preparation of profiling tables from DWARF | `elf`, `addr2line`, `gimli` |

The domain and the application layer are built with `#![no_std]`. For boot error texts, the application layer uses `alloc`. Cargo builds each layer separately. For example, the source of the boot script from `dcpu32-application` has access to `Bus`, but importing `dcpu32_adapters::board::Board` in this package will not resolve. Adding a reverse edge to the adapters would form a cycle. The linker and the emulator use a shared ELF package. The guest programs directory is excluded from the host workspace. [Workspace manifest](../Cargo.toml)

<a id="исполнение-и-устройства"></a>

## Execution and devices

The CLI reads the image, creates the board and selects the caching mode. For a disk image it attaches `FileDisk`. Ordered replay events or events from the clock and terminal are delivered to the board at guest step boundaries. Within this build the following contracts operate.

With `run --block-cache`, the `Cpu::run` method uses up to 1024 decoded blocks of 32 words. Before entering a block, the CPU translates the virtual PC with an execution permission check. The cache key is the physical address of the block start. Fetching is limited to the page, and execution is limited to the remaining step budget. The executor checks permitted IRQs before each instruction. `FENCEI` marks the cache for clearing before the next entry, including when alternating `step` and `run`. Both paths call the shared instruction implementation. The Cargo feature `block-cache` adds dynamic memory allocation support in the domain and is enabled in the CLI build. [Block executor](../crates/domain/src/cpu/blocks.rs) · [CPU instructions](../crates/domain/src/cpu.rs)

1. **Input operations** — `Machine<B>::step`, `run` and `trace_step`. They are available as typed library methods. The CLI and tests call them directly. Tracing temporarily wraps the bus and observes the same processor execution. [Scenarios](../crates/application/src/runtime.rs)
2. **Physical bus** — `Bus::ram_word` for fetching and table walking, `read` and `write` for data, `pending` for interrupts. The CPU checks the virtual address, permissions and access width. The bus checks the physical address and MMIO validity before the side effect. [CPU](../crates/domain/src/cpu.rs) · [Board](../crates/adapters/src/board.rs)
3. **Sector medium** — a separate port `SectorStore` used by the PIO controller inside the board adapter. It can be bound to memory, a file or a test error source. The file adapter owns the descriptor, the lock and deferred writes. The CLI calls `flush_disk` before ending the session. [Medium adapters](../crates/adapters/src/disk.rs) · [CLI build](../src/main.rs)
4. **Hercules GB101** — the board translates MMIO accesses into operations on the card's ports and VRAM, passes `TICK` to the raster controller and receives printer IRQs. The monitor receives a frame of intensities and displays it via SDL3. [Card model](../crates/hgc/src/lib.rs) · [SDL3 monitor](../src/hgc_monitor.rs) · [Guest contract](hgc.md)

<a id="форматы-и-запуск-пользовательского-процесса"></a>

## Formats and launching the user process

The assembler translates text into machine words, obtaining the format of each instruction from the domain ISA description. Changing a decoding rule requires changing its owner in the domain. Both the library and the compiler can use the type `dcpu32::isa::Op`. [Assembler](../crates/adapters/src/assembler.rs) · [ISA](../crates/domain/src/isa.rs)

The ELF adapter validates headers, segments, virtual ranges, the start block and page permissions. The launch adapter converts the result into memory regions, an entry point and initial registers. The `boot::start` scenario takes ownership of a bus ready for loading, places pages through port `BootMemory` and creates `Machine<B>`. On a setup error, the partially prepared machine remains inside the call and is destroyed. The scenario has no file names, system clocks or concrete board type. [ELF](../crates/elf/src/lib.rs) · [Launch preparation](../crates/adapters/src/user.rs) · [Loading](../crates/application/src/boot.rs)

The root package re-exports the former modules `assembler`, `board`, `cpu`, `elf`, `isa`, `ports`, `runtime` and `user`. Therefore dependent programs have access to the former paths, including `dcpu32::user::load`. [Facade](../src/lib.rs)

<a id="проверка-границ"></a>

## Boundary verification

From the workspace root, run

```sh
cargo metadata --locked --offline --format-version 1
python3 scripts/check-architecture.py
cargo tree --workspace --depth 1 --edges normal
cargo test --locked --offline
```

The `resolve.nodes` array in the Cargo output gives the actual build edges. By default, the facade, the three layers, the guest program build tool and their documentation are tested. To run a specific program, you can explicitly select it with the command `cargo run -p dcpu32` or `cargo run -p dcpu32-rust`.
