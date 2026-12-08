[English](virtio-gpu.md) · [Русский](virtio-gpu.ru.md) · 简体中文 · [日本語](virtio-gpu.ja.md)

<a id="цветной-экран-virtio-gpu"></a>

<a id="virtio-gpu-color-screen"></a>

# VirtIO-GPU 彩色屏幕

视频卡提供一个 2560×1440 屏幕和标准 VirtIO-GPU 2D 命令。SDL3 窗口请求高像素密度并在调整大小时保持宽高比。客户机 XRGB8888 格式编码 16 777 216 颜色。每个像素占用四个字节 B、G、R、X。

<a id="запуск"></a>

<a id="running"></a>

## 运行

准备 [客户机 Rust 编译器](../os/README.zh-Hans.md#первый-запуск) 和 SDL3。从仓库根目录，运行：

```sh
make -C os virtio-gpu
```

[Rust 应用程序](../os/user/src/bin/virtio-gpu-demo.rs) 绘制八条条纹和一个青色矩形，然后显示、移动并移除一个红色平面。要通过启动镜像验证所有像素，运行 `make -C os virtio-gpu-check`。要与 Hercules 一起运行，将 `--hgc` 添加到模拟器命令：

```sh
target/sdl3/release/dcpu32 run target/os/virtio-gpu.bin 18446744073709551615 \
  --ram-mib 64 --virtio-gpu --hgc --disk-ro target/os/virtio-gpu.ustar
```

<a id="гостевой-путь"></a>

<a id="guest-path"></a>

## 客户机路径

1. 应用程序调用 `sysmem::Collection::create(Constraints::exact(XRGB8888, 2560, 1440, 1), GPU_SCANOUT)`。客户端通过 POSIX 打开 `/dev/sysmem-gpu`，读取所创建集合的参数，并通过 `mmap(MAP_SHARED)` 从 `/dev/sysmem-buffers` 映射其文件。
2. [9P 图形服务](../os/user/src/ninep/graphics.rs) 授予独占租约并验证缓冲区所有者。微内核分配清零的 DMA 页。帧内存可同时被应用程序和设备访问。描述符队列可被图形驱动程序访问。
3. `write_range` 更新映射的像素。`present(0)` 发布整个帧，`present_rect(0, x, y, width, height)` 发布物理像素中的矩形。对于矩形，控制文件协议使用 4 命令和五个 32 位字，按相同顺序小端排列。
4. [图形服务中的驱动程序](../os/user/src/bin/platform/virtio_gpu.rs) 协商 VERSION_1，配置两个拆分队列并将页绑定到资源。显示时，它发送 TRANSFER_TO_HOST_2D 和 RESOURCE_FLUSH。[模型](../crates/virtio-gpu/src/lib.rs) 将更改的区域传递给 [SDL3 适配器](../src/virtio_monitor.rs)。完整更新的成本是每次传输 14,06 MiB 数据；对于 16 行高的条纹，为 160 KiB。

<a id="плоскости-наложения"></a>

<a id="overlay-planes"></a>

## 叠加平面

主帧的所有者调用 `frame.present_overlay(plane, &source, index, src, dst, size, opacity)`。`source` 是其常规 Sysmem XRGB8888 集合。`src` 设置裁剪矩形最大到 512×512，`dst` 是有符号的屏幕坐标，`size` 是输出大小，`opacity` 是从 0 到 255 的不透明度。调用 `frame.hide_overlay(plane)` 移除平面。图形服务仅将裁剪区域复制到共享 DMA 上传区域，视频卡模型以最近邻缩放并将其裁剪到屏幕。四个平面按编号 0–3 的顺序排列，光标保持在顶部。

能力位 23 和控制命令 `0x5000` 构成 DCPU-32 扩展。在 24 字节头之后是 11 个小端字。首先是平面编号和资源 ID，然后是 `x, y, width, height` 格式的源区域和输出区域，最后是不透明度。零 ID 移除平面。设备在命令时刻对资源区域进行快照，因此驱动程序可以在响应后立即释放资源。重复命令一次更新一个平面。原始屏幕从最后发布的主帧恢复。[平面实现](../crates/virtio-gpu/src/overlay.rs)

同时协商设备特性位 22 和 23 后，租约所有者可调用 `frame.move_overlay(plane, [x, y])`。命令 `0x5001` 在头部后发送三个小端字，依次为平面编号和两个有符号目标坐标。缩放和不透明度保持不变。设备重用已保存的快照并重绘原区域和新区域。

PM 桌面可以在不裁剪的情况下，将最上层的不透明窗口表面分配到平面 0。图形服务保留 Hercules 合成结果，当 GPU 叠加平面稳定时，会跳过主画面中被其完全覆盖的字节。移动或隐藏平面前会更新原区域。若与指针、插入符或拖动轮廓重叠，该区域会恢复为主画面合成。

<a id="контракт-платы"></a>

<a id="board-contract"></a>

## 板级契约

MMIO v2 位于地址 `0xffff8000`，DeviceID 为 16。队列 0 接受控制命令，队列 1 服务光标。基础配置实现 2D、一个输出、硬件光标和区域更新。通道深度为 8 位；不宣告 VirGL/3D 支持和 EDID。完成中断使用控制器位 6，并通过设备的 InterruptACK 确认。此板的驱动程序期望 QueueNotify 同步完成并抑制完成通知。

对于用户驱动程序，板级根据物理窗口 48–64 MiB 验证每次 DMA 访问。微内核从共享池中保留该窗口，仅将第一页映射给驱动程序，并允许通过 sysmem 提供帧页。客户机示例设计用于 64 MiB RAM；启动镜像必须在窗口开始之前结束。在监督模式下运行时，单独的驱动程序可以使用板级的物理 RAM。

[OASIS VirtIO-GPU 规范](https://github.com/oasis-tcs/virtio-spec/blob/master/device-types/gpu/description.tex) · [SDL3 中的 HiDPI](https://wiki.libsdl.org/SDL3/README-highdpi)
