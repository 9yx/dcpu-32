[English](virtio-devices.md) · [Русский](virtio-devices.ru.md) · 简体中文 · [日本語](virtio-devices.ja.md)

<a id="устройства-virtio-в-dcpu-32"></a>

<a id="virtio-devices-in-dcpu-32"></a>

# DCPU-32 中的 VirtIO 设备

对于客户机操作系统，使用 64 MiB 的 RAM。模拟器通过命令行标志 `dcpu32 run` 附加设备。应用程序使用 POSIX 文件描述符、网络套接字和 sysmem 集合。virtio-mmio 驱动程序在用户服务内运行。

| 设备 | 主机附加 | 应用程序接口 |
|---|---|---|
| 块磁盘 | `--virtio-blk --disk IMAGE` 或 `--virtio-blk --disk-ro IMAGE` | 通过 POSIX 和 9P 访问已挂载归档或 exFAT 的文件。驱动程序合并连续扇区并支持 flush。|
| 输入 | `--virtio-input` 与 `--virtio-gpu` 或 `--hgc` 一起在 SDL3 构建中 | `read` 来自 `/dev/input0`。每条记录包含小端字段 type (u16)、code (u16)、value (i32)。绝对鼠标范围在 X 中为 0–2559，在 Y 中为 0–1439。对于 VirtIO-GPU，坐标对应客户机的物理像素，并考虑缩放和 SDL 窗口边距。|
| 声音 | `--virtio-snd` 在 SDL3 构建中 | 一个输出，立体声 PCM S16LE，48 kHz。应用程序写入 `/dev/audio` 或通过 `play_pcm(index, offset, length)` 方法传递集合范围。|
| 主机目录 | `--virtio-9p DIRECTORY` 在 Linux 上，`/proc/self/fd` 可用 | `/mnt/host` 在镜像中通过文件服务。读取常规文件、属性和目录列表可用。导出为只读，符号链接和特殊文件被隐藏。|
| 以太网 | `--virtio-net --ethernet LOCAL_ADDR PEER_ADDR` | 网络服务器使用 smoltcp。客户机程序使用 POSIX 套接字；帧通过 UDP 在模拟器节点之间传输。|

<a id="от-приложения-к-устройству"></a>

<a id="from-application-to-device"></a>

## 从应用程序到设备

[声音和输入](../os/user/src/bin/virtio-media-probe.rs) 示例演示了这两种操作。客户端将 PCM 写入映射的 sysmem 集合。9P 控制命令指定缓冲区编号、偏移和长度。服务验证范围并将数据传递到设备队列。声音路径包括复制到队列中。当队列已满时，应用程序收到 `EAGAIN` 并可以重试请求。

[通用客户机驱动程序](../os/user/src/virtio.rs) 通过微内核一次性映射分配给它的 DMA 窗口，然后重用环和数据内存。五个设备中的每一个都有自己的 256 KiB 窗口。[板级传输模型](../crates/adapters/src/virtio.rs) 协商能力、验证描述符并报告完成。[窗口和寄存器地址](../os/abi/src/vm.rs) 由板级 ABI 定义。

板级为每个设备提供单独的 virtio-mmio v2 页。表中列出了物理地址和中断控制器位编号。

| 设备 | DeviceID | MMIO | DMA 起始 | IRQ 位 |
|---|---:|---|---|---:|
| blk | 2 | `0xffff9000` | `0x02c00000` | 7 |
| input | 18 | `0xffffa000` | `0x02c40000` | 8 |
| snd | 25 | `0xffffb000` | `0x02c80000` | 9 |
| 9p | 9 | `0xffffc000` | `0x02cc0000` | 10 |
| net | 1 | `0xffffd000` | `0x02d00000` | 11 |

<a id="гостевые-проверки"></a>

<a id="guest-checks"></a>

## 客户机检查

从仓库根目录，在准备好 [客户机编译器](../os/README.zh-Hans.md#первый-запуск) 后，运行：

```sh
make -C os virtio-blk-check
make -C os bench-virtio-blk
make -C os virtio-9p-check
make -C os virtio-net-check
make -C os virtio-media-check
make -C os virtio-media-sdl-check
```

磁盘检查写入 exFAT，重启客户机，并在同一镜像以读取方式附加时验证数据。基准测试输出执行的客户机指令数以及通过 PIO 和 VirtIO 进行相同读取的速度。9P 检查发布一个测试目录并通过客户机 POSIX 读取文件。网络检查将客户机连接到回环上的 UDP 节点。多媒体检查启动客户机程序并验证事件和 PCM 样本。后者需要 SDL3 库；窗口和声音使用 SDL 测试驱动程序。

<a id="стоимость-чтения-диска"></a>

<a id="disk-read-cost"></a>

### 磁盘读取成本

在运行 `bench-virtio-blk` 中，客户机验证了 8196 字节的混合内容，并在 8 MiB 上运行了 `wc -l`。该表显示了整个启动过程执行的指令数除以 8 MiB 输入 `wc`。

| 客户机配置 | PIO，指令/MiB | VirtIO-blk，指令/MiB | 变化 |
|---|---:|---:|---:|
| 直接 POSIX | 11 757 448 | 11 402 993 | −3,01% |
| 通过 9P 的 POSIX | 17 708 437 | 17 370 079 | −1,91% |

主机时间在运行之间有所变化。基准测试单独输出它，以及 CPU 时间和 MiB/s。

[VirtIO-GPU 彩色屏幕](virtio-gpu.zh-Hans.md) 有一个带可见窗口的单独启动示例。
