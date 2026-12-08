English · [Русский](virtio-gpu.ru.md) · [简体中文](virtio-gpu.zh-Hans.md) · [日本語](virtio-gpu.ja.md)

<a id="цветной-экран-virtio-gpu"></a>

# VirtIO-GPU color screen

The video card provides one 2560×1440 screen and the standard VirtIO-GPU 2D commands. The SDL3 window requests high pixel density and preserves aspect ratio on resize. The guest XRGB8888 format encodes 16 777 216 colors. Each pixel occupies four bytes B, G, R, X.

<a id="запуск"></a>

## Running

Prepare the [guest Rust compiler](../os/README.md#первый-запуск) and SDL3. From the repository root, run:

```sh
make -C os virtio-gpu
```

The [Rust application](../os/user/src/bin/virtio-gpu-demo.rs) draws eight stripes and a cyan rectangle, then shows, moves and removes a red plane. To verify all pixels via the boot image, run `make -C os virtio-gpu-check`. To run together with Hercules, add `--hgc` to the emulator command:

```sh
target/sdl3/release/dcpu32 run target/os/virtio-gpu.bin 18446744073709551615 \
  --ram-mib 64 --virtio-gpu --hgc --disk-ro target/os/virtio-gpu.ustar
```

<a id="гостевой-путь"></a>

## Guest path

1. The application calls `sysmem::Collection::create(Constraints::exact(XRGB8888, 2560, 1440, 1), GPU_SCANOUT)`. The client opens `/dev/sysmem-gpu` via POSIX, reads the parameters of the created collection and maps its file from `/dev/sysmem-buffers` via `mmap(MAP_SHARED)`.
2. The [9P graphics service](../os/user/src/ninep/graphics.rs) grants an exclusive lease and verifies the buffer owner. The microkernel allocates zeroed DMA pages. The frame memory is accessible to the application and the device simultaneously. The descriptor queues are accessible to the graphics driver.
3. `write_range` updates the mapped pixels. `present(0)` publishes the entire frame, and `present_rect(0, x, y, width, height)` publishes a rectangle in physical pixels. For the rectangle, the control file protocol uses the 4 command and five 32-bit words in little-endian in the same order.
4. The [driver in the graphics service](../os/user/src/bin/platform/virtio_gpu.rs) negotiates VERSION_1, configures two split queues and binds the pages to the resource. When displaying, it sends TRANSFER_TO_HOST_2D and RESOURCE_FLUSH. The [model](../crates/virtio-gpu/src/lib.rs) passes the changed region to the [SDL3 adapter](../src/virtio_monitor.rs). The cost of a full update is 14,06 MiB of data per transfer; for a stripe 16 rows high, it is 160 KiB.

<a id="плоскости-наложения"></a>

## Overlay planes

The owner of the primary frame calls `frame.present_overlay(plane, &source, index, src, dst, size, opacity)`. `source` is its regular Sysmem XRGB8888 collection. `src` sets the crop rectangle up to 512×512, `dst` is the signed on-screen coordinates, `size` is the output size, and `opacity` is the opacity from 0 to 255. Calling `frame.hide_overlay(plane)` removes the plane. The graphics service copies only the crop into the shared DMA upload area, and the video card model scales it with nearest-neighbor and clips it to the screen. The four planes go in order of numbers 0–3, the cursor remains on top.

Capability bit 23 and control command `0x5000` form the DCPU-32 extension. After the 24-byte header come 11 little-endian words. First the plane number and resource ID, then the source region and output region in the `x, y, width, height` format, and finally the opacity. A zero ID removes the plane. The device takes a snapshot of the resource region at the moment of the command, so the driver can free the resource immediately after the response. A repeated command updates one plane at a time. The original screen is restored from the last published primary frame. [Plane implementation](../crates/virtio-gpu/src/overlay.rs)

With device feature bit 22 negotiated alongside bit 23, the lease owner can call `frame.move_overlay(plane, [x, y])`. Command `0x5001` carries three little-endian words after the header: the plane number and the signed destination coordinates. Rescaling and opacity stay as published. Moving the plane reuses its snapshot and repaints the old and new areas.

The PM desktop can assign plane 0 to its frontmost opaque window surface when it fits without cropping. The graphics service keeps the Hercules composition available and skips fully covered bytes when updating the stable GPU primary frame. It refreshes the old primary area before moving or hiding the plane. An overlapping pointer, caret or tracking outline returns that area to primary composition.

<a id="контракт-платы"></a>

## Board contract

MMIO v2 is located at address `0xffff8000`, DeviceID is 16. Queue 0 accepts control commands, queue 1 services the cursor. The base profile implements 2D, one output, a hardware cursor and region updates. The channel depth is 8 bits; VirGL/3D support and EDID are not advertised. The completion interrupt uses controller bit 6 and is acknowledged via the device's InterruptACK. The driver of this board expects synchronous completion of QueueNotify and suppresses completion notifications.

For a user driver, the board validates every DMA access against the physical window 48–64 MiB. The microkernel reserves the window from the shared pool, maps the first page only to the driver and allows frame pages to be provided via sysmem. The guest example is designed for 64 MiB of RAM; the boot image must end before the start of the window. When running in supervisor mode, a separate driver can use the board's physical RAM.

[OASIS VirtIO-GPU specification](https://github.com/oasis-tcs/virtio-spec/blob/master/device-types/gpu/description.tex) · [HiDPI in SDL3](https://wiki.libsdl.org/SDL3/README-highdpi)
