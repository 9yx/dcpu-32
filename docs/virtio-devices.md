English · [Русский](virtio-devices.ru.md) · [简体中文](virtio-devices.zh-Hans.md) · [日本語](virtio-devices.ja.md)

<a id="устройства-virtio-в-dcpu-32"></a>

# VirtIO devices in DCPU-32

For the guest OS, use 64 MiB of RAM. The emulator attaches devices with the command-line flags `dcpu32 run`. Applications work with POSIX file descriptors, network sockets and sysmem collections. The virtio-mmio drivers run inside user services.

| Device | Host attachment | Application interface |
|---|---|---|
| Block disk | `--virtio-blk --disk IMAGE` or `--virtio-blk --disk-ro IMAGE` | Files of the mounted archive or exFAT via POSIX and 9P. The driver merges consecutive sectors and supports flush. |
| Input | `--virtio-input` together with `--virtio-gpu` or `--hgc` in the SDL3 build | `read` from `/dev/input0`. Each record contains little-endian fields type (u16), code (u16), value (i32). The absolute mouse range is 0–2559 in X and 0–1439 in Y. For VirtIO-GPU, the coordinates correspond to the guest's physical pixels, taking into account the scale and the SDL window margins. |
| Sound | `--virtio-snd` in the SDL3 build | One output, stereo PCM S16LE, 48 kHz. The application writes to `/dev/audio` or passes a collection range with the `play_pcm(index, offset, length)` method. |
| Host directory | `--virtio-9p DIRECTORY` on Linux with `/proc/self/fd` available | `/mnt/host` in the image with the file service. Reading regular files, attributes and directory listing are available. The export is read-only, symbolic links and special files are hidden. |
| Ethernet | `--virtio-net --ethernet LOCAL_ADDR PEER_ADDR` | The network server uses smoltcp. Guest programs use POSIX sockets; frames are transmitted between emulator nodes over UDP. |

<a id="от-приложения-к-устройству"></a>

## From application to device

The [sound and input](../os/user/src/bin/virtio-media-probe.rs) example demonstrates both operations. The client writes PCM into the mapped sysmem collection. A 9P control command specifies the buffer number, offset and length. The service validates the range and passes the data to the device queue. The sound path includes copying into the queue. When the queue is full, the application receives `EAGAIN` and can retry the request.

The [common guest driver](../os/user/src/virtio.rs) maps the DMA window allocated to it once through the microkernel and then reuses the rings and data memory. Each of the five devices has its own window of 256 KiB. The [board transport model](../crates/adapters/src/virtio.rs) negotiates capabilities, validates descriptors and reports completion. The [window and register addresses](../os/abi/src/vm.rs) are defined by the board ABI.

The board provides a separate virtio-mmio v2 page to each device. The table lists the physical addresses and interrupt controller bit numbers.

| Device | DeviceID | MMIO | DMA start | IRQ bit |
|---|---:|---|---|---:|
| blk | 2 | `0xffff9000` | `0x02c00000` | 7 |
| input | 18 | `0xffffa000` | `0x02c40000` | 8 |
| snd | 25 | `0xffffb000` | `0x02c80000` | 9 |
| 9p | 9 | `0xffffc000` | `0x02cc0000` | 10 |
| net | 1 | `0xffffd000` | `0x02d00000` | 11 |

<a id="гостевые-проверки"></a>

## Guest checks

From the repository root, after preparing the [guest compiler](../os/README.md#первый-запуск), run:

```sh
make -C os virtio-blk-check
make -C os bench-virtio-blk
make -C os virtio-9p-check
make -C os virtio-net-check
make -C os virtio-media-check
make -C os virtio-media-sdl-check
```

The disk check writes exFAT, restarts the guest and verifies the data when the same image is attached for reading. The benchmark outputs the number of executed guest instructions and the speed of identical reads via PIO and VirtIO. The 9P check publishes a test directory and reads a file through the guest POSIX. The network check connects the guest to a UDP node on loopback. The multimedia checks launch a guest program and verify events and PCM samples. The latter requires the SDL3 library; the window and sound use SDL test drivers.

<a id="стоимость-чтения-диска"></a>

### Disk read cost

In run `bench-virtio-blk`, the guest verified 8196 bytes of mixed content and ran `wc -l` on 8 MiB. The table shows the number of executed instructions for the entire boot divided by 8 MiB of input `wc`.

| Guest profile | PIO, instructions/MiB | VirtIO-blk, instructions/MiB | Change |
|---|---:|---:|---:|
| Direct POSIX | 11 757 448 | 11 402 993 | −3,01% |
| POSIX via 9P | 17 708 437 | 17 370 079 | −1,91% |

Host time varied between runs. The benchmark outputs it separately, along with CPU time and MiB/s.

The [VirtIO-GPU color screen](virtio-gpu.md) has a separate launch example with a visible window.
