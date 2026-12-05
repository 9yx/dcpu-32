[English](sysmem.md) · [Русский](sysmem.ru.md) · 简体中文 · [日本語](sysmem.ja.md)

<a id="sysmem-и-разделяемые-буферы"></a>

<a id="sysmem-and-shared-buffers"></a>

# Sysmem 和共享缓冲区

应用程序通过 `/dev/sysmem` 创建集合，获取放置参数并用 `mmap(MAP_SHARED)` 映射文件 `/dev/sysmem-buffers/ID`。对于 2560×1440 的彩色屏幕，使用带 XRGB8888 的 `/dev/sysmem-gpu`。[通过 VirtIO-GPU 输出](../docs/virtio-gpu.zh-Hans.md)。对于输出到 Hercules，使用 `/dev/sysmem-hgc`。此控制文件可供图形设备的所有者使用。

在 Fuchsia 中，Sysmem 协商参与者的参数并分配驱动程序和客户端可以使用的内存。DCPU-32 使用相同的原理，契约绑定到其自己的用户级 9P 服务和 POSIX 文件描述符。[Fuchsia Sysmem 模型](https://fuchsia.dev/fuchsia-src/development/graphics/sysmem/concepts/sysmem)

<a id="обмен-между-процессами"></a>

<a id="interprocess-exchange"></a>

## 进程间交换

命令 `make -C os sysmem-shared-check` 加载微内核、POSIX 服务和 9P 归档服务器，不带视频设备。在 [客户机示例](user/src/bin/sysmem-shared-probe.rs) 中，两个进程通过 `/dev/sysmem` 协商字节缓冲区。创建者通过 PID 邀请第二个进程并设置其权限。每个参与者提交自己的约束。当找到共同放置时，内存被分配一次。在文本配置文件中，控制请求由 POSIX 进程中的 9P 导出服务处理；在图形配置文件中，由图形服务的导出处理。

字节集合指定块大小和块数量的范围。相邻块起点之间的距离始终是整数页。参与者通过 POSIX `mmap(MAP_SHARED)` 映射相同的页。写入限制在打开和映射文件时适用。客户端自行同步对数据的访问。创建者的退出保留其他进程的活动映射。

`bpfprof` 使用单个字节集合作为样本批次的环形缓冲区。POSIX 服务通过打开的集合文件写入数据，而客户端读取只读映射。[固定记录环的几何结构](abi/src/shared_ring.rs) 计算共享页上其他协议的大小和偏移量。[性能分析路径](../docs/linux.zh-Hans.md#выборка-cpu-и-задержки)

在 Rust 中，创建者调用 `PendingCollection::begin`，将集合 ID 传递给参与者，并通过 `invite(pid, access)` 邀请他们。每个被邀请的进程用自己的大小范围和缓冲区数量调用 `PendingCollection::join`。创建者调用 `allocate`，之后 `map` 对每个进程可用。在所有被邀请者加入之前，`allocate` 返回 `EAGAIN`。如果没有共同放置，参与者收到 `EINVAL`。为了传递 ID 并通知就绪，示例使用 POSIX 通道。

<a id="как-проходит-кадр"></a>

<a id="how-a-frame-proceeds"></a>

## 帧如何推进

1. [Sysmem 客户端](user/src/sysmem.rs) 传递格式、宽度、高度和缓冲区数量的范围，以及行对齐。
2. 用户级图形服务将请求与消费者的约束相交。对于 HGC，这是 720×348。集合支持线性 MONO1、XRGB8888 和 NV12。服务检查对缓冲区的访问，并通过本地 9P 扩展 `Tgetpages` 发出对其页的引用。微内核分配并清零页，还确保映射的隔离。
3. 应用程序将帧写入共享页。命令 `present` 选择缓冲区编号。驱动程序读取这些页并将行转换为 Hercules 硬件格式，对 XRGB8888 使用亮度，对 NV12 使用 Y 平面。然后它切换可见页。消费者使用现有的窗口合成。
4. 所有权在打开控制文件时由经过认证的 PID 建立。每个参与者用自己的 ID 和授予的权限打开缓冲区文件。关闭其控制文件会停止该 ID 的新打开。现有的文件描述符和映射在其引用释放之前保持内存。

<a id="локальный-файловый-контракт"></a>

<a id="local-file-contract"></a>

## 本地文件契约

控制文件以读写方式打开。为了立即分配私有集合，请求以字节 1 开始，后跟九个小端序字。这些是集合用途、宽度下界和上界、高度下界和上界、缓冲区数量下界和上界、格式位掩码以及行对齐。响应包含 ID、格式、宽度、高度、缓冲区数量、行步长、帧长度、缓冲区步长和总映射长度。要显示帧，发送字节 2 和一个 32 位缓冲区索引。

对于组，代码 5 启动协商并返回集合 ID。代码 6 通过 PID 邀请参与者并设置访问权限（1 — 读，3 — 读写）。代码 7 将参与者及其约束加入集合。命令 5 和 7 传递与立即分配相同的八个约束字段。代码 8 分配内存，代码 9 请求给定参与者的放置和缓冲区文件 ID。对于 BYTES 格式（掩码 8），宽度以字节给出，高度为一。

MONO1 每字节存储八个像素，第一个在最高有效位。XRGB8888 存储 B、G、R 字节和一个未使用的 X 字节。在 NV12 中，交错 U 和 V 的平面从偏移 `stride * height` 开始。

对于普通集合和 HGC，服务将集合大小限制为 8 MiB，集合总大小限制为 16 MiB。一个服务支持八个同时打开的参与者文件描述符，包括创建者。每个加入的进程占用一个槽位。缓冲区步长是页大小的倍数。在同步 `present` 返回之前，应用程序保留所呈现块的内容。彩色集合单独放置在 DMA 内存中。

要启动检查 — `make -C os sysmem-check`。目标构建带有当前微内核的客户机镜像，这允许 POSIX 服务从图形进程获取页。[sysmem-probe](user/src/bin/sysmem-probe.rs) 程序映射两个单色缓冲区，呈现第二个，然后呈现 NV12 和 XRGB8888 帧。[板级测试](image/tests/sysmem.rs) 检查每帧的像素。[9P 图形适配器](user/src/ninep/sysmem.rs)

GDI、GPI 和 USER 通过独占集合 `/dev/sysmem-hgc` 发布基础帧。USER 子窗口使用共享的 MONO1 集合，一个缓冲区用于像素，第二个用于掩码（如果需要）。命令 3 发送 20 字节的元数据，或者如果添加了值为 1 的掩码字段，则发送 24 字节。小端字段包含窗口 ID 和四个屏幕坐标。四个零坐标会移除该层。服务验证窗口属于该进程，show 命令从共享页读取像素和掩码。
