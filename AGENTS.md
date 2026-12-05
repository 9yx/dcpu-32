English · [Русский](AGENTS.ru.md) · [简体中文](AGENTS.zh-Hans.md) · [日本語](AGENTS.ja.md)

<a id="правила-проекта-dcpu-32"></a>

# DCPU-32 project rules

<a id="гексагональная-архитектура"></a>

## Hexagonal architecture

A strict hexagonal architecture is mandatory for the emulator, microkernel, user services, and tools.

- Direct dependencies inward. The domain contains rules and invariants, the application layer organizes scenarios. Inbound adapters call these scenarios, outbound adapters implement ports defined by the consumer in the inner layer. Wire concrete implementations together at the program's composition point.
- In the microkernel, keep scheduling rules, IPC delivery, and privilege management separate from trap entry code, CPU registers, and page table operations. In user services, separate POSIX semantics from message transport and device access. For example, file descriptor validation can be tested on the host without a UART.
- Reflect these boundaries in the package or module structure. Use existing ports and loaders. A function is sufficient for a port if it expresses the entire required contract.
- When changing dependencies of the host workspace or OS, verify the Cargo graph via `python3 scripts/check-architecture.py`. Test domain rules in isolation, and adapter interaction with an end-to-end test through the real entry point.

The emulator's package boundaries are described in the [project architecture](docs/architecture.md).

<a id="9p-в-гостевой-ос"></a>

## 9P in the guest OS

9P2000.L defines the common file access contract for storage, devices, and user services. POSIX file operations go through the namespace and the 9P client. When porting an existing subsystem, reuse its implementation behind a 9P server and verify that the guest application receives data through that server.

The microkernel provides transport, isolation, and process operations. The 9P format, mounting, and file policies belong to user components. Preserve POSIX/SUS semantics, including permission checks during path traversal and shared offsets after `dup` and `fork`. [9P-based OS architecture](os/9p.md)

<a id="структура-для-новичка"></a>

## Structure for newcomers

Name directories by their responsibility. When adding a subsystem, update the map in the root README. Indicate where the entry point is, how to run a minimal example, and which files to follow to trace one real scenario. Place shared contracts with their owner so the reader understands where to change behavior.
