English · [Русский](sysmem.ru.md) · [简体中文](sysmem.zh-Hans.md) · [日本語](sysmem.ja.md)

<a id="sysmem-и-разделяемые-буферы"></a>

# Sysmem and shared buffers

The application creates a collection via `/dev/sysmem`, obtains placement parameters and maps the file `/dev/sysmem-buffers/ID` with `mmap(MAP_SHARED)`. For a color screen 2560×1440, `/dev/sysmem-gpu` with XRGB8888 is used. [Output via VirtIO-GPU](../docs/virtio-gpu.md). For output to Hercules, `/dev/sysmem-hgc` is used. This control file is available to the owner of the graphics device.

In Fuchsia, Sysmem negotiates the parameters of the participants and allocates memory that drivers and clients can use. DCPU-32 uses the same principle, and the contract is tied to its own user-level 9P service and POSIX descriptors. [Fuchsia Sysmem model](https://fuchsia.dev/fuchsia-src/development/graphics/sysmem/concepts/sysmem)

<a id="обмен-между-процессами"></a>

## Interprocess exchange

The command `make -C os sysmem-shared-check` loads the microkernel, the POSIX service and the 9P archive server without video devices. In the [guest example](user/src/bin/sysmem-shared-probe.rs), two processes negotiate byte buffers via `/dev/sysmem`. The creator invites the second process by PID and sets its permissions. Each participant submits its own constraints. Memory is allocated once when a common placement is found. In the text profile, control requests are served by the 9P export in the POSIX process; in the graphics profile, by the export of the graphics service.

A byte collection specifies ranges of block sizes and block counts. The distance between the starts of adjacent blocks is always an integer number of pages. Participants map the same pages via POSIX `mmap(MAP_SHARED)`. The write restriction applies when opening and mapping the file. Clients synchronize accesses to the data themselves. The creator's exit preserves the other processes' active mappings.

`bpfprof` uses a single byte collection as a ring for batches of samples. The POSIX service writes data through the open collection file, while the client reads a read-only mapping. [Geometry of the fixed-record ring](abi/src/shared_ring.rs) computes the size and offsets for other protocols on shared pages. [Profiling path](../docs/linux.md#выборка-cpu-и-задержки)

In Rust, the creator calls `PendingCollection::begin`, passes the collection ID to the participants and invites them via `invite(pid, access)`. Each invited process calls `PendingCollection::join` with its own range of sizes and number of buffers. The creator calls `allocate`, after which `map` becomes available to each. Until all invitees have joined, `allocate` returns `EAGAIN`. If there is no common placement, the participants receive `EINVAL`. To pass the ID and notify readiness, the example uses POSIX channels.

<a id="как-проходит-кадр"></a>

## How a frame proceeds

1. The [Sysmem client](user/src/sysmem.rs) passes formats, ranges of width, height and number of buffers, as well as row alignment.
2. The user-level graphics service intersects the request with the consumer's constraints. For HGC this is 720×348. Collections support linear MONO1, XRGB8888 and NV12. The service checks access to the buffer and issues a reference to its pages via the local 9P extension `Tgetpages`. The microkernel allocates and zeroes the pages, and also ensures isolation of mappings.
3. The application writes the frame into the shared pages. The command `present` selects the buffer number. The driver reads these pages and converts the rows into the Hercules hardware format, using brightness for XRGB8888 and the Y plane for NV12. Then it switches the visible page. The consumer uses the existing window composition.
4. Ownership is established by the certified PID when the control file is opened. Each participant opens the buffer file by its own ID with the granted permissions. Closing its control file stops new opens by that ID. Existing file descriptors and mappings hold the memory until their references are released.

<a id="локальный-файловый-контракт"></a>

## Local file contract

The control file is opened for reading and writing. For immediate allocation of a private collection, the request begins with byte 1, followed by nine little-endian words. These are the collection purpose, the lower and upper width bounds, the lower and upper height bounds, the lower and upper buffer-count bounds, the format bitmask, and the row alignment. The response contains the ID, format, width, height, buffer count, row stride, frame length, buffer stride, and total mapping length. To show a frame, byte 2 and a 32-bit buffer index are sent.

For a group, code 5 starts negotiation and returns the collection ID. Code 6 invites a participant by PID and sets access (1 — read, 3 — read and write). Code 7 joins a participant to the collection with its constraints. Commands 5 and 7 pass the same eight constraint fields as for immediate allocation. Code 8 allocates memory, code 9 requests the placement and buffer file ID for the given participant. For the BYTES format (mask 8), the width is given in bytes and the height is one.

MONO1 stores eight pixels per byte, the first in the most significant bit. XRGB8888 stores the B, G, R bytes and an unused X byte. In NV12, the plane with interleaved U and V starts at offset `stride * height`.

For ordinary collections and HGC, the service limits the collection size to 8 MiB, and the total size of collections to 16 MiB. One service supports eight simultaneously open participant descriptors, including creators. Each joined process occupies one slot. The buffer stride is a multiple of the page size. Until the synchronous `present` returns, the application preserves the contents of the presented block. A color collection is placed separately in DMA memory.

To start the check — `make -C os sysmem-check`. The target builds a guest image with the current microkernel, which allows the POSIX service to take pages from the graphics process. The [sysmem-probe](user/src/bin/sysmem-probe.rs) program maps two monochrome buffers, presents the second, then presents NV12 and XRGB8888 frames. The [board test](image/tests/sysmem.rs) checks the pixels of each frame. [9P graphics adapter](user/src/ninep/sysmem.rs)

GDI, GPI, and USER publish base frames through the exclusive collection `/dev/sysmem-hgc`. USER child windows use a shared MONO1 collection with one buffer for pixels and a second for the mask, if needed. Command 3 sends 20 bytes of metadata or 24 bytes if a mask field with value 1 is added. The little-endian fields contain the window ID and four screen coordinates. Four zero coordinates remove the layer. The service verifies that the window belongs to the process, and the show command reads the pixels and mask from the shared pages.
