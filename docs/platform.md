English · [Русский](platform.ru.md) · [简体中文](platform.zh-Hans.md) · [日本語](platform.ja.md)

<a id="dcpu-32--спецификация-платформы-v1"></a>

# DCPU-32 • Platform Specification v1

This version describes a single-processor machine with byte-addressable physical memory. Numbers prefixed with `0x` are hexadecimal. Range boundaries are inclusive. The ISA defines the rules for instruction execution, address translation, exceptions and return to user mode. This document defines the observable board operations that an OS kernel or driver can work with.

<a id="память-и-загрузка"></a>

## Memory and boot

| Physical addresses | Purpose |
| --- | --- |
| `0x00000000 … RAM_BYTES−1` | Contiguous RAM with read, write and instruction fetch |
| `RAM_BYTES … 0xfffdffff` | Unserviced range |
| `0xfffe0000 … 0xfffeffff` | Hercules video memory, if the card is installed |
| `0xffff0000 … 0xffff0fff` | Board information and interrupt controller, K only |
| `0xffff1000 … 0xffff1fff` | Monotonic timer, K only |
| `0xffff2000 … 0xffff2fff` | UART console |
| `0xffff3000 … 0xffff3fff` | PIO block device |
| `0xffff4000 … 0xffff4fff` | Hercules registers, if the card is installed |
| `0xffff5000 … 0xffff5fff` | System speaker |
| `0xffff6000 … 0xffff6fff` | Host entropy source |
| `0xffff7000 … 0xffff7fff` | Ethernet PIO, if the device is connected |
| `0xffff8000 … 0xffff8fff` | [VirtIO-GPU MMIO v2](virtio-gpu.md), reading the signature returns 0 when no card is present |
| `0xffff9000 … 0xffffffff` | Reserved, accesses cause a bus error |

`RAM_BYTES` is a multiple of 4096, minimum 16 MiB, maximum 1 GiB, default 64 MiB. The size and presence of the medium are fixed at power-on. In RAM, the least significant byte of a multi-byte value is at the lowest address. Empty RAM and device reset provide a reproducible start.

The loader accepts a flat kernel image as a sequence of bytes. On cold start it checks that the image fits in RAM, zeroes all RAM, copies the image bytes from physical address 0 without reordering and transfers control to the CPU. An oversized image is rejected before launch. No header, partition table, signature or initial stack record is required. The loader does not read the disk. The kernel provides the initial instruction at address 0 and, if necessary, loads files or another image from the disk itself.

The CPU starts in K, `PC=0`, external interrupts disabled (`STATUS.IE=0`), general-purpose registers, stack pointer and mutable CSR fields zeroed. The board reports its version via BOARD_VERSION. K uses direct physical addresses. Before using the stack, the kernel sets its own SP in RAM. Before entering U, it configures the trap handler and page tables per the ISA. The page size is 4096 bytes. The U space is always translated.

<a id="контракт-шины"></a>

### Bus contract

* A RAM operation must fit entirely within RAM. The CPU alignment constraints are defined by the ISA. Accesses to nonexistent physical addresses cause a physical access fault.
* On device pages, only the described registers are available. Offsets are counted in bytes from the start of the page. A single transaction with a register reads or writes a whole aligned 32-bit little-endian word. Hercules video memory accepts aligned accesses of 8, 16 and 32 bits. An incorrect size, alignment, direction, offset or privilege level causes an access fault. A faulty transaction does not change device state.
* Instruction fetch and physical accesses by the hardware page-table walker are permitted only to RAM. The bus rejects a request to MMIO before accessing the device. If the page of the table itself is unavailable, the CPU reports PageFetch, PageRead or PageWrite according to the original operation. If translation to an MMIO physical page succeeds, a fetch causes AccessFetch if the write contained X, otherwise PageFetch. A fetch from K by an MMIO physical address causes AccessFetch. A driver in U gains access to the UART or disk only through an explicitly granted unprivileged **non-executable** page with the required read or write permission. Mapping an executable page to MMIO does not give U access to the device. Board and timer pages additionally check K mode on every access.
* Unused register bits read as zeros. When writing a control word, all undescribed bits must be zero, otherwise an access fault occurs with no partial effect. For registers with an acknowledge bitmask, writing zero does nothing. Device commands are synchronous. By the time the instruction completes, both the operation result and the interrupt levels it causes are available to the guest. There is no MMIO buffering or reordering.

<a id="источник-энтропии"></a>

## Entropy source

An aligned 32-bit read from address `0xffff6000` returns three new bytes from the host OS cryptographic generator. Bit 31 is one on success, bits 23–0 contain the bytes from least to most significant, bits 30–24 are zero. A zero word indicates source failure. Each read is independent and consumes data exactly once. A write, access to other offsets and access of a smaller width cause a bus error. No interrupts are used.

The loader maps the page read-only and non-executable into the address spaces of the POSIX service and, if present, the Hercules service. Ordinary applications and the archive service do not receive this mapping.

<a id="внешние-события-и-время"></a>

## External events and time

The external environment delivers to the board an ordered stream of events `TICK(Δ)` and `RX(byte)`. The time delta is an unsigned 64-bit number of microseconds. An event is applied in its entirety at an instruction boundary. Multiple events are processed in presentation order before the next CPU interrupt poll. Events cannot interleave between a device command check and its side effects. A single CPU step by itself does not change time.

The board accepts events also when the CPU is waiting in `WFI`. After an external level change, the CPU re-checks the wake condition per the ISA. The real-time clock adapter converts host time into a sequence of `TICK`, and terminal input into `RX`. For reproduction, the values, the order of events, and the instruction boundaries at which they were presented must be saved. Thus the time model remains uniform for tests, interactive runs, and a halted CPU.

<a id="плата-и-прерывания"></a>

## Board and interrupts

Base `0xffff0000`. In the tables, R means read, W means write.

| Offset | Register | Access | Value |
| --- | --- | --- | --- |
| `0x00` | BOARD_VERSION | R | `1` |
| `0x04` | RAM_BYTES | R | Size of physical RAM in bytes |
| `0x08` | IRQ_RAW | R | Current source levels |
| `0x0c` | IRQ_MASK | R/W | Bit `1` enables delivery of the corresponding source, reset `0` |
| `0x10` | IRQ_PENDING | R | `IRQ_RAW & IRQ_MASK`; the value matches CSR `IP` |
| `0x14` | IRQ_ACK | W | Ones acknowledge the selected sources |

| Bit | Source | Level condition | Effect of IRQ_ACK acknowledgement |
| --- | --- | --- | --- |
| 0 | Timer | TIMER_PENDING | Clears TIMER_PENDING |
| 1 | UART | UART_IE and (RX_READY, OVERRUN, FRAME_ERROR or PARITY_ERROR) | Clears OVERRUN; bytes remain in the queue |
| 2 | Disk | DISK_IE and DONE | Clears DONE; RESULT remains available |
| 3 | Hercules printer | Card installed, after the printer ACK a request is latched with IRQ enabled | Clears the printer request |
| 5 | Ethernet | Bits common to `IRQ_ENABLE` and `IRQ_STATUS` Ethernet are set | Clears `TX_DONE`; the received frame remains in the buffer |
| 6 | VirtIO-GPU | Unacknowledged completion in the queue with notifications enabled | The level clears the InterruptACK record in the device |

In IRQ_MASK and IRQ_ACK, bits `0x7` are always allowed. An installed Hercules adds bit `0x8`, a connected Ethernet adds `0x20`, VirtIO-GPU adds `0x40`. For sources 0–5, acknowledgement acts on the source even when the IRQ_MASK bit is zero and matches the device's local acknowledgement. Reading the controller registers has no side effects. When the processor IE is zero, the IP register still shows the requests enabled by the board. When IP is nonzero, the controller asserts the common external interrupt line, which the CPU accepts per the ISA rules. Entering the handler does not acknowledge the source. Simultaneous requests are visible in a single mask; the OS chooses the service order. To deliver an event to a user driver, the kernel may temporarily mask its source until the queue is drained or the result is read.

## Ethernet PIO

Base `0xffff7000`. The device receives and transmits Ethernet frames from 14 to 1514 bytes, including the header and without FCS. One buffer is allocated per direction. Registers and buffers use aligned 32-bit little-endian operations. The first byte of the frame lies in the low bits of the first word.

| Offset | Register | Access | Value |
| --- | --- | --- | --- |
| `0x000` | VERSION | R | `1` |
| `0x004` | RX_LENGTH | R | Frame size, or `0` when the buffer is free |
| `0x008` | RX_RELEASE | W | `1` frees the buffer |
| `0x00c` | TX_LENGTH | R | Size of the frame being transmitted, or `0` when the buffer is free |
| `0x010` | TX_SUBMIT | W | Transmits a frame of the specified size from the free buffer and clears the previous `TX_DONE` |
| `0x014` | IRQ_ENABLE | R/W | Bit 0 enables the IRQ from `RX_PENDING`, bit 1 — from `TX_DONE` |
| `0x018` | IRQ_STATUS | R/W | Bit 0 shows the presence of a frame, bit 1 — transmission completion. Writing `2` clears completion |
| `0x100 … 0x6fc` | RX_DATA | R | Frame words up to its last byte. The tail of the last word is zero-filled |
| `0x800 … 0xdfc` | TX_DATA | W | Writing is allowed while `TX_LENGTH` is zero |

After `TX_SUBMIT`, the buffer is closed for writing until the host transport takes the frame. At that moment `TX_LENGTH` becomes zero and `TX_DONE` is set. This bit means the buffer is free again. The host delivers incoming frames at instruction boundaries. While RX is busy, the frame remains in the transport queue. Overflow of the transport queue may cause frame loss.

`dcpu32 run IMAGE --ethernet LOCAL_ADDR PEER_ADDR` sets the port and connects UDP by numeric addresses `IP:PORT` or `[IPv6]:PORT`. One datagram contains one Ethernet frame. The size is checked before the frame is published to MMIO. When running two instances, swap their local address and peer address. A live port uses the host clock and is available in `run` mode without `--events`.

For the guest OS, the next layer is a user-space network service with access to the Ethernet page and the IRQ event. It maintains IP state and exports network sessions via 9P. The POSIX service accesses this export when servicing sockets. [Distribution of responsibilities in the OS](../os/9p.md#диалект-и-границы)

<a id="таймер"></a>

## Timer

Base `0xffff1000`. The internal counter NOW has 64 bits, the unit is a microsecond, the initial value is 0. For each `TICK(Δ)`, `NOW := (NOW + Δ) mod 2^64` is performed. The timer is one-shot. While it is armed, the remaining time until expiration is stored.

| Offset | Register | Access | Semantics |
| --- | --- | --- | --- |
| `0x00` | NOW_LO | R | Saves the high 32 bits of the current NOW into an internal snapshot and returns the low bits |
| `0x04` | NOW_HI | R | Returns the high bits of the last snapshot; before the first read of NOW_LO it equals 0 |
| `0x08` | DELAY_LO | R/W | Low 32 bits of the programmable delay |
| `0x0c` | DELAY_HI | R/W | High 32 bits of the programmable delay |
| `0x10` | TIMER_CMD | W | `1` — arm, `2` — cancel, `3` — acknowledge; other values give an access error |
| `0x14` | TIMER_STATUS | R | Bit 0 ARMED, bit 1 TIMER_PENDING |
| `0x18` | EPOCH_LO | R | Low 32 bits of the initial Unix time in microseconds |
| `0x1c` | EPOCH_HI | R | High 32 bits of the same value |

The launch adapter sets EPOCH once before the first instruction. Both words are constant throughout the run. They are read independently, without latching. By default EPOCH is zero, and `--rtc-us` sets the exact value for the run and trace. In modes with host-clock ticks without an explicit mark, the adapter takes the initial time from the host system clock. To reproduce such a run, save the initial EPOCH value together with the events. Events `TICK` still change the NOW counter and the interrupt timer.

After reset, the interrupt timer fields are zero. First both halves of DELAY are programmed, then a write of command 1 atomically clears the previous TIMER_PENDING and replaces the remaining time with the DELAY value. With a zero delay, the TIMER_PENDING flag is set immediately, ARMED equals 0. A nonzero delay arms the timer. Subsequent writes to DELAY change only the value for the next arming.

If `Δ < остаток`, then `TICK` decreases the remainder by Δ. When `Δ ≥ остаток`, the timer is disarmed and TIMER_PENDING is set. The rule compares durations and also applies when NOW crosses zero. The cancel command clears ARMED and resets TIMER_PENDING; acknowledgement clears only TIMER_PENDING. Subsequent ticks do not repeat an expired one-shot request.

<a id="системный-динамик"></a>

## System speaker

Base `0xffff5000`. The device accepts sequences of one or two square-wave tones. For each tone, bits 0–15 hold a nonzero frequency divisor 1 193 182 Hz, bits 16–23 hold a nonzero duration in milliseconds, the remaining bits are zero.

| Offset | Access | Semantics |
| --- | --- | --- |
| `0x00` | R/W | A read returns 1 when there is room in the queue and 0 when full. A write sets the first tone |
| `0x04` | W | Enqueues the first and second tones as one sequence. Zero denotes a single-tone sequence |

The queue holds 16 sequences. Writing the second word without the first, invalid fields, and writing a command to a full queue give a bus error without adding the sequence. The device is available to the driver via a dedicated MMIO page and does not generate interrupts. The host adapter takes sequences in write order. The monitor `--hgc` plays them via SDL3. [Speaker model](../crates/adapters/src/speaker.rs)

<a id="консоль-uart"></a>

## UART console

A [DEC VT510 terminal](vt510.md) can be connected to the UART. The choice of host interface preserves the board registers and the guest's exchange format.

Base `0xffff2000`. The console transmits octets without recoding, echo, or end-of-line processing. On reset, the 8N1 format and divisor 12 are selected. When the UART word width changes, only the selected low data bits are preserved. Reset creates an empty input FIFO with a capacity of 256 bytes; UART_IE and OVERRUN are 0.

| Offset | Register | Access | Semantics |
| --- | --- | --- | --- |
| `0x00` | RX_DATA | R | Extracts the oldest byte in the low 8 bits. On an empty queue returns `0xffffffff` |
| `0x04` | TX_DATA | W | Transmits one byte with the value `0..255` to the output adapter; higher bits must be zero |
| `0x08` | UART_STATUS | R | Bit 0 RX_READY, bit 1 TX_READY (always 1), bit 2 OVERRUN, bit 3 FRAME_ERROR, bit 4 PARITY_ERROR |
| `0x0c` | UART_IE | R/W | Bit 0 enables the IRQ signal from the UART |
| `0x10` | UART_ACK | W | Writing bit 0 clears OVERRUN, bit 1 clears FRAME_ERROR, bit 2 clears PARITY_ERROR |
| `0x14` | UART_BREAK | R/W | Bit 0 sets the BREAK state on the output. After reset it equals 0 |
| `0x18` | UART_MODEM_OUTPUT | R/W | Bit 0 sets DTR, bit 1 sets RTS. After reset both equal 0 |
| `0x1c` | UART_MODEM_STATUS | R | Bits 4–7 show CTS, DSR, RI and DCD. Bits 0–3 latch transitions of the corresponding lines. For RI, a falling edge is latched. Bit 8 latches an incoming BREAK. A read clears the transition and incoming BREAK flags while preserving the line levels |
| `0x20` | UART_RX_COUNT | R | 32-bit cyclic counter of bytes received into the FIFO since reset |
| `0x24` | UART_MODEM_INPUT | R | Levels of CTS, DSR, RI and DCD in bits 4–7. A read preserves the accumulated transitions |
| `0x28` | UART_CONFIG | R/W | Bits 0–5 contain the frame format 8250, bits 8–23 contain a nonzero divisor 115200 Hz. The word width applies to RX/TX bytes |

Each RX event appends a byte to the tail of the queue. When the buffer is full, the **new** byte is lost, OVERRUN is set and remains until acknowledged. RX_READY means the queue is non-empty. Reading the last byte clears RX_READY. While input data remains in the queue, acknowledgement does not clear RX_READY and the line remains active when UART_IE is enabled. Each successful TX write immediately produces one ordered output event. The received value `0xff` is distinct from the empty-queue indicator. The adapter may deliver already-sampled frame samples to the board via `receive_uart_frame`. The board checks the parity bit and the first stop bit according to UART_CONFIG. Samples of a fully low frame produce a BREAK event. On transmission, `take_uart_output` returns frames with the bits, divisor and duration in half-bit-interval units, as well as BREAK transitions. The ordinary console extracts bytes from the same queue via `take_output`.

<a id="блочный-диск-pio"></a>

## PIO block disk

Base `0xffff3000`. The board has one media slot. The media is a sequence of sectors of 512 bytes with 64-bit addressing. An image with an incomplete last sector and an empty image are rejected on attach. Absent media has a capacity of 0. The configuration allows read-only media. Hot swap is not defined in v1.

| Offset | Register | Access | Semantics |
| --- | --- | --- | --- |
| `0x00` | CAPACITY_LO | R | Low 32 bits of the number of available sectors |
| `0x04` | LBA_LO | R/W | Low 32 bits of the sector number for the next command |
| `0x08` | DISK_CMD | W | `1` READ, `2` WRITE, `3` FLUSH. Other values give an access error |
| `0x0c` | DISK_STATUS | R | Bit 0 PRESENT, bit 1 READ_ONLY, bit 2 DONE |
| `0x10` | RESULT | R | Result of the last accepted command |
| `0x14` | DISK_IE | R/W | Bit 0 enables the IRQ signal from the disk |
| `0x18` | DISK_ACK | W | Writing bit 0 clears DONE |
| `0x1c` | CAPACITY_HI | R | High 32 bits of the number of available sectors |
| `0x20` | LBA_HI | R/W | High 32 bits of the sector number for the next command |
| `0x200 … 0x3fc` | DATA[0..127] | R/W | Sector buffer, each aligned word contains four bytes in little-endian |

On reset, LBA, DONE, DISK_IE, RESULT and all 128 buffer words are 0. PRESENT and READ_ONLY describe the attached medium; for an empty slot both are 0. Reading and writing the DATA window does not move the internal cursor. The buffer is accessible regardless of DONE. The device does not access guest RAM.

A valid command can be issued after reset or after acknowledging the previous one. If DONE is still set, writing DISK_CMD yields an access error with no changes. On accepting a command, the disk latches the LBA and performs one operation in full. The result is computed in the following order.

1. For an empty slot, RESULT = 1 (no medium).
2. For READ and WRITE with `LBA ≥ CAPACITY`, RESULT = 2 (sector out of range).
3. For WRITE to a read-only medium, RESULT = 3 (write protection).
4. On a synchronous failure of the medium adapter, RESULT = 4 (I/O error).
5. On success, READ replaces all 512 bytes of the window with the sector contents, WRITE replaces all 512 bytes of the sector with the window contents, FLUSH completes persisting previous writes to the medium. RESULT = 0.

At the end of any accepted command, DONE is set together with RESULT, regardless of DISK_IE. On error, the buffer and the medium contents visible to the guest are preserved. The adapter ensures sector atomicity at the level of the running machine. On a file-backed medium, FLUSH writes the accumulated sectors and calls `sync_data`. Crash durability depends on the host and its medium. Acknowledgment does not clear the result, the window or the LBA. Setting DISK_IE while DONE is already set immediately raises the source line.

<a id="видеокарта-hercules"></a>

## Hercules video card

The card is installed at power-on. The registers, VRAM window, scanout control and parallel port are described in the [Hercules GB101 contract](hgc.md). The board interrupt uses bit 3. Scanout and printer acknowledgment depend on `TICK` events.

<a id="контрольные-последовательности"></a>

## Test sequences

The initial state is a cold start, except where continuation of the previous sequence is explicitly stated. All transactions below are performed in K aligned words unless the mode or size is explicitly stated.

| Input and actions | Expected result |
| --- | --- |
| Default RAM; the image begins with the bytes `12 34 56 78`, the rest of RAM is empty | Before the first step, PC=0, RAM word[0]=`0x78563412`, RAM_BYTES=`0x04000000`, IRQ_PENDING=0 |
| Write IRQ_MASK=1, DELAY_LO=2 and TIMER_CMD=1; deliver TICK(1), then TICK(1) | After the first tick, the timer STATUS is 1, IP=0. After the second, STATUS=2, IP=1 even with the processor STATUS.IE equal to 0. Writing IRQ_ACK=1 gives STATUS=0, IP=0 |
| Deliver TICK(`0xffffffff`), read NOW_LO, deliver TICK(1), read NOW_HI, then NOW_LO and NOW_HI again | The reads return `0xffffffff, 0, 0, 1`. The low and high parts of each pair belong to the same snapshot |
| IRQ_MASK=2, UART_IE=1, deliver RX(0), RX(255); write IRQ_ACK=2, then read RX_DATA three times | IP remains 2 after the acknowledgment and the first read; the read values are `0, 255, 0xffffffff`. After the second read, IP=0. Writing TX_DATA=65 produces one byte `0x41` |
| Deliver 256 times RX(7), then RX(8); read UART_STATUS, acknowledge UART_ACK=1, read UART_STATUS | The values are 7 and 3. All 256 bytes `7` are retained in the queue |
| RW medium of one zero sector. IRQ_MASK=4, DISK_IE=1, DATA[0]=`0x44332211`, DISK_CMD=2 | RESULT=0, DISK_STATUS=5, IP=4. A repeated command before acknowledgment yields an access error. After DISK_ACK=1, change DATA[0]=0 and issue READ with LBA=0; DATA[0]=`0x44332211`, IP=4 |
| After the previous READ, acknowledge the request, set LBA=1 and issue READ | RESULT=2, DONE=1, DATA[0] is still `0x44332211` |
| With no medium, issue READ | CAPACITY=0, RESULT=1, DISK_STATUS=4 |
| Map the UART page in U as RW without X; deliver RX(42); perform a byte read of RX_DATA, then an aligned 32-bit read | The first access yields an error without extracting; the second returns 42. An attempt to fetch an instruction from the UART physical page always yields an error |
| In U, attempt to write IRQ_MASK=7 through a user RW mapping of the controller | Access error, IRQ_MASK remains 0 |
