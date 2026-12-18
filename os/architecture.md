English · [Русский](architecture.ru.md)

# Operating system architecture

ARM64 is the primary target. QEMU virt boots two small EL0 tasks for the IPC
check. The Lenovo TB128FU profile adds the POSIX service, console, storage
and applications. The DCPU-32 emulator runs a second port of the same kernel.

## From the repository root

| Command | Result |
|---|---|
| `make -C os` | ARM64 virt image in `target/arm64/Image` |
| `make -C os kernel-check` | Host tests for the shared kernel and both CPU ports |
| `make -C os arm64-check` | Kernel tests and the EL0 IPC exchange 41 → 42 in QEMU |
| `make -C os tablet` | TB128FU image in `target/arm64/tablet/Image` |
| `make -C os tablet-check` | Kernel, adapter, console and GPI tests with QEMU |
| `make -C os dcpu32` or `make -C os image` | Emulator image |
| `make -C os run` | DCPU-32 boot with init and the POSIX service |

See [ARM64 setup](arch/arm64/README.md) for the cross compiler and local
board inputs. These targets leave the physical tablet untouched. The emulator
uses the [guest compiler](../tools/rustc-dcpu32/README.md) and its own
[build rules](arch/dcpu32/build.mk).

## Ownership

| Layer | Responsibility |
|---|---|
| [Kernel library](kernel/src/lib.rs) | The target build uses no_std. The compiler forbids unsafe code. The [scheduler](kernel/src/scheduler.rs) owns tasks, IPC and process state. |
| [ABI](abi/src) | Messages and record layouts shared across IPC. |
| [ARM64 adapter](arch/arm64/main.rs) | Trap frames, register translation, context switches and [exec handoff](arch/arm64/exec.rs). The EL0 loader and EL1 use a [shared scratch layout](arch/arm64/exec_layout.rs). |
| [Board setup](arch/arm64/tb128fu/mod.rs) | [FDT validation](arch/arm64/tb128fu/fdt.rs), page tables and [privileged device operations](arch/arm64/tb128fu/services.rs). [QEMU virt](arch/arm64/virt.rs) owns its UART and exit path. |
| [EL0 composition](user/arm64/console.rs) | Wires the [POSIX IPC loop](user/arm64/posix.rs) to [input](user/arm64/terminal/input.rs), output and tracing. Shared [POSIX](user/src/server.rs) and [9P](9p.md) semantics live in userspace. |
| [DCPU-32 adapter](arch/dcpu32/main.rs) | Interrupts, virtual memory and ELF32 loading for the emulator. |
| [ARM64 boot profile](arch/arm64/paired.rs) | Restricts calls by the console, POSIX service and applications. |
| [Khaje drivers](drivers/khaje/src/) | RPM, GPUCC, SMMU and Adreno protocols. The board implements register access. |

## Extending the system

The shared kernel depends only on the ABI. Put CPU adapters under `arch/<cpu>` and board initialization in a board subdirectory. Device protocols and their host tests belong in `drivers/<soc>`. Only the `tb128fu` profile pulls in Khaje. Run `python3 scripts/check-architecture.py` from the repository root to verify both dependency graphs.

To add a board operation, declare its SVC number and role in the [contract](arch/arm64/board_call.rs). The [EL0 adapter](user/arm64/board.rs) issues the call. [Admission](arch/arm64/entry_policy.rs) checks the code address and role. The [EL1 dispatcher](arch/arm64/tb128fu/services.rs) handles authorized operations. POSIX requests use IPC.

## Trace a file read

1. Run `cat /data/test` on a tablet with that file. The application opens the path through the user library. The [ARM64 transport](user/arm64/requests.rs) sends the request via SVC.
2. The [trap adapter](arch/arm64/main.rs) checks admission before narrowing register values to the 32-bit ABI. The scheduler delivers the message and blocks the caller until a reply.
3. The [service loop](user/arm64/posix.rs) calls `Server::request`. POSIX resolves the path through the namespace. The [mount adapter](user/arm64/storage/files.rs) exchanges 9P frames with `Session::handle`. The disk export uses exFAT, a [volume](user/arm64/storage/volume.rs) and [UFS](user/arm64/storage/ufs.rs).
4. The service replies through IPC. A deferred reply lets the loop accept other requests.

## Isolation limits

The console and POSIX service are trusted EL0 tasks sharing memory. This
profile runs the 9P session inside the service. Separate modules do not imply
separate processes. The [monitor](arch/arm64/monitor.rs) checks [role and
code address](arch/arm64/entry_policy.rs) before forwarding RPM and GPU
diagnostics to the EL1 board adapter. The GPU fill test uses an isolated
page. GPI still renders on the CPU.
