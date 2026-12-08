[English](gdi.md) · [Русский](gdi.ru.md) · 简体中文 · [日本語](gdi.ja.md)

<a id="gdi-в-гостевой-ос-dcpu-32"></a>

<a id="gdi-in-the-dcpu-32-guest-os"></a>

# DCPU-32 客户机操作系统中的 GDI

`dcpu32-gdi`库提供原生32位光栅化API。参考行为是Windows GDI 1.x，特别是所研究的CompuData OEM版本。坐标和范围是有符号`i32`，颜色是`u32`字（`0x00BBGGRR`）中的`COLORREF`，对象和上下文的有类型句柄占用32位。位图使用应用程序提供的内存。

<a id="профиль-hercules"></a>

<a id="hercules-profile"></a>

## Hercules 配置

构建 [客户机工具链](README.zh-Hans.md) 并安装 SDL3 开发库。从项目根目录运行

```sh
make -C os graphics
```

镜像加载 [gdi-demo](programs/src/bin/gdi-demo.rs)。示例绘制一个矩形、一条线段和一个椭圆区域的边框，并在 Hercules 窗口中显示结果。该配置使用 40 MiB 内存，以便在 `fork` 处有足够内存容纳具有 32 位表面的进程副本。无头检查加载相同的客户机程序并比较可见像素

```sh
make -C os graphics-check
```

应用程序选择 `DISPLAY` 驱动程序，通过 `CreateIC` 请求 Hercules 特性，分配兼容位图，并打开屏幕上的 `CreateDC`。`InternalCreateDC` 区分特性请求、屏幕输出和内存中的兼容 DC。驱动程序接收显式初始化数据或保存的端口数据。特性请求通过 POSIX 和 9P 检查设备。屏幕上下文通过 `/dev/hgcctl` 启用视频，兼容 DC 使用本地光栅化。对于线段，应用程序在 `/tmp` 中创建命名元文件，通过 POSIX 加载它，并将其回放到屏幕位图中。[设备上下文](gdi/src/device.rs) · [Hercules 适配器](programs/src/hgc.rs) · [文件适配器](programs/src/gdi_files.rs)

Hercules 屏幕 DC 在光栅操作之前通过 CDMAGDA 转换颜色。白色在 `R + G + B ≥ 382` 上被选中。适配器以每像素一位打包屏幕，并通过 `mmap(MAP_SHARED)` 将其写入共享 Sysmem 页，并用显示命令发布。格式每帧恰好包含 31 320 字节，348 个连续行，每行 90 字节，从顶行到底行。位 7 对应字节的最左像素。[帧打包](programs/src/hgc.rs)

- 在图形配置中，POSIX 服务器将图形驱动程序树挂载在 `/dev` 下。控制文件 `/dev/sysmem-hgc` 可供 UID 为 0 的所有者使用。一次只能有一个集合用于屏幕显示。
- `/dev/hgcctl` 可由 UID 为 0 的所有者写入，并接受一字节命令。`0` 和 `1` 在保留模式和页面的同时关闭和打开视频。`2` 将 Hercules 返回文本模式 80×25，`3` 恢复模式 720×348 和初始光栅 `0x55`。当显示集合打开时，更改模式返回 `EBUSY`。在文本模式下，打开 `/dev/sysmem-hgc` 返回相同结果。
- `/dev/gdifontctl` 接受添加和移除会话字体，`/dev/gdifonts` 提供一致的快照。加载需要完整的 NE 模块和有效的光栅或矢量资源。如果写入不完整，关闭会丢弃已加载的部分。多个进程可以同时持有快照。当读取器或写入器活动时打开更改流返回 `EBUSY`。[会话目录](user/src/ninep/font_session.rs)
- `/dev/lpt1` 接受来自 Hercules 打印机的字节流。流打开期间，第二个写入者会收到 `EBUSY`。服务将数据写入 `3BC`，将 `STROBE` 切换为 `3BE`，并通过 `3BD` 等待 `BUSY` 和 `ACK` 的释放。仿真器参数 `--hgc-printer NEW_FILE` 保留板卡接收的字节。[MMIO 适配器](user/src/bin/hgc-server.rs) · [Hercules GB101 手册](https://www.dosdays.co.uk/media/hercules/hgc/GB101_Owners-Manual_text.pdf)
- 图形服务通过 9P 接收帧索引。在没有显示命令的情况下关闭集合会使可见页面保持不变。[Sysmem 契约](sysmem.zh-Hans.md)
- 隔离服务器写入四个 HGC 存储体中的隐藏 VRAM 页面。在接收到完整帧后，它切换页面。加载器仅对图形服务器将寄存器和 VRAM 映射为用户 RW/NX。微内核允许与此端点的 IPC 到 POSIX 代理。
- `/tmp` 由活动 tmpfs 提供服务，归档仍作为单独的 9P 导出用于读取。[9P 协议](9p.zh-Hans.md) · [图形导出树](user/src/ninep/graphics.rs) · [MMIO 适配器](user/src/bin/hgc-server.rs) · [板卡](../docs/hgc.zh-Hans.md)

<a id="fontations-и-opentype"></a>

<a id="fontations-and-opentype"></a>

## Fontations 和 OpenType

客户机适配器 `dcpu32_programs::opentype::OpenTypeFace` 通过 `fontations` 特性构建。`open(path, index)` 通过 POSIX 和 9P 打开字体文件并选择一个字体面。Skrifa 将 Unicode 字符映射到字形并提供轮廓。GPI 的 OpenType 渲染器使用 Vello CPU 将轮廓光栅化。适配器可以绘制到 GDI，也可以使用当前 `LC_CTYPE` 解码字节并绘制到 GPI 表示空间。客户机测试使用 GPI 并通过 Sysmem 输出 Hercules 帧。 [GPI OpenType](gpi/src/opentype.rs) · [POSIX](programs/src/opentype.rs)

在 Vello CPU 光栅化之前，Fontations 将轮廓对齐到单色像素网格。布局仍使用该字体面的字形前进宽度。

可用 `make -C os pm-desktop PM_SYSTEM_FONT=/absolute/path/to/font.ttf` 为桌面安装 OpenType 系统字体。归档将字体提供为 `/usr/share/fonts/pm-system.ttf`。原生 PM 应用程序从进程环境初始化 `LC_CTYPE`。在标准表示空间中，窗口标题和 WinDrawText 使用已安装的字体，WinDrawText 还使用该字体的前进宽度来测量文本和换行。菜单布局、点击区域和绘制使用同一已安装字体的度量来处理标签和快捷键。输入框使用同一字形前进宽度来绘制文本、放置光标、标记选区和定位点击。PM 消息仍返回字节偏移。密码框为每个解码后的字符测量并绘制一个遮盖字形。归档中没有系统字体时使用内置的 Hercules 字体。

构建包含 OpenType 系统字体的镜像时，会在 `pm-system.masks` 中生成 12 像素的 1 位字形掩码。每个 PM 进程通过 POSIX/9P 将匹配的掩码加载到容量有限的缓存中。较大的字形和缓存未命中的字形仍由常规光栅化器处理。

此接口以默认变体值绘制轮廓字形。它使用单色覆盖和每个字形的单独步进。整形、字距调整、变体选择、彩色字形以及在 GDI 系统目录中注册 OpenType 需要单独实现。

```sh
make -C os fontations-check FONT_FILE=/absolute/path/to/NotoSans-Regular.ttf
```

检查将指定文件作为 `/font.ttf` 放入客户机 9P 归档，`font-demo` 打开它并绘制字符串。主机测试检查可见的 Hercules 像素。[客户机程序](programs/src/bin/font-demo.rs) · [端到端测试](image/tests/fontations.rs)

同一检查还在 VirtIO-GPU 上启动示例。客户机将 GPI 索引色表示空间转换为 XRGB8888 Sysmem 集合，并显示在硬件叠加平面 0 上。宿主机验证文字和紧邻叠加平面边界之外的主画面像素。

<a id="векторная-графика-с-vello-cpu"></a>

<a id="vector-graphics-with-vello-cpu"></a>

## 使用 Vello CPU 的矢量图形

客户机应用程序可以在 `dcpu32-programs` 中启用特性 `vello-cpu`。模块 `vello` 提供用于构建场景的 Vello CPU 类型，并将完成的带预乘 RGBA 的 `Pixmap` 转换为适用于 Hercules 的 MONO1。应用程序通过 Sysmem 集合输出帧。对于客户机架构，选择带有 `libm` 和八位渲染的单线程模式 `no_std`。[Vello CPU](https://docs.rs/vello_cpu/0.4.0/vello_cpu/) · [客户机示例](programs/src/bin/vello-demo.rs) · [Sysmem](sysmem.zh-Hans.md)

```sh
make -C os vello-check
```

此场景运行`vello-demo`，并在 Hercules 上检查曲线的填充、形状的重叠以及背景。[端到端测试](image/tests/vello.rs)

<a id="семантика-gdi"></a>

<a id="gdi-semantics"></a>

## GDI 语义

ROP2 表涵盖对画笔和目标的16布尔运算。ROP3 索引编码对画刷、源和目标的256运算。这是类型化图形 API 的行为，也适用于保留在进程内存中的位图。[Microsoft Windows 1.03 程序员参考](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf) · [SDK 更新](../docs/win1_0/windows-1.03-sdk-update-1986.pdf) · [Microsoft ROP3 表](https://learn.microsoft.com/en-us/windows/win32/gdi/ternary-raster-operations)

已实现的函数分组如下。状态字和坐标在应用程序侧计算，帧输出调用经过文件空间。

| 组 | 已实现的接口 |
| --- | --- |
| 位图与兼容 DC | 绘制到具有交换格式1、24或32位的 COLORREF 表面，或绘制到三个 EGA 平面。一位 Hercules 和 EGA DDB 可用于直接绘制到打包缓冲区。位复制支持精确的部分字节传输。兼容位图、在`CreateDiscardableBitmap`处逐出像素、选择、嵌套锁定以及 DC 保存|
| 设备上下文 | 屏幕`CreateDC`、不进行绘制的信息性`CreateIC`、按模板兼容的 DC、`GetDeviceCaps`、`GetNearestColor`、`DMColorInfo`、端口参数与显式初始化、视频输出的暂停与恢复|
| 画笔与画刷 | 用于线段、折线、矩形和多边形的六种画笔样式。一像素描边遵循 CDMAGDA 掩码，并在裁剪后和连接处保留相位。宽直线使用 OEM GDI 的方形和圆形端点。椭圆、圆角矩形、弧和扇形使用根据物理画笔宽度计算的内外边界。实心、阴影和图案画刷、间接创建、`GetObject`、用于 Hercules 和 EGA 的`EnumObjects`调色板，以及标准对象的选择|
| 坐标 | 八种`MapMode`，包括物理单位、窗口和视口配置、`LPtoDP`和`DPtoLP`、表面上独立的 DC 原点、当前位置以及线段的相对坐标|
| 区域 | 矩形、椭圆和多边形区域、布尔运算、偏移、应用程序裁剪和独立可见区域、单独的栈`SaveVisRgn`和`RestoreVisRgn`、`FillRgn`、`FrameRgn`、`PaintRgn`、`InvertRgn`、`EqualRgn`、`GetRgnBox` |
| 光栅化 | `GetPixel`、`SetPixel`、`MoveTo`、`LineTo`、`LineDDA`、`Polyline`、`Rectangle`、`RoundRect`、`Ellipse`、`Arc`、`Pie`、`Polygon`、`FloodFill`、`PatBlt`、`BitBlt`、`StretchBlt`，模式为`BLACKONWHITE`、`WHITEONBLACK`和`COLORONCOLOR` |
| 字体 | 通过 POSIX 或从缓冲区读取 NE FON、光栅和矢量 FNT 1.0、目录、来自所提供资源的标准 Hercules 角色、`EnumFonts`、按`LOGFONT`、`TextOut`、度量和字符串宽度匹配、`GetContinuingTextExtent` |
| 元文件 | 原生32位 DC 记录坐标变换、光栅化参数、矩形、椭圆、弧、扇形、折线、多边形、边界填充、裁剪、区域操作、`PatBlt`、`BitBlt`、`StretchBlt`、`SetPixel`、`TextOut`、状态保存以及画笔、画刷或字体的选择。回放期间，物理比例决定目标 DC。`GetMetaFile`读取原生格式和 Windows 1.01 OEM，保留文件字节的快照，并允许在句柄之间传输。POSIX 适配器通过`rename`发布完整文件。OEM 播放器支持这些绘制操作以及使用 Hercules 或八色 EGA 源的栅格传输|
| 驱动程序队列 | `CreatePQ`、`InsertPQ`、`MinPQ`、`ExtractPQ`、`SizePQ`、`DeletePQ`，使用带符号的32位键和调用方侧存储|
| 驱动程序调用 | `WordSet`、`RectStuff`、`ScanLR`、`DMScanLR`、`DMTranspose`、`EnumCallback`、`QueryAbort`、调色板`Escape`。`BRUTE`将类型化的`DM*`操作传递给驱动程序，原生适配器以像素坐标将它们应用到该位图。[驱动程序调度器](gdi/src/driver_dispatch.rs) |
| 打印 | 打开作业、页面、短记录、操作员确认、完成和取消。通过标准命令管理作业和分带`Escape`。POSIX 适配器在打印多页元文件时发布整个 PBM 文件。`GetSpoolJob`注册管理器、枚举并更新端口。`QueryJob`检查文件描述符并报告已接受或待处理的打印字节。[打印队列](gdi/src/spool.rs) · [POSIX 打印适配器](programs/src/gdi_spool.rs) |

`GSV` 接受 Windows 1.01 OEM 中 DC 读取函数所使用的 15 选择器。`gsv_selector` 返回 `StateValue`，其中包含 32 位数字、颜色或一对有符号 32 位坐标。对于未知代码，它返回 `InvalidParameter`。[GSV 选择器](gdi/src/dc.rs)

`Death` 和 `Resurrection` 通过驱动端口触发模式更改。`Resurrection` 保存屏幕 DC 的描述符和设置，重新初始化其 Hercules 光栅并启用绘制。模式切换和初始 VRAM 值已对照来自 Windows 1.01 CompuData OEM 的 `CDMAGDA.DRV` 进行验证。[DC 生命周期](gdi/src/lifecycle.rs) · [Hercules 寄存器切换](user/src/bin/hgc-server.rs)

画笔和画刷按值存储在原生元文件中，包括颜色、阴影和8×8光栅图案。对于字体，记录`LOGFONT`或标准字体的角色。目标 DC 从其自己的目录中选择字体。记录关闭后，可以释放原始句柄。播放器恢复调用 DC 的画笔、画刷和字体，并释放临时对象，包括在错误路径上。

`FillRgn`、`FrameRgn`、`PaintRgn`、`InvertRgn`和`SelectClipRgn`在调用时保存区域坐标。`FillRgn`和`FrameRgn`保存其画刷的定义。交集、排除和裁剪偏移在回放期间应用到目标 DC。空裁剪区域和裁剪重置分别记录。

原生记录`BitBlt`和`StretchBlt`存储源矩形与位图交集的像素以及源颜色 DC 的背景色。旧记录默认使用白色背景。完整坐标在裁剪期间保留反射和缩放相位。自复制时，在回放时从目标 DC 读取源。`play_metafile_with_scratch`接受用于缩放和反射期间重叠区域的缓冲区，就像常规的`stretch_blt`一样。

对于 Hercules 和 EGA，`StretchBlt`对区间边界进行舍入，而`COLORONCOLOR`在压缩时取区间的最后一个像素。将单色光栅传输到彩色 DC 时，压缩模式先合并位，然后选择文本或背景色。OEM 元文件存储源反向遍历时读取的第一个像素。原生源矩形由半开边界定义。在 DOSBox-X 中，在源高度为负的遍历之前选择外来 DDB 会改变11中18个空格中的第一行。原生遍历对其应用与其他行相同的边界计算。[缩放参考](gdi/tests/fixtures/win101-oem-stretch-phase.bin) · [带反射的 OEM 元文件](gdi/tests/fixtures/win101-oem-signed-stretch.met)

当目标范围为负时，OEM 从临时光栅的排除上边界开始缩放。在反射轴上，半区间边界向较小偏移方向舍入。在压缩或拉伸行和列时，这会改变矩形内的采样。对于最后一行或最后一列，原生光栅的`COLORONCOLOR`使用黑色源像素。在带符号大小相等时，原生复制保留像素的相对位置。[负目标范围参考](gdi/tests/fixtures/win101-oem-stretch-negative-destination.bin)

从彩色 DC 传输到单色 DC 时，缩放使用源颜色。当结果与源 DC 的背景色匹配时，结果变为白色位。对于反向传输，白色位和黑色位分别替换为目标 DC 的背景色和文本色。在参考中，`EGAHIRES.DRV`比较给定矩形中的像素。原生记录受这些边界和 DC 裁剪的限制。[从 EGA 传输的54](gdi/tests/fixtures/win101-oem-ega-stretch-to-mono.bin) · [传输到 EGA 的9](gdi/tests/fixtures/win101-oem-mono-stretch-to-ega.bin) · [Microsoft Windows 1.03 SDK，第116–119页](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

在 OEM 元文件中，`06FF`包含一个带分带和区间的区域，而`012D`按索引选择对象。如果它是区域，则作为裁剪应用。`FillRgn`和`FrameRgn`引用单独的画刷。测试中的元文件由 DOSBox-X 中的原始 Windows 1.01 CompuData OEM 记录，包含复合区域、框架、反转、画笔选择、实心画刷和单色光栅画刷。[测试元文件](gdi/tests/fixtures/win101-oem-region.met)

光栅画刷记录`01F9`包含行跨度和一个平面的大小。播放器从单平面或三平面 DDB 中选择源8×8像素。原始 GDI 在`EGAHIRES.DRV`驱动程序上记录了彩色画刷。直接`PatBlt`和回放产生了相同的 R、G 和 B 平面。在单色表面上，彩色画刷只保留白色像素，无论目标 DC 的背景如何。[带彩色画刷的 OEM 元文件](gdi/tests/fixtures/win101-oem-ega-pattern.met)

OEM 传输 `0922`，而 `0B23` 读取嵌入的单平面 Hercules DDB 或八色 EGA 的三平面 DDB。R、G 和 B 平面依次排列，如同原始 `EGAHIRES.DRV` 中的 `Pixel`。紧凑记录使用目标 DC 进行自复制。解码器将读取限制在行数据范围内，并在输出第一个像素之前验证所有记录的结构。单色测试文件由 DOSBox-X 中的原始 GDI 录制。彩色测试按照 OEM 格式组装，其值可区分行和平面的顺序。[单色测试](gdi/tests/fixtures/win101-oem-transfer.met) · [彩色测试](gdi/tests/fixtures/win101-ega-transfer.met)

带文本的 OEM 元文件从 `02FB` 读取 50 字节的 `LOGFONT`、对象选择 `012D`、`TextOut` 以及间隔参数 `0108` 和 `020A`。测试文件由 DOSBox-X 中的原始 Windows 1.01 CompuData OEM 录制。字体名称终止符之后的字节被置零。目标选择具有已知字形形状的合成测试 `Probe`。[测试元文件](gdi/tests/fixtures/win101-oem-font.met)

`AddFontResource`接受通过 POSIX 指向 NE 模块的路径，或通过`add_font_module`接受已加载模块的字节。两种形式都返回字体数量，并将资源添加到共享 9P 目录。应用程序通过`set_session_font_storage`设置缓存内存，并在启动时和更改后通过调用`refresh_session_fonts`更新目录。每次重新注册都需要调用`RemoveFontResource`。在最后一次移除之后，新实现会排除该资源，而选定的逻辑字体保留其数据，直到对象被删除。独立 FNT 可通过库 API 从缓冲区加载。[文件适配器](programs/src/gdi_files.rs) · [客户机场景](programs/src/bin/gdi-demo.rs) · [Microsoft Windows 1.03 SDK，第207–208页](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

`CreateFont`和`CreateFontIndirect`接受两个独立的、以十分之一度为单位的32位角度。`escapement`逆时针旋转字符原点线，而`orientation`围绕每个单元格的原点旋转光栅和矢量字形。输出将 DC 变换和裁剪应用于字形、背景和装饰线。`GetTextExtent`在旋转前返回字符串长度和单元格高度。原生和 OEM 元文件都存储这两个角度。[Microsoft Windows 1.03 SDK，LOGFONT](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf) · [来自 Windows 1.01 CompuData OEM 的两个角度记录](gdi/tests/fixtures/win101-oem-rotated-font.met)

通过 `BRUTE` 的 `DMStrBlt` 使用像素坐标和所选字体。测量会在连续调用之间延续间距间隔的分配。输出保留对齐余数，并在启用对齐时使光栅分隔字符不带笔画。调用矩形与 DC 裁剪区域相交。空字符串使光栅和状态保持不变。[驱动适配器](gdi/src/driver_dispatch.rs) · [客户机调用](programs/src/bin/gdi-demo.rs)

`DMOutput`接受原始 CDMAGDA 代码4（用于扫描线）和18（用于折线）。扫描线传递行号和区间，右边界被排除。折线使用绝对坐标和物理一像素画笔。其余 OEM 代码返回错误。类型化适配器还提供软件多边形、矩形和椭圆。[驱动程序适配器](gdi/src/driver_dispatch.rs)

`DMRealizeObject`生成具有样式和颜色的物理画笔，对于 CDMAGDA 还生成具有八行单色行的画刷。该实现考虑了图案位置、阴影掩码和 OEM 半色调填充。`DMOutput`直接接受这些值。对物理对象大小的请求返回画笔8字节、画刷12字节和字体0字节，因为 CDMAGDA 不实现硬件字体。[物理对象及其验证](gdi/src/driver_dispatch.rs)

原始 Windows GDI 1.01 CompuData 以代码 `0400` 记录 `ScaleWindowExt`。原生播放器接受此代码和 `0410`，原始 OEM 播放器通过序号为 16 的 GDI 导出执行该代码。[带代码 0410 的元文件](gdi/tests/fixtures/win101-oem-scale-window.met) · [曲线与变换](gdi/tests/fixtures/win101-oem-shapes.met)

对于 `Polygon` 和 `Polyline`，OEM 存储顶点数量以及成对的有符号 16 位坐标。在原生格式中，计数和坐标各占 32 位。两种格式都通过 `play_metafile_with_scratch` 重现 `FloodFill`。缓冲区需要为目标位图的每个像素提供一个字的队列空间，并为每 32 个像素提供一个字的访问标记空间。如果缓冲区不足，填充本身不会改变像素。[折线与多边形](gdi/tests/fixtures/win101-oem-path.met) · [填充](gdi/tests/fixtures/win101-oem-flood.met)

`EnumObjects`和`DMEnumObj`根据 DC 光栅格式选择调色板。对于 EGA，枚举40支画笔、125支每个分量五级的实心逻辑画刷以及48支阴影画刷。对于 Hercules，生成10支画笔和17支画刷。原生 RGB 保留这组默认标准画刷和画笔。EGA 顺序已对照 DOSBox-X 中原始`EGAHIRES.DRV`的每次回调调用进行验证。[OEM 对象记录](gdi/tests/fixtures/win101-oem-ega-objects.bin)

在一位表面上，`Ellipse` 和 `RoundRect` 从四个四分之一部分构建出细轮廓。掩码相位考虑了 Hercules 水平、垂直和对角步长的物理长度。计算会跳过不可见的轮廓行，在裁剪和大 32 位坐标期间保持相位。检查将实线、虚线和点线笔、不透明背景和填充与原始 Windows 1.01 OEM 的像素进行比较。[OEM 轮廓](gdi/tests/fixtures/win101-oem-curve-outlines.bin) · [OEM 填充和小尺寸](gdi/tests/fixtures/win101-oem-filled-curves.bin)

一位表面上的宽笔使用外部扫描区间和内部填充区间。外部轮廓的上一行界定内部区间。OEM 集检查宽度为 3、4 和 5 的笔的轮廓和填充。[宽 OEM 曲线](gdi/tests/fixtures/win101-oem-wide-curves.bin)

EGA 三平面表面使用步长 38、48 和 61 以及掩码位周期 122。相位参考记录在 Windows 1.01 OEM 中，这些常量位于 CDMAGDA 光栅化器中。测试将其与原生 EGA 的每个颜色平面进行比较。对于没有硬件配置文件的 RGB，一个像素按一步延续掩码，如同在直线段上一样。在 Hercules 和 EGA 上，无笔填充使用上一轮廓行的宽度。[EGA 相位参考](gdi/tests/fixtures/win101-ega-curve-phase.bin) · [无笔 OEM 填充](gdi/tests/fixtures/win101-oem-null-pen-curves.bin)

`Arc` 和 `Pie` 在 Hercules 和 EGA 表面上使用外部轮廓和内部填充区间。在 OEM 设备范围内，射线投影到椭圆的顶行，整数步长确定每一行上的描边边界。区间的选择和顺序取决于遍历方向。400 个 Hercules 形状已对照 Windows 1.01 OEM 验证，包括零笔填充、用画刷进行 XOR 以及一或两个像素高的形状。在已验证的情况下，OEM 将 `Arc` 和 `Pie` 的虚线和点线笔绘制为实线。对于范围外的设备坐标，OEM 使用通用的 32 位几何。[扇区光栅化器](gdi/src/sector_scanlines.rs) · [OEM 斜扇区](gdi/tests/fixtures/win101-oem-oblique-sectors.bin) · [OEM 宽弧端](gdi/tests/fixtures/win101-oem-wide-arc-ends.bin)

当垂直射线重合时，`Pie` 以物理笔的宽度绘制直径。对于偶数宽度，额外的列位于中心左侧。测试验证 18 个 Hercules 轮廓和三个填充扇区，并检查直径与轮廓交界处的 XOR 只应用一次。[OEM 垂直直径](gdi/tests/fixtures/win101-oem-pie-vertical-diameters.bin)

对于物理笔高度为一个像素的重合水平射线，投影顺序决定是绘制完整轮廓还是仅绘制射线一侧的部分。直径的两半 `Pie` 位于相邻行上。使用零笔时，填充使这些像素保持为空。测试验证 52 个 Hercules 形状，包括具有负坐标的椭圆。[OEM 水平射线](gdi/tests/fixtures/win101-oem-horizontal-sector-rays.bin)

当宽笔的物理高度为奇数时，水平直径的上半部分使用外部椭圆区间，下半部分使用内部区间。偶数椭圆高度会产生第二个中心行。如果笔比形状宽，内部区间的计算会保留负水平半径的模。一项测试验证 96 个 Hercules 形状，包括窄椭圆和填充扇区。[OEM 宽水平射线](gdi/tests/fixtures/win101-oem-wide-horizontal-rays.bin)

当宽笔的物理高度为偶数时，水平方向上的描边边界取决于两条射线的整数投影。在反射的底行上，`Pie` 按顺序产生左轮廓边缘、描边和右轮廓边缘。原生过程在 OEM 坐标范围内重复这些区间的舍入和合并，对于大设备坐标则使用通用的 32 位几何。测试验证 216 个 Hercules 形状，包括短遍历和完整遍历、位图边缘裁剪以及笔厚度与直径的各种比率。[偶数笔高度参考](gdi/tests/fixtures/win101-oem-even-horizontal-rays.bin)

在两种格式中，`Escape` 存储代码、长度和输入字节。`play_metafile_with_driver` 将它们传递给目标 DC 的驱动程序。回放期间没有输出缓冲区。`escape_raw_with_driver` 使用可选输出缓冲区执行直接调用。内置 Hercules 实现固定的 CDMAGDA 颜色表。[驱动程序端口](gdi/src/escape.rs) · [OEM 元文件](gdi/tests/fixtures/win101-oem-escape.met)

在原生或 OEM 元文件的每条记录之前，`PlayMetaFile` 以状态 `0` 调用目标 DC 的中止过程。可见区域外的点 `SetPixel` 和起始点 `FloodFill` 会被跳过，播放器继续处理下一条记录。如果中止过程失败，回放返回 `Aborted`，释放临时对象并保留已绘制的像素。打印适配器取消打开的作业。元文件句柄在下次运行时仍可使用。[播放器](gdi/src/metafile/native.rs) · [用于裁剪验证的 OEM 元文件](gdi/tests/fixtures/win101-oem-clipped-drawing.met)

命名变体 `CreateMetaFile` 和 `CloseMetaFile` 可通过 `record_file_metafile` 使用。POSIX 适配器在绘制开始前在同一目录中打开临时文件，并在 DC 成功关闭后通过 `rename` 发布完整流并返回元文件句柄。如果关闭失败，临时文件被删除，目标路径处的版本被保留。[文件适配器](programs/src/gdi_files.rs)

`Printer` 将打印机 DC 连接到打印队列。`STARTDOC` 打开作业，`NEWFRAME` 完成当前页，`NEXTBAND` 返回下一带的 32 位坐标以及页末尾的空矩形。`ENDDOC` 发布作业，`ABORTDOC` 取消作业。直接调用时，`Printer::escape` 在发送页面、刷新缓冲区或结束作业之前会考虑 `SETABORTPROC` 过程。页面大小、打印偏移和缩放由打印机配置文件设置。[打印驱动程序](gdi/src/spool/printer.rs) · [Microsoft Windows 1.03 SDK，第 3.11 节](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

`print_pbm_metafile` 从原生或 OEM 元文件回放文档。`STARTDOC` 准备光栅，`NEWFRAME` 以设定高度的带发送它并为下一页清除表面，`ENDDOC` 通过 POSIX 发布文件。页面在切片之前绘制，因此带之间的环绕保留原始像素。编码器需要一行的缓冲区。自行管理页面和带的应用程序使用 `Printer::escape` 和 `write_pbm_page` 或将它们自己的字节传递给驱动程序。[光栅适配器](programs/src/gdi_spool.rs) · [PBM 格式](https://netpbm.sourceforge.net/doc/pbm.html)

端到端测试从原生和原始 OEM 元文件打印两页，比较它们的字节，并验证在取消后以及在没有 `ENDDOC` 的流之后发布的文件被保留。对于 `LPT1:` 目标，队列将应用程序生成的字节存储在一个打开的未命名临时文件中。`FLUSHOUTPUT` 将数据留在队列中，`ABORTDOC` 释放它，`ENDDOC` 通过 `/dev/lpt1` 发送流。测试比较并行端口接收到的所有字节，并验证在作业完成之前没有输出。[OEM 打印元文件](gdi/tests/fixtures/win101-oem-print.met) · [POSIX 队列适配器](programs/src/gdi_spool.rs)

`CreateBitmap` 和 `CreateBitmapIndirect` 在应用程序的字节缓冲区中创建 DDB。第一个计算对齐的行步幅，第二个在描述符中接受它。两者都复制可选源字节及其对齐，并且当宽度或高度为零时，返回共享的单色位图 1×1，如同 OEM 所做的那样。`BitmapBits`、`GetBitmapBits` 和 `SetBitmapBits` 传输最多 `stride × height × planes` 的前缀。[格式和传输](gdi/src/objects.rs) · [Microsoft Windows 1.03 SDK，第 131–132 页](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

DC 直接绘制到单平面 Hercules 或三平面 EGA DDB 中，仅更改可见位。对于 EGA，每个平面使用对应颜色分量的最高有效位，如同驱动程序中的 `ColorInfo`。兼容位图继承平面数和深度。[表面访问](gdi/src/surface.rs)

Windows 1.01 CompuData OEM 的所有 176 个命名导出在[导出表](gdi-exports.tsv)中都具有 32 位类型的入口点。`PlayMetaFile` 重放与 3.2 SDK 表中的 44 操作相对应的 OEM 格式命令，包括通过设备端口进行的 `Escape`。解码器在输出之前验证记录边界和对象引用。支持的 OEM 标记使用 14 字节头和 16 位记录长度。[播放器](gdi/src/metafile/legacy_playback.rs) · [Microsoft Windows 1.03 SDK，第 3.10 节](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

`InquireVisRgn` 返回 DC 所拥有区域的句柄。`SelectVisRgn` 将内容复制到当前对象并保存其句柄。`SaveVisRgn` 安装临时副本，`RestoreVisRgn` 恢复先前的句柄并释放副本。该区域可通过常规区域操作访问。其生命周期由 DC 管理。

`UnrealizeObject` 重置空闲非标准画刷的记忆图案相位。下一次画刷选择或区域填充使用 DC 中设置的图案原点。对于 Hercules，原点以表面坐标指定，阴影使用 `CDMAGDA.DRV` 掩码并为每个物理背景颜色记住单独的相位。`SetBkColor` 在物理颜色改变时切换所选阴影画刷的相位。

根据 SDK 契约，`SetEnvironment` 返回写入的字节数或删除时的 `-1`。OEM 返回成功标志。

`CreateDiscardableBitmap` 以指定 DC 的格式创建 DDB。如果缓冲区不足，应用程序通过 `reclaim_packed_bitmap_storage` 请求合适的存储。选中的位图以及来自已保存或锁定 DC 的引用会占用内存。驱逐后，选择、读取位和 `GetObject` 返回错误，如同 OEM 中一样。原生 `DeleteObject` 释放被驱逐对象的记录，而 Windows 1.01 OEM 对此返回零。[位图生命周期](gdi/src/object_lifecycle.rs) · [带打印的客户机检查](programs/src/bin/gdi-demo.rs)

`GDIInitApp` 以 `LMEM_MOVEABLE | LMEM_ZEROINIT` 标志请求 4096 字节，并在成功后立即释放该块，如同 OEM 中的 152 导出。客户机示例在 Hercules 输出之前测试内存不足、块清零以及缓冲区重用。[导出](gdi/src/call_frame.rs) · [客户机启动](programs/src/bin/gdi-demo.rs)

该库最多支持八个 DC 和每个复合区域最多 320 个矩形。示例将 `Gdi` 的实例存储在客户机的静态内存中，以便区域表和裁剪副本不占用其栈。原生应用程序使用此 API 为 DCPU-32 重新构建。运行原始 Windows 二进制文件需要单独的 x86、DOS 和 Win16 环境。

原生队列在移除后的压缩期间保留待处理项。在 OEM 中，这种操作组合可能返回已移除的项并丢失待处理项。排序模式与键分开存储，因此键 `0x4000` 可与其他 `i32` 值同等访问。
