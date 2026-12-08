[English](gpi.md) · [Русский](gpi.ru.md) · 简体中文 · [日本語](gpi.ja.md)

<a id="gpi-os2-11-в-dcpu-32"></a>

<a id="gpi-os2-11-in-dcpu-32"></a>

# GPI OS/2 1.1 在 DCPU-32 中

客户机库提供原生 Rust API。[名称和序号表](gpi-exports.tsv) 从 NE 模块 `OS2/DLL/PMGPI.DLL` 在 `Disk04.img` 版本 1.10（4.99）的两个名称表中提取。DLL 的 SHA-256 为 `4e801ac6b293da0f26cf503977b461e82cb989b74b01ec9591493fbb0884dc87`。该表包含 270 个名称，包括 Dev 导出和实用函数。`native_entry` 列指示原生配置中最近的已实现操作；破折号表示没有入口点。操作限制列在下面。公共操作的行为由 [Microsoft OS/2 程序员参考，第 2 卷，版本 1.1](../docs/os_2/Microsoft_-_OS2_Programmers_Reference_Volume_2_Version_1.1_1989.pdf) 描述。

公共 PMGPI 操作变换坐标并检查裁剪。[PMGRE 光栅核心](gpi/src/pmgre.rs) 寻址表面像素，选择物理调色板颜色，并将颜色与像素内容混合。颜色混合和最近颜色查找由单独的 [PMGRE 包](pmgre/src/lib.rs) 执行，该包静态链接到 GPI 用户库中。[PMGRE 表](pmgre-exports.tsv) 列出了原始 DLL 的 19 个命名导出（SHA-256 `48fc473e8633d8fe9b64c4de41a54af6566a096d58e8722d4d0d9a7e7821f70b`）。加载 NE DLL 并按序号调用原始 GREENTRY 入口点尚不可用。

FillPath、EndArea、矩形填充和区域填充使用 [Vello CPU](gpi/src/path/vector_fill.rs) 分块计算路径的像素覆盖率。斜边处保留 GPI 的整数像素规则。坐标超出亚像素范围时，Vello 光栅化裁剪后的离散区域。GPI 应用设备裁剪和填充图案，PMGRE 按所选混合模式写入结果。 轴对齐矩形直接使用 Vello 的矩形图元，包括区域和描边中使用的矩形并集。

Vello CPU 对水平、垂直和斜线段的几何描边进行光栅化，支持平端、方端和圆端，以及斜角、圆角和斜接。轮廓边界附近沿用 GPI 的整数像素规则。源坐标超出 Vello 亚像素范围时，GPI 在光栅化前将展开的描边轮廓裁剪到设备绘制区域。混合前先合并覆盖区域，因此相交线段只会改变每个像素一次。

Vello CPU 也光栅化 FOCA 轮廓文字、字体标记和不透明的标记背景。文字背景和修饰线使用 Vello 的矩形图元。遇到缩放、旋转或倾斜时，GPI 先用原有的整数逆变换计算设备像素区段，再将其光栅化。GPI 在轮廓边界保留 EGA 像素规则，并对覆盖结果应用字符裁剪、半色调和混合模式。

Vello 分别计算光栅标记的前景和背景覆盖率，包括内置 EGA 标记。轴对齐的标记将位图单元直接映射到设备矩形。对于旋转或倾斜的标记，GPI 从原始位图采样生成设备像素区段。

Vello 也计算位图字形的覆盖率。如果变换将字形的多个像素映射到同一设备像素，GPI 会按源位图的行顺序应用前景和背景混合模式。

绘制单像素宽的线条时，Vello 沿主轴对实线或虚线区段进行光栅化。GPI 将覆盖的样本映射到精确的设备坐标，并保留 EGA 的中点规则、虚线相位和共享端点行为。

`GpiImage` 和 GOCA 图像回放使用 Vello 对有限大小的位图块进行最近邻采样。GPI 对打包的行进行裁剪，并对采样像素应用前景和背景混合模式。

`GpiBitBlt` 和 `GpiWCBitBlt` 将精确的 RGB 样本和目标像素覆盖交给 Vello。GPI 计算整数源坐标和 AND/OR 压缩，再应用 ROP3 和目标调色板。重叠复制使用原始源位图的快照。

设备矩形、边框、AND/XOR 掩码和清除操作使用 Vello 计算矩形两个轴上的覆盖率。GPI 应用各操作的裁剪和调色板规则。索引位图填充与清除可以连续写入每行中被覆盖的区段。

`GpiSetPel` 在坐标转换后使用 Vello 计算单个设备像素的覆盖率。GPI 保留裁剪、混合、边界累积和命中报告。

`make -C os gpi-check` 命令构建 DCPU-32 可加载模块，并将它们放入客户机磁盘的 `/native` 目录中。[PMGPI.DLL](gpi/examples/pmgpi.rs) 导出 GPISETDRAWCONTROL（17）、GPIQUERYDRAWCONTROL（18）、GPISETCOLOR 和 GPIQUERYCOLOR（108–109）、GPISETBACKCOLOR 和 GPIQUERYBACKCOLOR（110–111）、GPISETMIX 和 GPIQUERYMIX（112–113）、GPISETBACKMIX 和 GPIQUERYBACKMIX（114–115）。序号 116–125 设置和查询线型与线宽、端点形状以及连接形状。设置类型和连接时，将 LINEBUNDLE 传递给 GREENTRY7，选择器为 0x4218，掩码为 0x40 和 0x100。类型和连接的原生查询接受 SegmentStore 以检查开放段模式。[PMGRE.DLL](gpi/examples/pmgre.rs) 导出 GREENTRY3 用于查询绘图标志（选择器 0x4205），以及 GREENTRY6 用于更改颜色和混合模式（选择器 0x4219，属性 1–4）。GPISETCURRENTPOSITION（126）和 GPIMOVE（128）将两个有符号 32 位坐标的点传递给 GREENTRY4（序号 14，选择器 0x4018）。GPISETARCPARAMS（134）通过 GREENTRY4 以选择器 0x4001 传递四个有符号 32 位系数 P、Q、R、S。GPIQUERYARCPARAMS（135）按相同顺序将它们写入应用程序结构。GPIFULLARC（137）使用 GREENTRY4，选择器为 0x4004–0x4006，GPIPARTIALARC（138）将中心、缩放和角度传递给 GREENTRY7，选择器为 0x4003。GPIQUERYCURRENTPOSITION（127）将两个坐标写入应用程序缓冲区。两个模式设置函数都调用 PMGRE 序号 16。零模式恢复默认值。[客户机加载器](programs/src/gpi_files_native.rs) 通过 POSIX 和 9P 打开文件，以读和执行权限映射它们，并通过 ELF32 符号表中的名称或 OS/2 序号查找函数。序号存储在每个导出函数的代码段名称中。为了查询 DCTL_DISPLAY 和 DCTL_BOUNDARY，PMGPI 模块导入 PMGRE 模块的序号 13。加载器在 PMGPI 的私有副本中绑定此 DCPU-32 相对调用（PC26），然后将页面从写模式切换为读和执行模式。PMGRE 在 PMGPI 的整个生命周期内保持加载。DCTL_ERASE 从呈现空间读取。呈现空间由同一构建的应用程序通过引用传递。用于验证名称、序号和导入的原始 NE 文件可以在 `/OS2/DLL` 中单独连接。

在原生 PMGPI 中，序号 195–198 以 16.16 格式设置和查询标记符号及其单元格尺寸。对于写入，PMGPI 将 MARKERBUNDLE 结构传递给 GREENTRY7（PMGRE 序号 17），选择器为 0x4218，图元类型为 3，符号的掩码为 0x20 或尺寸的掩码为 0x40。

GPIMARKER 和 GPIPOLYMARKER（199–200）通过 GREENTRY4 和 GREENTRY5 绘制。GPILINE（129）、GPIPOLYLINE（130）和 GPIPOLYSPLINE（141）将点传递给 GREENTRY5，其中线条使用选择器 0x4019，样条使用选择器 0x400C。加载 PMGRE 后，客户机加载器将 GREENTRY5 绑定到同一 GPI 构建中的光栅化器。因此，通过 DLL 的路径使用与静态调用相同的坐标变换、裁剪和颜色混合。客户机测试针对生成的 Hercules 帧验证单个标记和来自数组的两个标记、线条以及样条。

GPIERASE（16）使用选择器 0x40A7 调用 GREENTRY3。GPIBOX（131）将角和圆角尺寸传递给 GREENTRY4，使用选择器 0x4007–0x4009。原生 GPIBOX 支持方形角和圆角的填充、轮廓和组合模式。圆角尺寸以世界坐标指定角椭圆的完整轴。任一轴上的零尺寸产生方形角。笔位置保持不变。

在构建 4.99 中，GPIQUERYPEL 入口点（PMGPI 序数 217）位于 NE 模块中的 0004:9435。两个远调用重定位，0004:9455 和 0004:949D，引用 PMGRE 序数 14（GREENTRY4）。在两次调用之前，PMGPI 传递 32 位选择器 0x00004027。对于 GPISETPEL（序数 216），辅助过程 0004:6AFB 通过重定位 0004:6B24 使用选择器 0x4028 调用同一个 GREENTRY4。原生 PMGPI 在序数 216 和 217 下导出这两个操作，并使用相同的选择器调用 GREENTRY4。GREENTRY4 将操作传递给客户机进程的光栅化器。客户机测试验证写入前后的读取、裁剪以及生成的 Hercules 像素。原生签名接受对 PS 的引用、一个点、一个零保留参数和一个选择器。

原生 PMGPI 导出用于设置和读取模型矩阵（80–81）以及页面输出窗口（85–86）的操作。写入时使用 GREENTRY5，读取时使用 GREENTRY4。模型矩阵查询接受一个 SegmentStore 以检查打开段模式。客户机通过一次从世界坐标到屏幕坐标的 GpiConvert 调用验证两种变换。

DefaultView（83–84）和 Viewing（87–88）矩阵操作最多接受九个 MATRIXLF 元素。要读取 DefaultView，PMGPI 使用选择器 0x4089 调用 GREENTRY4。要读取 Viewing，PMGPI 直接访问呈现空间。写入所有三个矩阵使用客户机进程中的共享验证和组合代码。

图形字段和查看限制操作（89–92）通过 GREENTRY4 使用选择器 0x4091–0x4094。字段以页面单位指定，查看限制以模型坐标指定。原生 GpiSetViewingLimits 在给定空指针或两个轴上从 LONG_MIN 到 LONG_MAX 的矩形时移除限制。查询在限制被移除时返回此矩形。

轮廓的开始和结束（245–246）通过 GREENTRY4，闭合图形（247）通过 GREENTRY3。GPIMODIFYPATH、GPIFILLPATH 和 GPISTROKEPATH（251、253、285）使用 GREENTRY5。这些操作每个呈现空间使用一个轮廓（id 1）。客户机测试创建一个用于裁剪的闭合轮廓，描边第二个轮廓，并扩展和填充第三个轮廓。

GPISETCLIPPATH（244）使用选择器 0x404F 调用 GREENTRY5。原生调用接受一个额外的 ClipPath 缓冲区，该缓冲区必须在呈现空间借用期间保持可访问。SCP_AND 消耗当前轮廓并将其与先前的裁剪区域相交。SCP_RESET 移除所有裁剪轮廓。

GPIBEGINAREA（150）和 GPIENDAREA（151）使用 GREENTRY4 以及选择器 0x4046 和 0x4047。开始区域接受填充规则 BA_ALTERNATE 或 BA_WINDING 以及 BA_BOUNDARY 标志。完成时，未闭合的图形被闭合，区域被输出。

GPISETCP（164）和 GPIQUERYCP（165）通过 GREENTRY4（0x40B4）和 GREENTRY3（0x40B3）更改和读取呈现空间的代码页。GPIQUERYDEVICEBITMAPFORMATS（211）通过 GREENTRY5（0x40D0）写入平面数和每像素位数对。第一种格式最接近设备格式，超出支持格式数量的单元格用零填充。

原生 PMGPI 中的 GpiConvert 导出（序数 93）通过 GREENTRY7 使用选择器 0x4096 传递源和目标坐标空间、点数组及其数量。原生操作在写入结果之前验证整个指定范围。在打开段中，GpiConvert 在 DM_DRAW 模式下允许。在 DM_RETAIN 和 DM_DRAWANDRETAIN 中，调用返回错误，点保留其原始值。

GpiMove 和 GpiSetCurrentPosition 通过 GREENTRY4 使用选择器 0x4018 进行普通直接移动。GpiLine 和 GpiPolyLine 调用 GREENTRY5（序号 15），选择器为 0x4019。对于 GpiLine，点数为 1。GpiMove、GpiSetCurrentPosition、GpiQueryCurrentPosition 和 GpiLine 接受可选的段存储作为第三个参数。写入开放段时，移动存储 GSCP 命令（0x21），线条存储 GCLINE（0x81）。在 AM_PRESERVE 模式下，GpiSetCurrentPosition 通过 GPSCP（0x61）保存旧笔位置。GpiMove 保持栈不变。对于 DM_RETAIN 模式下的开放段，GpiQueryCurrentPosition 返回错误。GpiLine 和 GpiPolyLine 包含最终像素。连续段共享一个公共顶点一次。GpiMove 或 GpiSetCurrentPosition 即使在相同位置也会开始新段。关闭 DCTL_DISPLAY 的段不会抑制下一段的开始。重放 GOCA 命令时适用相同规则。GpiPolySpline 通过相同序号以选择器 0x400C 传递控制点。对于 GpiMarker，PMGPI 首先通过 0x4018 移动笔，然后以选择器 0x403A 和零个额外点调用 GREENTRY5。GpiPolyMarker 通过相同调用传递第一个点之后的剩余点。在原生接口中，计数受传递数组长度的限制。

原生 GpiPolyLine 在点数组之后接受可选的 SegmentStore 和 PolylineStorage。在写模式下，点被复制到传递的缓冲区中，因此源数组可以立即重用。整个调用创建一个元素，无论其中包含多少个 GOCA 命令 0x81。缓冲区需要每个点 8 字节，以及每组最多 31 个点需要 2 字节。最大记录大小为 63 KiB。空折线会被跳过。

原生 GpiPolySpline 接受相同的参数用于段记录。GOCA 命令 0xA5 存储完整的三元组点，在 PC Long 中每条命令最多十条曲线。MET 和段解码器也接受带有给定起始点的 0xE5。展开坐标时，GpiGetData 保留完整三元组并使用 0xA5 进行延续。

GpiSetColor、GpiSetBackColor、GpiSetMix 和 GpiSetBackMix 使用 GREENTRY6（序数 16）以及选择器 0x4219。属性编号分别为 1、2、3 和 4。PMGPI 为颜色 CLR_DEFAULT（−3）和混合模式 0 传递默认恢复标志。对于背景，CLR_DEFAULT 恢复颜色 0。

原生 GpiSetColor (108) 和 GpiSetBackColor (110) 接受可选的段存储。颜色由 GSICOL (0xA6) 和 GSBICOL (0xA7) 命令保存。在重放期间，普通值根据当前逻辑颜色表进行解释。从 −1 到 −5 的系统颜色（包括 CLR_DEFAULT）以标志 0x01 和正颜色编号记录，如同在 OS/2 4.99 中那样。解码器还读取带有标志 0x40 和 0x80 的早期 DCPU-32 记录。

原生 GpiSetMix（112）和 GpiSetBackMix（114）也接受可选的段存储。GSMX（0x0C）和 GSBMX（0x0D）命令为后续图元设置前景和背景模式。绘制和移除动态时，前景始终通过 XOR 绘制，背景保持透明，包括复合命令内的图元。

原生 GpiSetLineType（116）、GpiSetMarkerSet（193）和 GpiSetMarker（195）使用 GSLT（0x18）、GSMS（0x3C）和 GSMT（0x29）命令记录后续图元的属性。重放 GSMS 时，非零标识符必须引用当前呈现空间的逻辑字体。

重放 MET 和 GpiPutData 时，GOCA 命令 0x0A 和 0x26 设置前景色。变体 0x4A 和 0x66 为 GpiPop 保留先前的颜色。短代码根据 OS/2 4.99 的规则选择系统颜色。扩展索引按小端字读取。值 0xFF00–0xFF0A 对应短代码，零字选择默认颜色。命令 0x0B 和 0x4B 被跳过而不更改背景。段在转换坐标时保留这些命令的原始字节。GOCA 前景色命令和长背景命令 0xA7 和 0xE7 保留不在当前表中的偶数索引。颜色查询和 GpiPop 使用这些索引工作。线条、GpiSetPel 和 GpiImage 在绘制前解析两种颜色。GpiImage 即使使用透明混合也检查背景颜色。直接 GpiSetColor 和 GpiSetBackColor 接受从 −26 到 0xFFFFFF 的值，并在绘制时检查颜色可用性。代码 −10…−26 使用默认 PM 系统调色板的测量值。GpiQueryBackColor 保留 CLR_DEFAULT（−3）和显式索引 0 之间的区别。两者在绘制时都使用逻辑索引 0 的颜色。在不绘制的情况下记录段时，正值存储在低 24 位中，负代码必须具有 GOCA 记录支持的形式（−5…−1）。带记录的绘制模式拒绝不适合该字段的值。

<a id="запуск"></a>

<a id="running"></a>

## 运行中

构建[客户机工具包](README.zh-Hans.md)。要在没有窗口的情况下测试，运行 `make -C os gpi-check`。要使用 Hercules 监视器和 SDL3 运行，运行 `make -C os gpi`。PS 状态测试由命令 `cargo test --manifest-path os/Cargo.toml -p dcpu32-gpi` 运行。

该[示例](programs/src/bin/gpi-demo.rs)创建一个[呈现空间](gpi/src/lib.rs)，原点位于左下角，通过 POSIX 将线段记录到元文件 `/tmp/gpi-demo.met` 中，读回它，将其重放到 PS 中，并添加一个单独的 pel 和一个圆。Hercules 适配器从上到下打包行。应用程序通过 `/dev/hgcctl` 启用图形模式，并将完整帧记录到 `/dev/hgc` 中。POSIX 服务通过[9P 导出](user/src/ninep/graphics.rs)执行操作，[驱动程序进程](user/src/bin/hgc-server.rs)更新视频内存。微内核提供 IPC 和隔离。[可见帧检查](image/tests/gpi.rs)在加载后比较每个像素。

在 GpiLoadFonts 的原生配置文件中，POSIX 适配器通过显式路径打开模块，或在 CONFIG.SYS 的 LIBPATH 目录中搜索名称，并遍历 FOCA 光栅和轮廓资源。在构建 4.99 的 FONTS.DLL 中，这些是 14 个光栅字体和四个轮廓字体（Courier、Courier Italic、Helvetica 和 SANS）。SANS 有一个四字节的最后一个单元格，相应的轮廓跟随前一个字形的终止符。应用程序存储读取的目录，并可以将其附加到多个呈现空间而无需复制。每个呈现空间支持一个私有目录。GpiUnloadFonts 在关联的本地标识符被删除后分离它。客户机根据 /CONFIG.SYS 中的 LIBPATH=/OS2/DLL 条目加载 FONTS。对于没有扩展名的名称，适配器追加 .DLL。目录以分号分隔列出；名称的大小写在 POSIX 空间中保留。进程所有线程的自动注册尚不可用。

要让客户机通过 POSIX 和 9P 从归档磁盘读取原始字体，请从 `Disk03.img` 中提取 `OS2/DLL/FONTS.DLL` 并在启动时传递该路径。参考测试将拉丁字母 A 和希腊字母 α 与 Courier 资源 1002 的两个独立掩码进行比较。页 437 的字节 E0 对应于字体中索引为 280 的 α。

```sh
make -C os gpi-check GPI_FONT_DLL=/path/to/FONTS.DLL
```

要测试在原始 DLL 中按名称查找函数，请将构建 4.99 的 `PMGPI.DLL` 和 `PMGRE.DLL` 放在一个目录中并通过 `make -C os gpi-check GPI_MODULE_DIR=/path/to/modules` 传递。客户机通过 POSIX 和 9P 在 LIBPATH 中找到这两个模块。对于 GpiQueryPel，它从 NE 重定位链中读取导入的模块名和序号，并将它们与 GREENTRY4 导出进行匹配。调用点偏移对于构建 4.99 是已知的。使用找到的序号，它检查模块入口点表中的条目。这指定了段号、偏移和导出标志。在构建 4.99 中，GPISETPEL 位于段 4 的偏移 0x9837 处，GREENTRY4 位于段 1 的偏移 0x02C3 处。客户机从 /native 中的原生模块执行像素写入和读取。原始 NE 文件用于验证名称、序号和重定位。

对于线条属性，原始 GpiSetLineWidth、GpiSetLineWidthGeom 和 GpiSetLineEnd 调用 GREENTRY7（序数 17，选择器 0x4218）。原生操作分别通过掩码 0x10、0x20 和 0x80 读取 LINEBUNDLE 字段。GpiSetAttrs 和 GpiQueryAttrs 支持两种宽度、线型（掩码 0x40）以及 LINEBUNDLE 中的端点形状。设置会在更改状态之前验证所有选定字段。通过 GREENTRY6 使用选择器 0x4217 的查询仅写入选定字段。使用零掩码时，它返回默认值掩码，保留整个缓冲区。

<a id="текущее-покрытие"></a>

<a id="current-coverage"></a>

## 当前覆盖范围

原生 GpiSetViewingTransformMatrix 和 GpiQueryViewingTransformMatrix（87–88）设置和读取新段的矩阵。GpiSetViewingTransformMatrix 接受 TRANSFORM_REPLACE 并要求闭合段。新段为后续输出和关联保留矩阵。立即输出使用 GpiSetDefaultViewMatrix 从默认页面坐标进行变换。在 OS/2 4.99 上，源 x=11 的线条立即绘制在 x=11 处，在平移 +10 的段中绘制在 x=21 处，在下一个平移 +20 的段中绘制在 x=31 处。再次重放第一个段保留 x=21。GpiRestorePS 可以在段关闭后恢复段内生效的矩阵以用于立即输出。

GpiSetPickAperturePosition 和 GpiSetPickApertureSize 以页面坐标设置拾取孔径的中心和大小。默认大小根据 Hercules 字符单元高度（14 像素）和当前输出窗口缩放计算。GpiQueryPickAperturePosition 和 GpiQueryPickApertureSize 读取结果值。GREENTRY4 允许通过选择器 0x40AC 和 0x40AD 读取并替换同一矩形。在已选择位图的上下文中，相关性检查在将孔径变换到设备坐标后包含顶部和右侧边界。0×0 的孔径测试单个像素。这已针对 OS/2 4.99 的立即输出和保留段的相关性进行验证。

DCTL_CORRELATE（5）为直接绘制操作启用孔径检查。PMGRE 将该标志存储在位 0x04 中，可通过 GREENTRY3 和 GREENTRY5 访问。线条、标记、曲线、框、区域、轮廓、文本、位图、GpiPutData、GpiElement、GpiPlayMetaFile 和 GpiWCBitBlt 在绘制命中孔径时返回 GPI_HITS（2）。立即执行期间的 GpiCallSegmentMatrix 也返回 GPI_HITS，并保留命中列表。DCTL_DISPLAY 独立控制输出。在 DM_RETAIN 中记录调用以及普通段重放保留普通状态。使用 SUP_SUPPRESS 时不绘制元文件且没有命中。GpiWCBitBlt 检查目标矩形的可见像素，排除右侧和顶部边界。GpiBitBlt 保留普通操作状态。

GpiQueryPickCount (39) 和 GpiQueryPickData (40) 读取命中列表。记录从 1 开始编号。在直接绘制期间，具有相同 32 位标签的相邻命中占用一条记录。GpiCorrelateSegment、GpiCorrelateChain 和 GpiCorrelateFrom 保留结果以供后续查询，无论传入的段/标签对缓冲区容量如何。GpiQueryStackFormat0 (41) 从最外层到最近读取调用段的路径。每条记录包含一个 16 位命令偏移和一个 32 位标签，均为小端序。缓冲区较短时，函数复制可用字节，返回 2 并报告完整深度。原生 PS 在 128 条调用段记录中存储前 64 个命中。对于没有 GOCA 编码的命令，返回零偏移。

GpiVectorSymbol（256）在当前呈现空间中绘制直到 FF 字节的矢量符号命令。原生调用接受缓冲区指针和长度。流使用短 PC 坐标。部分弧的缩放和角度以 32 位 FIXED 传递。支持折线、相对段、样条、圆角以及过点弧的当前和指定变体。绘制前执行流结构验证，结果考虑 DCTL_CORRELATE。

GpiSetStopDraw 和 GpiQueryStopDraw 控制单个呈现空间的重放停止。要从另一线程控制，应用程序在创建 Gpi 时传入共享的 StopDraw。在调用 GpiDrawChain、GpiDrawFrom、GpiDrawSegment、GpiDrawDynamics、GpiPlayMetaFile 和 GpiPutData 时以及绘制命令之间检查该标志。标志重置后，应用程序可以再次调用该操作。

GpiStartRequest（序数 254）保留一个 PS，根据当前绘制模式以及段和元素状态检查请求标志。原生接口返回 PM 代码并在成功时写入 `GpiRequest`。销毁对象释放 PS。请求活动期间重新进入返回 `0x20dd`。

重放动态段时，GpiWCBitBlt 以零目标操作数计算掩码颜色，并通过 XOR 与帧混合。GpiRemoveDynamics 重新应用相同的掩码。普通重放使用当前目标像素作为 ROP 操作数。

GpiGetData 从字节偏移读取闭合段。GpiQuerySegmentLength（序数 50）返回段流大小减去 14 个头部字节。对于完整头部，这是 GOCA 命令的长度，包括组帧。如果字节级编辑缩短了头部本身，结果为负。对于未知段和 GPIT_MICRO，结果为 −1。DFORM_NOCONV 返回段坐标格式 PCSHORT 或 PCLONG。导出支持存储的 GOCA 命令、移动、线条、标签、标签和注释。对于单独的 Pel 和 Color 原生元素，GOCA 编码尚不可用。

SEGSGWOpenSegmentWindow（序数 264）在段流的第一部分上打开窗口。原生接口接受带有有效载荷字节的借用部分列表。SEGSGWNewPartData（序数 273）将 32 位偏移移动当前部分的长度并打开下一个。部分大小限制为 65 535 字节。最后一部分之后，调用返回 0 并保留当前窗口。

GpiPutData 每次调用最多接受 63 KiB 的图形命令。计数器指示已处理的字节数，并允许从不完整命令的开头重新传输。原生 GOCA 解码器命令支持 PCSHORT、PCLONG 和 S370SHORT 坐标。在保留模式下，段从输入缓冲区借用字节，在插入模式下元素指针必须位于段的末尾。

PMGPI 解码器接受光栅传输命令 0xD6。在记录的 GpiWCBitBlt 命令中，长度字节包括头部。通过 GpiPutData 导入的顺序保留有效载荷长度。目标坐标使用 PCSHORT 或 PCLONG，源坐标在两种格式中均占用四个 32 位字段。原生 GpiWCBitBlt 接受 SegmentStore 作为最后一个可选参数。在打开的段中，DM_RETAIN 记录操作，DM_DRAWANDRETAIN 记录并绘制。从位图传输时，段借用该位图直到操作或段本身被删除。Rust API 中的 GpiGetData 转换目标坐标，同时保留原始源坐标宽度和 32 位位图描述符。`Recorder::wc_bit_blt` 将位图快照和 D6 命令直接保存到 MET 中。

GpiErrorSegmentData（15）返回段标识符和最后错误的上下文。GPIE_DATA（2）和 GPIE_ELEMENT（1）上下文返回传入缓冲区中命令的字节偏移，GPIE_SEGMENT（0）在回放期间返回元素编号。嵌套段出错时，返回其标识符和位置。没有保存的错误时，导出返回 −1。

原生导出 GpiGetData（28）和 GpiPutData（29）将每次调用的传输限制为 63 KiB。与构建 4.99 一样，原生 GpiGetData 仅接受 DFORM_NOCONV。Rust API 在读取时支持显式格式转换。GpiPutData 的零格式选择 PS 坐标格式。如果没有处理任何命令，原生 GpiPutData 返回错误并保留输入字节计数。保留命令时，输入缓冲区 `SegmentData` 的生命周期与使用它的段存储一样长。

GpiBeginElement（70）和 GpiEndElement（71）将序列组合为具有类型和描述的单个可编辑元素。要记录，应用程序传入 ElementStorage 缓冲区。GpiCloseSegment 终止打开的元素。GpiQueryElement 以 PCLONG 返回主体。GpiGetData 添加 GBEL（0xD2）和 GEEL（0x49）命令，GpiPutData 接受完成的组作为单个元素。组内的段调用在记录或导入后参与回放、相关性和循环检查。

GpiSetSegmentOffset 和 GpiQuerySegmentOffset（序数 72–73）在保留模式下处理打开段的字节位置。零表示 GOCA 的第一个字节，−14 对应头部的开始，上限等于段长度。设置字节位置保留元素编号。通过 GpiSetElementPointer 定位将字节位置返回到所选元素的开始，元素零对应头部的开始。

GpiInsertData、GpiDeleteData 和 GpiWriteData（序数 74、75 和 77）在当前位置修改段字节。GpiMoveData（76）在命名段之间复制字节覆盖现有字节，如果在源末尾只能复制请求范围的一部分则返回 2。从 −14 到 −1 的偏移寻址头部，GOCA 命令从零开始。编辑头部时，SegmentByteStorage 必须保存整个原始和修改后的流。编辑命令时，命令本身的空间就足够。成功时缓冲区成为段存储。属性字的更改可通过 GPI 查询看到。前八个字节存储为不透明数据，链顺序由 SegmentStore 引导。GpiGetData 即使命令不完整也能读取命令。回放需要完整的头部和有效的命令流。

GpiCallSegmentMatrix 导出 GPSTM（0x64）、GCALLS（0x07）和 GPOP（0x3F）命令。单独的调用占用类型为 7 的元素。在组内，命令是其主体的一部分。导入时目标段必须已存在于呈现空间存储中。在 OS/2 4.99 中，DM_RETAIN 模式允许从链记录对目标段的调用。在立即调用、重绘和父相关性时，目标段必须从链中排除（ATTR_CHAINED=OFF）。

GpiSetCharAngle 和 GpiSetCharShear（175、177）接受可选的段存储。普通 GOCA 命令使用 0x34 和 0x35，AM_PRESERVE 模式使用 0x74 和 0x75。两个命令都存储带符号的坐标对。GpiPop 恢复先前的角度和倾斜。在 CM_MODE2 中，角度设置光栅文本的基线。

GpiSetCharMode 和 GpiSetCharDirection（181、179）接受可选的段存储。模式和方向由 GOCA 命令 0x39 和 0x3A 记录，在 AM_PRESERVE 模式下使用 0x79 和 0x7A。GpiPop 为每个保存的属性弹出一个栈条目。对于方向，支持默认值和显式从左到右书写。

GpiSetCharSet（171）在 GOCA 命令 0x38 或 AM_PRESERVE 模式下的 0x78 中记录逻辑字体的本地标识符。回放期间，值 0 选择默认字体，其他支持的标识符在当前呈现空间中解析。GpiDeleteSetId 拒绝删除为 GpiPop 保存的标识符。

GpiCharString 和 GpiCharStringAt（189–190）接受可选的段存储和用于记录命令的缓冲区。GOCA 命令 0xB1 和 0xF1 使用当前字体绘制字符串并将笔移动到其末尾。空的 0xF1 仅设置位置。在 PCLONG 中，一次调用为当前位置记录最多 255 字节的字符串，或为给定位置记录最多 247 字节。

GpiCharStringPos 和 GpiCharStringPosAt（191–192）为命令 0xFEB0 和 0xFEF0 使用相同的缓冲区。GOCA 存储矩形、背景、裁剪和位置保留标志，以及可选的带符号间距。命令长度和字符串字节计数以最高有效字节在前记录，坐标和间距使用段格式。导入后的输出使用呈现空间的当前逻辑字体。

原生序数 GpiCreatePS 和 GpiDestroyPS（7 和 10）创建和释放关联的呈现空间。在普通呈现空间中，GPIF_LONG 选择 PCLONG，而 GPIF_SHORT 和 GPIF_DEFAULT 选择 PCSHORT。GPIT_MICRO 需要 GPIA_ASSOC 和 GPIF_DEFAULT。GpiQueryPS 返回类型 GPIT_MICRO。在此配置文件中，使用位图的光栅操作可以工作。段的打开、输出和相关性、GpiPutData 和 GpiElement 返回错误。格式在创建每个段时固定。在 DrawAndRetain 模式下，PCSHORT 之外的坐标在保存或输出命令之前被拒绝。应用程序传入打开的設備上下文和 PS 的单独位置。零页面大小取自设备，PU_ARBITRARY 模式除外。GpiDestroyPS 清除传入的段存储并返回设备上下文以供重新创建，保留像素。

DevOpenDC 和 DevCloseDC（1 和 2）使用应用程序分配的原生上下文。OD_DIRECT 选择 Hercules 并通过 POSIX 和 9P 检查 `/dev/hgc`。OD_MEMORY 使用应用程序的尺寸、调色板和缓冲区。打开设备的能力可以在创建 PS 之前通过 DevQueryCaps 查询。DevCloseDC 在分离 PS 后返回 DEV_OK 并释放缓冲区借用。如果 PS 处于活动状态或重复关闭，则返回 DEV_ERROR。

DevStdOpen（序数 259）通过 GREENTRY4 和 GREENTRY5 使用选择器 0x4203 和 0x4204 更改打开 HDC 的关闭标志。对于标记的 HDC，禁用 DevCloseDC 时记录的自动最终化。要获得完成的 MET，应用程序在 DevCloseDC 之前调用 GpiCloseMetaFile。重新打开 HDC 时，应用正常关闭。

DevQueryDeviceNames（序数 167）使用选择器 0x0209 调用 GREENTRY8。DISPLAY 驱动程序在通过 POSIX 和 9P 检查 `/dev/hgc` 后报告 HGC 设备。零容量查询返回记录数并保留缓冲区内容。正容量查询从 32 字节名称和 64 字节描述填充一对。打印队列数据类型的数量为零。

IBM4201 驱动程序报告型号 IBM 4201 Proprinter 和 IBM 4201 Proprinter II 以及数据类型 `IBM_Q_STD` 和 `IBM_Q_RAW`。零计数查询记录总数，正计数限制写入的元素数量。每条记录中终止零之后的字节被保留。与原始构建 4.99 一样，即使计数器和缓冲区已填充，对 IBM4201 的调用也返回 0。

DevPostDeviceModes（序数 3）将请求传递给 POSTDEVICEMODES（序数 32 PMGRE）。原生请求指定 DISPLAY 驱动程序、HGC 设备以及空逻辑地址或 `/dev/hgc`。对于 POSTJOBPROP、CHANGEPROP 和 QUERYJOBPROP 操作，可用的 HGC 返回 DPDM_NONE（0）并保留缓冲区。无效请求和不可用的设备给出 DPDM_ERROR（−1）。

GetDriverInfo 和 SetDriverInfo（序数 30 和 31 PMGRE）读取并替换 HDC 或光栅的 32 位驱动程序字。设置操作返回先前的值。原生接口区分软件光栅、HGC 和 MET 记录设备。允许从同一驱动程序的已打开 HDC 进行访问。无效请求返回 `0xffffffff`。新的 HDC 或光栅以零值开始，关联呈现空间会保留 HDC 值。

GREENTRY2（序数 12 PMGRE）支持带已打开 HDC 的双参数选择器 0x020A 及其全局形式 0x420A。两种形式都返回 0，与构建 4.99 中的处理程序相同。形式 0x020A 中的无效 HDC 或其他选择器返回 −1。

InnerGreEntry（序数 3 PMGRE）接受一个选择器、一个原生参数数组及其长度。选择器单独传递，不包含在数组长度中。根据选择器和长度，调度器选择活动的 GREENTRY2–GREENTRY10 处理程序之一。不支持的组合在访问 HDC、PS 或操作缓冲区之前返回 −1。加载器将 PMGRE 内部的相对 PC26 调用解析为 DLL 可执行节中经过验证的函数地址。

SSAllocSeg 和 SSAllocHuge（序数 100 和 101 PMGRE）通过 POSIX `mmap(MAP_SHARED)` 和 9P 图形服务返回调用方拥有的映射。普通段的大小为零表示 64 KiB。大请求指定最多 255 个 64 KiB 的完整块以及可选的剩余部分。该映射在 fork 时被继承。SSFreeSeg（102）通过 POSIX munmap 释放合适的槽位。该组的原生接口使用线性地址而不是选择器 80286。用于传递给另一个进程的标识符由 `SegmentAllocation::shared_id` 返回。

在 PMGRE 4.99 中，序号 4 (`GreInitialize`) 位于地址 `01:0438`。PMWIN 锁下的第一次调用创建两个堆和一个原子表。两次对 PMWIN.235 的调用使用 DOSCALLS.155 的结果作为记录 100 和 101。当另一个进程进入时，代码在共享表中查找该原子。检查地址 `01:05CA` 处的进程标志允许跳过重新注册，而地址 `01:062A` 处对 DOSCALLS.7 的调用安装进程终止处理程序。对于第一个进程，调用 `01:05BF` 导致加载并初始化驱动程序列表。初始化以选择子 `0x00D5` 在地址 `01:07AF` 处调用驱动程序入口点。对于下一个进程，`01:0874` 从已存在的记录中调用驱动程序。在 DCPU-32 配置文件中，图形服务在通过 9P 服务 POSIX 请求之前启动 Hercules 驱动程序一次。

`SSFlushSegs`（103，`0B:01E8`）在锁下遍历调用进程的段记录，释放其引用，并在最后一个引用之后将记录返回到空闲列表。传入的标志 1 触发对进程记录的额外清理。`SSServer`（104，`0B:0277`）在信号量上等待请求，并以代码 1 处理该请求。[原始模块的测试](gpi/tests/os2_exports.rs) 验证这三个入口点的地址和导入。记录 105–107 存在于 NE 入口表中，且导出标志已清除。

原生 `SSFlushSegs` 释放调用进程中 PMGRE 拥有的所有映射。使用标志 1 时，加载器还会关闭注册描述符 `/dev/gresession`。在 `fork` 之后，每个进程都有自己的映射表，因此子进程中的重置会保留父进程的映射。被撤销的段描述符返回零大小和空地址。稍后释放此类描述符不会影响新分配的映射。接收方可以用同一次调用关闭对所有先前发出的段的访问。

在原始 `SSServer` 中，子程序 `0B:0535` 遍历列表，并在 `0B:0560` 中以接收方的 PID 调用 `DosGiveSeg`（DOSCALLS.37）。在 [IBM OS/2 技术参考，第 2 卷](https://bitsavers.trailing-edge.com/pdf/ibm/pc/os2/OS2_1.x/84X1440_OS2_Technical_Reference_Volume_2_Sep87.pdf#page=118) 中，此调用向特定进程的地址空间发出一个选择器。对于大段，发出从第一个选择器开始。

图形服务存储共享段以供原生发出。已注册的进程打开 `/dev/gresegctl` 以写入大小并读取发出的标识符。重复命令传递已注册接收方的 PID。接收方打开 `/dev/gresegs/<id>` 并通过 POSIX `mmap(MAP_SHARED)` 映射该段。图形服务在打开时验证 PID，并通过本地 9P 扩展将相同的页范围交给 POSIX 服务器。只要存在允许的接收方或打开的映射，该段在控制描述符关闭后仍被保留。原生 `SSServer`（104）接受一个 PID，并向其发出调用进程拥有的段。接收方使用传入的标识符调用 `SegmentAllocation::attach`。权限列表绑定到活动 PID，包括进程代次。

原生加载器在绑定 PMGRE 后调用序数 4。`GreInitialize` 通过 POSIX 和 9P 打开 `/dev/gresession`。服务将注册绑定到 POSIX 服务器传递的 PID。对同一模块和进程的重复调用使用已打开的描述符，而在子进程中的调用则打开自己的描述符。关闭描述符或通知图形服务终止或 `exec` 会取消注册。在配置共享字体目录和段服务器之后，注册可用。这两个资源都属于图形服务。段服务器使用 GRE 注册来按 PID 发出。

`GpiLoadPublicFonts` 和 `GpiUnloadPublicFonts` (278 和 279) 使用选择子 `0x0233` 和 `0x0234` 访问 `GreEntry3`。原生模块通过 POSIX 加载 FOCA，并通过 `/dev/gpifontctl` 在图形服务中注册该文件。该服务检查支持的 FOCA 资源，按名称统计重复加载（忽略 ASCII 大小写），并在最后一次卸载时隐藏该条目。`read_public_fonts` 从 `/dev/gpifonts` 读取一致的快照到应用程序缓冲区。生成的字体可以传递给 `FontCatalog` 呈现空间的公共部分。已打开的 PS 可以通过同一适配器获取更新的快照。其目录的自动更新仍在进行中。

在原始版本中，`01:4C1D` 的卸载处理程序 4.99 递减模块条目的加载计数器，并将成功结果存储在 `AX` 中。在最后一次卸载时，如果至少一个条目的使用计数器仍非零，转换 `01:4CB2` 跳过删除。地址 `06:00DA` 处用于删除集合的处理程序递减此计数器，并检查在最后一次使用后是否可以释放（如果没有剩余加载）。在原生 GPI 中，将 LCID 绑定到快照中的字体会将描述符保留在 `/dev/gpifontref` 中。当最后一次加载消失时，服务器立即将模块从新快照中排除，并在最后一个描述符关闭后释放它。删除 LCID、重置和销毁 PS 会关闭相应的描述符。

DevEscape（序数 4）将 HDC 和请求传递给带有选择器 0x40D2 的 GREENTRY8。DEVESC_QUERYESCSUPPORT 读取 32 位命令代码。DISPLAY 的 DEVESC_QUERYVIOCELLSIZES 返回一个 Hercules 单元，大小为 9×14 像素。短缓冲区仅接收可用大小的数量或不含大小的头部，字段 `written` 包含写入的字节数。内存上下文报告单元查询不可用。

对于 `OD_METAFILE`，构建 4.99 将命令 8150–24449 和 40960–57343 存储在扩展 GOCA 命令 `FE D5 … 00 13` 中。命令标识符之后是 32 位代码和小端序的输入数据长度，然后是原始字节（包括零）。操作返回 0 并保留输出缓冲区。在原生调用中，`DeviceEscape::presentation` 传递绑定 PS 的借用，以便记录保持绘图操作顺序。在 PS 绑定之前记录时，页面描述符在绑定后填充。HDC 命令也在绘图操作记录暂停期间在 `GpiMTDisassociate` 和 `GpiMTAssociate` 之间记录。在回放期间，解码器在输出之前验证所有命令的长度。应用程序可以将绑定的打印机 HDC 传递给 `PlayMetafile::printer`。然后记录的命​​令经过正常的 DevEscape 处理程序，包括隐藏段中和 DM_RETAIN 模式下的 RAWDATA。SUP_SUPPRESS 禁用输出。端口错误时，回放停止。直接和排队模式使用现有的 POSIX 适配器和 9P。

对于直接数据传输，应用程序通过 `NativeDc::with_direct_printer` 绑定端口，并使用 `DevOpenDC(OD_DIRECT)` 打开 HDC。这样的 HDC 接受 `DEVESC_RAWDATA`（16303）。字节同步传输，包括嵌入的零字节。在原始构建 4.99 中，IBM 驱动程序 4201 在 STARTDOC 之前接受此调用，并允许来自两个已打开 HDC 的调用交错。 [LPT1 适配器](programs/src/gpi_printer.rs) 在每次调用期间通过 POSIX 和 9P 打开 `/dev/lpt1`。客户机 `gpi-check` 比较模拟器接收的流。

在直接原始打印模式下，STARTDOC（8150）在 HDC 上打开一个作业。重复启动返回 1710，在空闲 HDC 上以空输入启动返回 1711。ENDDOC（8151）和 ABORTDOC（8153）完成作业。重复完成或取消返回 1712，直到下一次成功的 STARTDOC。状态存储在 HDC 中，并在关闭时重置。作业控制命令保留输出缓冲区，并且不改变端口上的字节流。

在ENDDOC或ABORTDOC之后，FLUSHOUTPUT命令返回1712，如同构建4.99的IBM4201中那样。出错时，页面数据会被保留。在作业打开之前以及成功执行STARTDOC之后，该命令返回1。在光栅模式下，当前页面被清除。已直接发送或保存在队列中的字节仍保留在作业中。

原始配置文件接受 NEWFRAME（16300）、DRAFTMODE（16301）和 FLUSHOUTPUT（16302），而不向打印流添加字节。信息性 HDC `OD_INFO` 接受相同的命令并更新作业状态。此模式下的 RAWDATA 返回 1 而不访问端口。

构建4.99的IBM驱动程序4201报告支持DEVESC_NEXTBAND（8152），但该调用返回−1并保留输出缓冲区和计数器。这是在OD_DIRECT中针对IBM_Q_RAW和IBM_Q_STD的标准映像配置以及OD_INFO中观察到的。该驱动程序对不同的打印设置有一个单独分支。其行为尚未确认。支持查询和DEVESC_GETSCALINGFACTOR（1）调用本身返回0。本机配置文件重现了这些结果，而NEWFRAME和ENDDOC对光栅页面执行内部分片。

DEVESC_STD_JOURNAL（32600）通过 DEVESC_QUERYESCSUPPORT 检查支持，并接受二进制日志记录。原生应用程序通过 `NativeDc::with_printer_journal` 在其 POSIX 文件中绑定单独的记录。空块返回 1。对于非空块，成功返回 1，而缺少日志或写入错误返回 1713。输出缓冲区和打印状态被保留。原始 IBM 4201 使用 DOSWRITE 驱动程序文件操作。在存档映像的标准配置中，使用非空块的调用以保护异常结束。

对于 IBM 光栅配置文件 4201，应用程序将页面缓冲区和编码缓冲区传递给 `NativeDc::with_raster_printer`。关联的呈现空间绘制到大小为 960×792 像素的共享单色光栅中。已打开作业的 NEWFRAME 和 ENDDOC 使用 IBM Proprinter 命令编码页面。适配器在页面写入期间通过 POSIX 和 9P 保持描述符 `/dev/lpt1`。成功写入会清除光栅。使用 `OD_INFO`，应用程序可以绘制到 PS 中，完成页面会清除缓冲区而不写入端口。客户机测试将行和后续空白页的字节与原始构建 4.99 进行比较。

对于现成字节的排队传输，应用程序通过`NativeDc::with_printer_queue`连接`PosixPrinterQueue`。STARTDOC打开一个私有临时文件。RAWDATA和NEWFRAME追加作业数据，并在当前文件容量耗尽时打开下一个文件。ENDDOC通过单个描述符`/dev/lpt1`按顺序传递所有部分。当有两个输出字节可用时，本机ENDDOC在进程内报告作业标识符。ABORTDOC和关闭HDC会删除未完成的作业。没有适配器时，向光栅打印机发出的请求`OD_QUEUED`返回模式`OD_DIRECT`的HDC，如同已验证的配置4.99中那样。客户机测试检查ENDDOC之后页面是否出现在端口上，以及大于一个临时文件的作业是否被取消。

要记录 `IBM_Q_STD`，应用程序使用 MET 缓冲区和发布函数创建 `NativeDc::with_standard_spool`，然后调用 `DevOpenDC(OD_QUEUED)`。STARTDOC 打开 MET 并使用作业头作为其描述。绑定的 PS 记录图形操作。NEWFRAME、RAWDATA、DRAFTMODE 和 FLUSHOUTPUT 按调用顺序记录在它们之间。对于修改绑定 HDC 的命令，应用程序将 PS 传递给 `DeviceEscape::presentation`。ENDDOC 完成 MET 而不需要额外的 NEWFRAME，并完整发布它。在 ABORTDOC、发布错误或作业完成后，缓冲区可以重用。 [POSIX 适配器](programs/src/gpi_printer.rs) 创建一个私有文件，并在写入完成后以作业名称发布它。已使用的名称返回 EEXIST。

几何线宽在 GOCA 命令 0x15 和 0x55 中记录为一个标志字节和流坐标格式的数字。解码器还读取早期 DCPU-32 版本中带有额外零字节的文件。在 `IBM_Q_STD` 完成时，相邻的 EEBB 图形数据字段被合并，只要结果适合有符号 16 位字段长度。段长度继续仅计算有效载荷字节。原生处理程序重现了 [宽度为 3 的原始 MET](gpi/tests/fixtures/ibm4201-std-line-width.met)。原始 `GpiPlayMetaFile` 4.99 接受具有一个和三个 EEBB 字段的原生作业。

DevQueryHardcopyCaps（序数 5）将表单查询传递给带有选择器 0x40D3 的 GREENTRY6。屏幕、内存和元文件上下文返回零个表单并保留 HCINFO 缓冲区。无效 HDC、负参数以及请求正数表单时缺少缓冲区会产生 DQHC_ERROR（−1）。打印机表单仍在进行中。

在模式`IBM_Q_STD`中，原始IBM4201驱动程序写入MET队列。在作业文件4.99中，某些GOCA序言命令标识符以最高有效字节在前的方式写入。解码器对输出控制、颜色表、代码页、图形字段和DefaultView矩阵接受此顺序。对于此类序言的索引表，它将值`0xffff`和`0xfffe`识别为系统颜色−1和−2。序言命令`00 11`允许带一个已确认的零参数。当从(1, 1)到(12, 1)打印一行并随后执行NEWFRAME时，原始驱动程序写入了[验证MET](gpi/tests/fixtures/ibm4201-std-line.met)。当通过`GpiPlayMetaFile`回放时，此命令完成光栅页面。主机测试使用构建4.99的`IBMPRINT.DLL`中的回放参数。客户机场景将结果传递给现有队列`PosixPrinterQueue`。

自定义处理程序[`print_standard_spool`](programs/src/gpi_printer.rs)通过 POSIX 和 9P 从文件读取现成的作业。它使用绑定到排队 HDC 的专用光栅 PS。在打开作业之前，处理程序检查 MET 不包含 STARTDOC、ENDDOC、ABORTDOC 或 STD_JOURNAL。页面保存在私有临时文件中，直到 ENDDOC。回放或页面准备错误会取消作业。客户机测试从磁盘存档读取验证 MET，并将 LPT1 流与原始光栅进行比较。

<a id="служба-очереди-печати"></a>

<a id="print-queue-service"></a>

### 打印队列服务

[`/gpi-spooler`](programs/src/bin/gpi-spooler.rs)作为独立进程从 GPI 客户机存档启动。创建一个私有目录，例如`mkdir -m 700 /tmp/gpi-queue`，并运行`/gpi-spooler /tmp/gpi-queue`。应用程序在此目录中发布现成的 IBM_Q_STD 文件，文件名以`.met`结尾。当队列为空时，进程在检查之间等待一秒。`/gpi-spooler --once /tmp/gpi-queue`变体处理可用作业并退出。

服务按字典序选择就绪名称，并在打印前将每个文件原子重命名为唯一的`.printing-*`。成功打印后，文件被删除。在错误或进程中断后，捕获的文件仍可供检查。服务跳过此类名称，因为在设备错误时作业的一部分可能已经到达 LPT1。`make -C os gpi-check`在一次性模式下检查损坏作业的保留情况，以及等待队列中文件的进程打印作业的情况。

对于每个作业，服务通过 POSIX 和 9P 从`/dev/gpifonts`读取公共 FOCA 字体的快照。MET 逻辑字体标识符在回放期间在此目录中解析。服务启动后注册的字体可供后续作业使用。如果目录不存在，内置字体仍然可用。

在打印之前，服务统计MET中的裁剪路径选择，并在作业期间为其分配内存。重复的`SCP_AND`按记录顺序对路径求交。客户机测试比较由两条路径裁剪的光栅行`GpiImage`的IBM4201字节。

GpiConvPSH (262)返回常规 PS 的原生 GRE 描述符。PMGPI 和 PMGRE 使用同一个 PS 对象，因此转换保留其地址。描述符在 PS 被销毁之前有效。对于空描述符和微 PS，函数返回零。

GpiSetCharBox (173)接受可选的段存储。记录时，在 AM_PRESERVE 模式下使用 GSCC (0x33)或 GPSCC (0x03)。两个命令都存储 SIZEF 的有符号整数和单独的无符号小数部分。坐标格式转换保留负值和小数值，并区分显式指定的零与默认大小。GpiPop 恢复先前的字符单元，包括选择默认大小。

GpiSetMarkerBox 和 GpiQueryMarkerBox (197–198)接受可选的段存储。GpiSetMarkerBox 在 AM_PRESERVE 模式下存储 GSMC (0x37)或 GPSMC (0x77)。GpiPop 恢复单元大小。直接调用接受小数 SIZEF 大小，而记录到段需要整数世界单位。GpiQueryMarkerBox 对 DM_RETAIN 模式下的打开段返回错误。内存上下文使用 PU_PELS 选择默认大小9×9。内置标记使用测得的 EGA OS/2 4.99掩码。变换改变锚点，而设备光栅对标记框属性的任何值都保留大小和方向。在内存上下文中，属性接受有符号大小16.16。对于 Hercules，使用大小7×7并按单元大小进行光栅缩放。GOCA 沿两个轴保留指定大小，包括零宽度或高度。

GpiSetLineWidth、GpiSetLineWidthGeom、GpiSetLineEnd 和 GpiSetLineJoin (118, 120, 122, 124)接受可选的段存储。常规 GOCA 命令使用0x11、0x15、0x1A和0x1B。在 AM_PRESERVE 模式下，使用0x51、0x55、0x5A和0x5B，并且 GpiPop 恢复笔画属性。装饰宽度在 PS 中存储为16.16。记录到段需要以 GOCA 格式8.8精确表示乘数。几何宽度以世界单位存储，并在坐标格式之间转换。

GpiSetPatternSet、GpiSetPattern 和 GpiSetPatternRefPoint (144, 146, 148)接受可选的段存储。常规 GOCA 命令使用0x08、0x28和0xA0。AM_PRESERVE 使用0x48、0x09和0xE0，并允许通过 GpiPop 恢复所有三个属性。锚点以世界坐标存储。更改 PCSHORT/PCLONG 或坐标的字节顺序会保留其值。

GpiSetModelTransformMatrix (80)接受可选的段存储。对于保留模式下的打开段，函数使用 Replace、Add 或 Preempt 操作记录 GSTM (0x24)。DrawAndRetain 模式还会立即更改当前矩阵。GpiGetData 和 GpiPutData 保留矩阵应用于后续图元的顺序。

GpiSetAttrMode 和 GpiQueryAttrMode (94–95)设置和读取 PS 属性模式。AM_PRESERVE 通过 GpiSetCurrentPosition 保存模型矩阵、前景色和背景色、两种混合模式、线型、符号和标记集、弧参数以及笔位置。GOCA 中的保存命令包括 GPSTM (0x64)、GPSICOL/GPSBICOL (0xE6/0xE7)、GPSMX/GPSBMX (0x4C/0x4D)、GPSLT (0x58)、GPSMT (0x69)、GPSMS (0x7C)、GPSAP (0x62)和 GPSCP (0x61)。GpiPop (96)按相反顺序恢复共享栈中最多32个条目。在 GOCA 中，每个条目对应一个 GPOP 命令 (`3F 00`)。被调用的段只能弹出自己的条目，并在返回时恢复其余条目。其他图元属性的保存尚不可用。

GpiSetPel 在任何段模式下立即绘制。对于 MET `Recorder::set_pel`，它记录命令`D5 0A 80 01`，其中 POINTL 坐标按小端序排列。GpiPlayMetaFile 使用当前线条颜色和混合模式回放它，并保留笔位置。GpiPutData 接受常规段命令并拒绝此 MET 命令。

GpiRemoveDynamics 按链顺序从第一个名称到最后一个名称对动态段重复 XOR。如果最后一个名称不存在或位于第一个名称之前，处理继续到链的末尾。如果第一个名称不存在，像素被保留。GpiDrawDynamics 使用相同的名称范围，并在第一个段不在链中时跳过输出。GpiDrawDynamics 输出所选范围的动态段，包括编辑之后。移除时，保存的命令使用当前呈现空间属性以及该范围先前段的更改。要恢复先前的像素，应用程序使用相同的属性、变换、调色板和裁剪调用移除。记账假设段在一个呈现空间中显示一个图像。在清除表面和更改设备参数之前，也应移除动态段。

GpiSetPickApertureSize、GpiQueryPickApertureSize、GpiSetPickAperturePosition 和 GpiQueryPickAperturePosition (序数30–33)在页面坐标中工作。大小可以重置为默认值或显式设置。保留段的相关性在搜索期间使用传递给它的中心。

GpiSetTag (34)设置后续图元的有符号32位标签。初始标签为零。在保留模式下，段记录标签更改并在回放时应用它。元文件存储常规设置标签命令0x23，其四个字节的值按小端序排列。GpiQueryTag (35)通过输出指针写入标签，并对 DM_RETAIN 模式下的打开段返回错误。

GpiCorrelateSegment 在页面坐标中的拾取区域上搜索唯一的非零标签，包括被调用的段。被调用的段继承当前标签。在调用内部更改标签也会影响调用段的后续命令。命中栈中调用者的对存储调用时的标签。GpiCorrelateChain 和 GpiCorrelateFrom 按优先级顺序遍历链，直到标识符为零的段。对于每个命中，从图元到调用段返回段/标签对。深度限制截断链，短链用零填充。在应用程序的缓冲区填满后搜索继续。原生 PMGPI 导出36–38接受正缓冲区大小，并在错误时返回 −1。原生配置文件支持每个段实例最多256个不同的命中标签。

GpiQueryLineWidth 以格式16.16返回请求的装饰乘数。零请求恢复1.0。对于 Hercules，装饰线厚度为一个设备像素。原生 set_line_width 的成功结果在乘数大于1.0时包含警告标志。

选择了位图的上下文根据 OS/2 4.99的 EGA 配置文件使用装饰虚线掩码。对于 DOT、SHORTDASH、DASHDOT、DOUBLEDOT、LONGDASH 和 DASHDOUBLEDOT 类型，掩码周期分别为8、16、32、32、32和32。相位步长与沿 X 移动256单位和沿 Y 移动340单位成比例。裁剪保留跳过像素的相位，连接保留相位的小数部分。ALTERNATE 沿主导轴交替像素。当像素等距时，选择较小的坐标。在1位和4位 EGA 位图上的测量给出了相同结果。VGA 驱动程序使用相同的水平掩码，但对角线相位不同。Hercules 屏幕上下文使用自己的虚线掩码。

GpiErase (序数16)使用选择器0x40A7调用 GREENTRY3。使用颜色 CLR_BACKGROUND 清除会考虑图形字段和当前裁剪区域。活动裁剪路径和视图限制为后续绘制操作保留。

GpiModifyPath (序数251)将 MPATH_STROKE 传递给选择器为0x404D的 GREENTRY5。完成的路径保留设备坐标中的笔画宽度、端点和连接类型。GpiFillPath 应用当前填充，GpiSetClipPath 使用相同的笔画进行裁剪。

重复的 GpiModifyPath 描绘先前图形的轮廓。路径分别保留每个图形的轮廓，包括与其他图形相交区域内部的部分。GpiFillPath、GpiSetClipPath 和 MET 回放使用此几何。对于宽度为9的水平段，宽度为3的重复笔画使中间为空。对于具有方形端点的段 (10, 20)–(30, 20)，原生 GPI 和 OS/2 4.99在这些宽度下给出边界 (3, 13, 35, 25)。在重复扩展时，原生 GPI 用段近似圆形轮廓，如果结果轮廓超过路径容量则返回错误。

GpiStrokePath 接受已扩展的路径，使用当前几何宽度对其进行描边，并在成功填充后吸收它。在原生 MET 中，序列 GpiModifyPath → GpiStrokePath 产生的光栅与两次调用 GpiModifyPath 后跟 GpiFillPath 相同。

GpiStrokePath 使用当前区域图案填充已完成路径的笔画。在 Hercules 配置文件中，初始几何宽度为一个世界单位，默认端点为圆形，连接为斜切。GpiSetLineEnd 为开放图形选择平头、方形或圆形端点。GpiSetLineJoin 和 GpiQueryLineJoin 设置和读取连接类型 (LBB_JOIN)。斜切、圆形和斜接连接可用于开放和闭合图形。在闭合点，GpiCloseFigure 应用所选连接。当斜接连接长度与线宽的比率大于10时，Hercules 配置文件使用斜切连接。即使在 XOR 模式下，笔画交点也只绘制一次。GpiSetLineWidthGeom 以世界单位设置非负宽度；零给出空笔画。支持均匀缩放。在非均匀缩放下，调用返回错误并保留路径定义。

GpiWCBitBlt (序数284)将光栅传输到以世界坐标指定的矩形中。源坐标以映射像素指定。客户机测试检查 Hercules 上一位映射的行顺序。保留段保存源映射。GpiGetData 和 GpiQueryElement 导出带有32位映射描述符的 D6 命令，如 OS/2 4.99中那样。描述符是进程相对的。GpiPutData 接受 D6，其头部中的有效载荷长度既可单独存在，也可在 GBEL/GEEL 组内。导入单独命令时，复制的段持有对存储中找到的映射的自己的引用。导入的组在命令流中保留描述符。对于绘制和相关性，映射必须在存储中存活，或通过 GpiSetBitmapId 分配给此呈现空间。在 DM_RETAIN 中，可以保留未知描述符。OS/2 4.99格式在导出新命令时指定完整长度，并在导入时要求减去两字节头部。要在进程之间传输光栅，MET 将映射数据存储在文件本身中。对于带剪切或反射的旋转，与 OS/2驱动程序的对应关系尚未验证。

GpiRealizeColorTable和GpiUnrealizeColorTable以选择器0x40C6和0x40C7调用序数13 PMGRE（GREENTRY3）。在可编程索引表面上，物理寄存器属于调用代码。设置带REALIZABLE标志的表会在调用GpiRealizeColorTable时替换寄存器颜色。在本机配置文件中，用户颜色优先，其余逻辑颜色映射到最近的物理颜色。带REALIZED标志的查询在寄存器改变之前计算预期颜色。GpiUnrealizeColorTable恢复原始设备调色板。HGC使用固定物理调色板，并对这两种操作都返回错误。GpiCreateLogColorTable接受索引/RGB对、RGB序列，或启用直接RGB。GpiQueryLogColorTable返回应用程序设置的颜色，而GpiQueryRGBColor和GpiQueryNearestColor返回可用的设备颜色。使用索引枚举时，逻辑表中的间隙被省略。映射使用无抖动的最近颜色。

GpiCreateLogColorTable（99）通过选择符为 0x40C5 的 GREENTRY8 创建逻辑表。序号 100–101 将其安装到可编程调色板中并恢复设备调色板。GpiQueryLogColorTable（103）和 GpiQueryRealColors（104）将请求传递给选择符为 0x40C4 和 0x40C8 的 GREENTRY7。在 LCOLOPT_INDEX 模式下，计数以 LONG 值指定，每个索引/RGB 对两个。不带索引的逻辑查询在间隙处返回 −1，带索引的查询跳过缺失的条目。

原生 GpiQueryColorData（102）、GpiQueryNearestColor（105）、GpiQueryColorIndex（106）和 GpiQueryRGBColor（107）通过选择符 0x40C3 和 0x40C9–0x40CB 调用 GREENTRY5。GpiQueryColorData 最多返回三个值，从表格式开始。其他三个函数返回索引或 RGB，并在出错时使用 −1。

区域、路径和区域的填充以及带图案的 BitBlt 操作在设备坐标中使用共享图案。图案原点从世界坐标变换而来。设备提供实心填充、八种密度、阴影线、棋盘半色调和空图案。逻辑光栅字体的字形可以被选为图块。GpiSetBitmapId 从与字体共享的空间 1–254 中为位图分配标识符。当选择映射时，GpiSetPatternSet 将其用作图块，而不管符号编号如何。在选择了位图的 EGA 上下文中，图案在设备坐标中重复图块 8×8。内置图案使用构建 4.99 的 EGA 掩码。光栅字形或位图对齐到图块的左下角。源之外的像素使用背景混合模式，源在图块之外的部分被裁剪。GpiImage 从当前位置自上而下输出一位图像，分别应用前景和背景混合模式。行填充到字节。GpiQueryBitmapParameters 返回所选映射的光栅格式。GpiSetBitmapDimension 和 GpiQueryBitmapDimension 以十分之一毫米为单位存储映射的物理尺寸。创建时，两个值均为零。一位映射在区域颜色之间选择，而彩色映射提供自己的颜色。对于图形、标记和光栅文本的背景像素，可使用保留、替换、OR 和 XOR 模式。

文本和标记可以选择不同的逻辑字体。`GpiSetMarkerSet` 接受已创建字体的标识符，或 0 表示标准集。`GpiSavePS` 保存此选择。当当前或保存的集引用某字体时，该字体无法通过 `GpiDeleteSetId` 删除。GpiMarker 和 GpiPolyMarker 将符号居中于指定点，并将当前位置留在最后一个标记处。DCPU 驱动程序使用内置的 7×7 集或所选光栅字体的字形。单元格大小以世界单位 16.16 指定。内置符号与特定 OS/2 驱动程序的精确对应关系尚未验证。

PS 存储当前位置、颜色、混合模式、线型、裁剪区域和矩阵。支持 Pel、折线、三次贝塞尔曲线、[椭圆弧和连接](gpi/src/arc.rs) 以及带图案填充的矩形框。对于部分弧，GPI 从当前位置到弧的起点画一条线，并将位置移动到终点。完整弧将当前位置保留在椭圆中心。装饰线使用 LINETYPE OS/2 类型。虚线图案在折线或弧的下一段上继续。有八个级别可用于保存状态。正标识符选择已保存的级别；负标识符指定弹出深度。

原生 GpiResetPS 导出（序号 11）接受呈现空间、其段存储和重置标志。GRES_ATTRS 关闭打开的段和绘图括号，将属性和位置重置为初始值，并移除视图限制和路径裁剪。GRES_SEGMENTS 还删除段、释放裁剪区域并恢复回放参数。GRES_ALL 还删除本地字体和位图标识符并重置逻辑颜色表。构建 4.99 的原始 PMGPI 也接受这些标志的组合（值 1–7）。图像和设备关联被保留。

GpiSavePS（12）调用 GREENTRY3（0x4207），GpiRestorePS（13）调用 GREENTRY4（0x4208）。保存返回栈级别，恢复接受一个级别或要弹出的负状态数。原生栈保存八个状态，并保存对区域和裁剪路径的引用。导出接受 SegmentStore，以便在段打开时检查绘图模式。在路径或区域内恢复需要来自同一打开括号的状态。

原生序号 26–27、44、46–49 和 57–58 在用户空间中与应用程序的段存储一起工作。它们更改绘图和编辑模式、打开和关闭段、删除标识符，并写入受元素计数限制的名称样本。打开时标识符为零会创建未命名段。关闭会重置当前视图矩阵。对于反向范围，删除和枚举只考虑第一个标识符。原生打开括号检查使用 GPI 状态。

GpiDrawChain、GpiDrawFrom 和 GpiDrawSegment（19–21）通过共享光栅核心再现链、其范围或单个段。如果缺少最后一个标识符，GpiDrawFrom 继续到链的末尾。GpiSetStopDraw 和 GpiQueryStopDraw（22–23）访问共享的绘图中断标志。GpiRemoveDynamics 和 GpiDrawDynamics（24–25）从表面移除并重绘所选范围的动态段。所有再现调用都与应用程序的 SegmentStore 一起工作。

原生序号 59–66 编辑 SegmentStore 中的元素。指针受头部和最后一个元素限制，对任何 32 位标签的搜索从下一个元素开始。在标签之间删除会保留两个标签，并将指针留在第一个上。指针在头部时删除单个元素会成功，并保持段内容不变。删除范围时，反向边界被交换，如构建 4.99 中那样。

GpiQueryElementType、GpiQueryElement 和 GpiElement（67–69）读取元数据、带偏移复制元素字节并写入 GOCA 命令组。原生 GpiElement 接受带有 PCLONG 坐标的 `GraphicsElement`。GpiQueryElementType 返回命令长度、用户类型和组的描述，或单个受支持元素的命令代码。描述被截断到缓冲区大小，同时保留终止零。

GpiSetInitialSegmentAttrs、GpiQueryInitialSegmentAttrs、GpiSetSegmentAttrs 和 GpiQuerySegmentAttrs（51–54）一次更改和读取一个属性。创建段时复制初始值。将段从非链状态移入链会将其追加到末尾。GpiSetSegmentPriority 和 GpiQuerySegmentPriority（55–56）更改绘制顺序，并在参考标识符为零时返回相邻段或链边缘。

GpiSetSegmentTransformMatrix 和 GpiQuerySegmentTransformMatrix（78–79）写入和读取零到九个 MATRIXLF 字段。写入时，缺失字段取自单位矩阵。GpiCallSegmentMatrix（82）使用实例变换再现段。被调用段从世界系统的点（0,0）开始，返回时调用者的模型矩阵和笔位置被恢复。描边阶段和连接状态重新开始。GpiDrawSegment 从当前笔位置开始，并将其留在最后一段的末尾。在记录模式下，命令保存段标识符和实例矩阵。循环引用在记录前被拒绝。在再现期间，标识符在当前存储中解析。

原生导出 GpiQueryDevice（序号 255）返回与 PS 关联的打开设备的 HDC。此 HDC 可以传递给 DevQueryCaps。具有非零尺寸的正常 PS 可以用 GPIA_NOASSOC 创建。在此状态下，GpiQueryDevice 返回零。原生 GpiAssociate（序号 14）绑定来自任何槽的空闲 HDC，或在 HDC 为零时释放它。DevCloseDC 拒绝忙碌的 HDC。GpiDestroyPS 将光栅上下文返回到原始 HDC 槽。更改关联会重置属性并关闭打开的括号和段。重新关联后，保存的段可用。原生导出 GpiQueryPS（序号 9）以当前单位返回页面大小和活动存储格式。原生导出 GpiSetPS（序号 263）单独接受 SegmentStore，并通过 GREENTRY6（序号 16，选择符 0x4084）更改页面几何，然后执行 GRES_ALL。存储格式被保留。构建 4.99 中的参数顺序是上下文、参数、宽度、高度、零和选择符。对于 Hercules，物理单位从屏幕尺寸（以毫米为单位）计算。不支持校准的表面使用 PU_PELS 和 PU_ARBITRARY。在版本 4.99 中，GpiQueryPS 将控制权转移给选择符为 0x4083 的 GREENTRY4，并在响应中清除 GPIA_ASSOC 位。

GpiSetCharMode 和 GpiQueryCharMode 使用 CHARBUNDLE 结构的 usPrecision 字段（CBB_MODE）。GpiSetCharAngle 通过 CBB_ANGLE 设置基线向量。在 CM_MODE1 中，光栅行是水平的。在 CM_MODE2 中，字符位置遵循基线，包括显式指定的增量，并且光栅字形保持其方向。GpiQueryTextBox 在应用角度之前返回相对坐标。GpiSetCharShear 和 GpiQueryCharShear 通过 ptlShear 字段（CBB_SHEAR）存储和读取剪切向量。值（0,0）恢复（0,1）。GpiSetCharBox 和 GpiQueryCharBox 使用 sizfxCell 字段（CBB_BOX）中的两个有符号大小 16.16。在 CM_MODE2 中具有水平书写方向时，宽度设置等宽字体的步长。对于比例字体，步长按 xEmInc 度量缩放。小数步长累积直到坐标被舍入，并且 CHS_VECTOR 直接设置增量。应用程序指定的零宽度使字形原点重合。CM_MODE3 保留在呈现空间中。在此模式下测量或输出光栅文本时，在位置和像素改变之前返回错误。CM_DEFAULT 和未知模式编号恢复 CM_MODE1。

GpiSetCharDirection 接受从 CHDIRN_DEFAULT 到 CHDIRN_BOTTOMTOP 的五个值。GpiQueryCharDirection 返回设置的值。方向存储在 PS 属性中，并在通过命令 0x3A 和 0x7A 输出段和读取 MET 时传递。创建 PS 后，查询返回 CHDIRN_DEFAULT。在这种情况下，GpiQueryAttrs 设置默认值位，并将有效的 CHDIRN_LEFTRIGHT 写入 CHARBUNDLE。输出轮廓文本时，垂直步长取自按字符框高度缩放的 FOCA 行高。字形保留 GpiSetCharAngle 方向。对于从右到左和从上到下的书写，字形绘制在相应步长的末尾，如果缓冲区能容纳，GpiQueryCharStringPosAt 返回步长的起点和终点。使用 CHS_VECTOR 时，轮廓输出按水平 em 缩放间隔，并沿基线移动笔。垂直位置查询和垂直光栅文本输出使用正常行步长。在 DM_RETAIN 模式下打开段时查询返回错误。选择符为 0x4218 的 GREENTRY7 设置 PRIM_CHAR 原语的 CHARBUNDLE 字段，选择符为 0x4217 的 GREENTRY6 读取它们。对于文本，CBB_DIRECTION、CBB_SET、CBB_COLOR、CBB_BACK_COLOR、CBB_MIX_MODE 和 CBB_BACK_MIX_MODE 可用。CHARBUNDLE 中的颜色和混合模式应用于字形。通用的 GpiSetColor、GpiSetBackColor、GpiSetMix 和 GpiSetBackMix 也为文本设置相应的属性。

GpiQueryDefCharBox（序号 169）通过 GREENTRY6（0x40D1）获取单元格尺寸，通过 GREENTRY7（0x4096）变换其角点，并根据参考 1.1 以世界坐标返回标准字符单元格的大小。原生配置文件使用 9×14 像素的 Hercules 光栅单元格，并通过 CAPS_GRAPHICS_CHAR_WIDTH 和 CAPS_GRAPHICS_CHAR_HEIGHT 发布其尺寸。如原始 PMGPI 中那样，包含矩形的两个角点被变换。在构建 4.99 中，内部变换调用接收空间 5 和 4（设备和页面）。原生 API 还考虑从页面到世界坐标的变换。

在构建4.99的PMGPI中，DevQueryCaps（序数6，0003:11E0）以选择器0x40D1调用PMGRE的序数16。本机导出DevQueryCaps接受HDC，并通过GREENTRY6传递打开设备的特性。打开时指定的OD_MEMORY尺寸在选定位图之前可用，并在其更改时保留。宽度和高度以像素为单位给出，调色板容量和首选位图深度与设备对应。以字符单元表示的大小是图形区域中完整Hercules单元9×14的数量。对于Gpi::new_hercules，尺寸240×140 mm取自与GDI共享的OEM驱动程序配置文件。对于任意表面，物理分辨率未知。不支持的索引会使整个查询返回错误。

对于 IBM 4201，原生 HDC 返回构建 4.99 的 36 个特征，索引为 1–36。第一个参数报告打开的 HDC 的类型，即 `OD_DIRECT` 或 `OD_INFO`。这些特征包括 792×960 像素的栅格和每米 2835×4724 像素的分辨率。空查询和超出表边界的查询返回 0 并保留缓冲区。`OD_INFO` 允许在不向端口输出的情况下查询特征。

GpiCreateRegion 返回原生区域句柄。当前的所有者检查使用呈现空间标识符。GpiSetRegion 替换几何形状，同时保留句柄。GpiDestroyRegion 检查所有者并使句柄失效。

[区域](gpi/src/region.rs) 使用与 GDI 共享的矩形几何。GPI 按四个方向分批枚举它们。图形字段以页面单位指定，视图限制以模型坐标指定。底部和左侧边界包含在两个区域中。区域和裁剪路径以设备坐标选中；边界属于路径。每个新路径与前一个路径相交。矩形可见性和可见区域边界以世界坐标查询。[矩阵](gpi/src/transform.rs) 接受九个 MATRIXLF 字段，系数为 16.16，并带有一个整数平移。[段](gpi/src/segments.rs) 支持移动、直线、点、颜色和标签的记录与再现。GpiElement 再现受支持的 GOCA 命令，并将它们存储为带有用户类型和描述的单个可编辑元素。元素字节可通过 GpiQueryElement 分批获取。原生接口在其存储期间借用不可变命令和描述。对于单独的 Move、Line 和 Label 图元，也可以进行字节读取。每个新段都会收到初始属性的副本。可见段可以按名称再现，在链中启用段会将其置于绘制队列末尾。段矩阵在再现期间应用。直接调用 GpiCallSegmentMatrix 会临时更改段的一个实例的模型变换。嵌套调用参与再现，并考虑 ATTR_PROP_VISIBLE。GpiGetData 和 GpiPutData 在 GOCA 中保存和恢复嵌套调用。导入时，被调用的段必须存在于同一存储中。动态段使用 XOR。GpiDrawSegment、GpiDrawChain 和 GpiDrawFrom 在进入普通静态段时恢复原始属性。FASTCHAIN 继承状态。单次调用对链外的段应用相同规则。隐藏的静态段在禁用像素输出的情况下执行更改属性和笔位置的命令。

GpiPointArc（136）以选择符 0x4002 调用 GREENTRY4。弧从当前位置开始，经过一个中间点，并在第二个传入点结束。形状由 ARCPARAMS 确定。GpiPointArc 在输出和相关性中包含曲线弧的结束像素。对于共线点，段包含结束像素。如果中间点位于起点和终点之间，则绘制单个段。在反转时，绘制两个段，并对两者（包括共享顶点）应用混合。三个重合点产生单个像素。对于立即执行的 GpiSetArcParams，行列式为零会在 PS 更改之前产生错误。在 DM_RETAIN 中，参数保存为 GOCA 命令，其在段再现期间执行会以错误结束。在 DM_DRAWANDRETAIN 中，行列式为零的调用会在记录命令之前以错误结束。这些场景已针对 OS/2 4.99 验证。

MET 和段解码器再现 GOCA 命令 Set Arc Parameters（0x22）、Arc at Current Position（0x86）和 Arc at Given Position（0xC6）。GpiPutData 将它们保存在打开的段中，GpiGetData 将坐标和参数转换为请求的格式。原生 GpiPointArc 和 GpiSetArcParams 接受段存储作为第三个参数。有了它，它们使用打开段模式来绘制和记录命令 0x86 和 0x22。没有存储时，调用直接转到 GREENTRY4。

解码器从当前（0x87）或给定（0xC7）中心再现完整的 GOCA 椭圆。在短格式中，比例记录为 8.8，在 PC Long 中记录为 16.16。读取段时，短比例被精确展开，反向转换要求在 8.8 中可表示。

原生 GpiFullArc（137）接受可选的段存储。记录时，轮廓、填充和带轮廓填充各占一个元素。导出时，填充表示为 GOCA 命令 Begin Area（0x68）和 End Area（0x60）之间的完整椭圆。

原生 GpiBox（131）接受可选的段存储。绘制模式、对角和两个圆角轴保存在单个 GCBOX 元素（0x80）中，该元素使笔位置保持不变。读取 GBOX（0xC0）时，位置设置为第一个角。

原生 GpiMarker（199）和 GpiPolyMarker（200）接受可选的段存储。记录时，一系列标记占用一个元素，并使用应用程序提供的缓冲区。在 GOCA 中，此元素导出为一个或多个 Marker at Given Position 命令（0xC2）。零个点的序列成功完成，并使当前位置保持不变。

来自当前（0xA3）和指定位置（0xE3）的 GOCA 部分弧命令首先绘制一条到弧起点的段。绘制后，笔停留在弧的终点。在格式转换期间，缩放的处理方式与完整椭圆相同，而起始角和扫掠角保持为 32 位值 16.16。

原生 GpiPartialArc（138）接受可选的段存储以及扫掠角之后的缓冲区。记录时，一次调用占用一个段元素。360° 或更大的扫掠存储为多个 0xA3 命令，在象限边界处有连接点。一个这样的命令需要 22 字节。

GpiPolyFillet（139）以选择符 0x400A 调用 GREENTRY5。记录到段时，它接受与 GpiPolyLine 相同的附加参数，并将整个链存储为一个元素。MET 和段解码器接受 GOCA 0x85 和 0xC5。拆分长链时，第一条命令的最后一个点被计算为相邻圆角的公共端点，以保持形状。GpiPolyFilletSharp（140）以选择符 0x400B 调用 GREENTRY6，接受控制点和终点对，以及每对一个系数 16.16。记录到段时，它接受附加存储以及系数数组之后的缓冲区。GOCA 命令 0xA4 和 0xE4 先包含所有点，然后包含所有 32 位系数。两个函数都从当前位置开始，并在最后一个点结束。

GpiPolyFillet 在格式 16.16 中将每个圆角构建为权重为 46341 的四分之一椭圆。对于端点（0、0）和（16、0）以及控制点（8、10000），OS/2 4.99 中的上界为 4142。对于权重为 1.0 的 GpiPolyFilletSharp，该值为 5000。两个函数都包含最后一个像素。连续的圆角和线段共享一个公共顶点一次。GpiMove 即使在相同位置也会开始新的链。这些规则已通过 EGA 上的 XOR 测试确认。

输出到选中的位图时，光栅化器将圆锥曲线划分为八分圆，并对每一步应用 EGA 线相位。FOCA 轮廓使用相同的计算。对于权重 0、路径捕获和 MET 记录，使用线段近似。如果控制点在设备上的跨度超过 4096 像素，也使用该近似。EGA 控制掩码在普通圆角和若干加权圆角（包括虚线）上匹配。对于权重 3，一条非对称曲线中有四个像素发散。

启用 DCTL_BOUNDARY 时，圆锥曲线光栅化器将其未裁剪边界矩形的角从设备坐标转换为模型坐标。在 OS/2 4.99 测试中，变换 x′ = x/2 + 4，y′ = y + x/2 给出边界（4，0，12，9）作为模型矩阵，以及（0，−8，16，9）作为默认视图矩阵。在两种情况下，设备上的绘制完全相同。启用边界收集的退化视图矩阵会在输出之前引发错误。

启用 DCTL_CORRELATE 时，这些导出在 DM_DRAW 和 DM_DRAWANDRETAIN 模式下命中孔径时返回 GPI_HITS。DM_RETAIN 记录命令并返回 GPI_OK。对于端点为（0，0）和（16，0）且控制点为（8，8）的曲线，普通圆角的上界为 3，对于权重为 1.0 的 GpiPolyFilletSharp，上界为 4。

GpiPtVisible（132）和 GpiRectVisible（133）将请求传递给 GREENTRY4，选择符为 0x4071 和 0x4072。坐标在世界空间中传递，结果考虑变换和当前裁剪。对于点，返回 1（不可见）或 2（可见）。对于矩形，返回 1（不可见）、2（部分可见）或 3（完全可见）。两个请求在出错时都返回 0。

[位块传送](gpi/src/bitmap.rs) 支持 256 种 ROP3 操作、AND/OR 压缩、采样、拉伸和重叠复制。从单色源复制到彩色目标时，位选择目标颜色。在反向位块传送中，源背景色选择目标背景色。如果矩形超出源栅格，DCPU 用零替代缺失的像素。对于传输栅格行，可使用每像素 1、4、8 和 24 位的格式，对齐为 4 字节。[路径和区域](gpi/src/path.rs) 累积线性图形，并按奇偶或非零环绕规则填充它们。[光栅文本](gpi/src/font.rs) 使用 FOCA 度量和字形位列。支持来自 DLL 的固定和比例光栅字体。对于水平光栅文本，可使用行大小、字符宽度、字形位置、CHS_VECTOR 符号间隔、裁剪和背景矩形。文本接受页面字节 437、500（EBCDIC）、850、860、863 和 865。new_with_code_page 构造函数接受进程代码页；普通构造函数使用 850。逻辑字体的非零 usCodePage 为其固定页面。GpiQueryTextBox 的五个点相对于字符串开头指定。GpiQueryFontMetrics 返回 208 字节 OS/2 1.1 结构的请求前缀。直接读取 NE 模块时，lMatch 值等于 DLL 内的资源编号。在 PS 目录中，每个物理字体都有自己的 lMatch，包括来自不同模块但编号相同的资源。GpiQueryFontFileDescriptions 直接从 NE 资源读取家族和字体名称，包括轮廓字体。GpiQueryKerningPairs 表包含代码对和来自字体资源的有符号调整。

[逻辑字体](gpi/src/logical_font.rs) 使用标识符 1–254。应用程序传递打开的 FOCA 资源目录，通过 GpiQueryFonts 枚举物理字体，并按 lMatch 或 FATTRS 属性选择它们。零标识符选择目录中的第一个字体。在近似匹配中，实现优先选择指定的字体，然后是匹配的属性和不低于请求大小的尺寸。相等候选之间的精确选择顺序由目录决定。GpiSavePS 保存选中的标识符。在原生 API 中，传递 None 而不是显式字体会使用当前 PS 选择。

[元文件](gpi/src/metafile.rs) 支持移动、绝对和相对段、线型、符号和标记位置的记录与回放。GpiComment（序数 283）在段中存储从 0 到 255 字节，包括零字节。原生接口在段存储注释期间借用缓冲区。Recorder::comment 将相同的 GOCA 顺序记录到元文件中。GpiQueryElement 允许分部分读取注释图形命令。回放期间跳过注释。读取会从相邻数据字段组合图形命令的各个部分。记录文件与原始 Presentation Manager 的兼容性需要单独验证。

`GpiImage` 使用 GOCA 命令 0x91、每行的 0x92 和 0x93 记录单色图像。尺寸以最高有效字节在前存储。回放期间，解码器还接受由命令 0xD1 给出的起始位置，并在输出前检查行数和长度。[MET 示例](gpi/tests/fixtures/os2-499-gpiimage.met) 由 OS/2 4.99 记录，包含两幅宽度分别为 12 和 2040 像素的图片。

轮廓字体使用字符框尺寸和沿各轴的 em 度量。在旋转之前，每个轴的缩放比例被截断为格式 16.16。倾斜沿字符单元的水平轴移动轮廓，并使用其缩放比例。在旋转过程中，该贡献与水平轴一起旋转。该规则已在矩形 Courier 和 Helvetica 单元上验证，包括同时使用倾斜和旋转的情况。GpiQueryWidthTable 首先将框宽与水平 em 度量的比率截断为 16.16，然后舍入每个字形在世界坐标中的宽度。框的角度和高度不影响该表。对于输出，资源中的线条和圆角变成具有圆角顶点的轮廓。字形按奇偶规则填充，使用包含行区间和水平边。对于原始 OS/2 4.99 上的 Courier，行大小和笔推进量在两种缩放比例下进行了验证。水平 Courier A 掩码在 EGA 上对 8、12、16、24 和 32 像素的框匹配。Courier 和 Helvetica 的所有 50 控制掩码，包括旋转和倾斜，在 EGA 上与原始 OS/2 4.99 匹配。GpiSetPatternSet 在立即执行时拒绝轮廓字体。在 DM_RETAIN 模式下，集合选择被记录，错误在段回放期间发生，如同在 OS/2 4.99 中一样。在立即输出时，FOCA 曲线的控制点首先在设备坐标中舍入。圆锥曲线在其切线穿过八分圆边界的点处被分割。每一段沿主导轴经过一个像素，第二轴上像素的选择由步长中点处圆锥曲线方程的符号决定。在顶部顶点处，填充将两条下边缘投影之间的区间增加半行。在浅边缘的上升接合处，填充使用相同的投影，排除其极端像素。在恰好半像素处的交点，选择位于略低于该行的边缘一侧的像素。对于正斜率，这是较小的 X，对于负斜率，是较大的 X。当精确构造浅边缘时，填充还考虑下一行与向内缩进一个像素的交点。如果在圆锥曲线最后一行的水平尾部之后，轮廓继续上升，则尾部的外部像素被排除在填充之外。在 EGA 上，Courier S 掩码对 8、12、16、20、24、28 和 32 像素的框匹配，Courier O 对 12 像素的框以及 45° 和 90° 的角度匹配。如果精化后的轮廓超出工作容量，库在输出像素之前以普通精度重复构造。大小为 8、12、16、20、24、28 和 32 像素的 Courier O 掩码在 EGA 上与 OS/2 4.99 匹配。一些其他字形仍然显示出差异。

进一步移植的队列包括剩余的元文件命令、完整的段处理以及 Dev 驱动程序函数。帧验证使用原生 DCPU-32 应用程序。为了与特定构建驱动程序 4.99 比较光栅化，需要来自 OS/2 的参考帧。

动态 GpiSetDrawControl 像 Rust API 一样将 SegmentStore 作为单独参数接收，以便检查打开的段。GpiSetDrawControl 和 GpiQueryDrawControl 支持 DCTL_DISPLAY（2）。在构建 4.99 中，PMGPI 通过 GREENTRY3（0x4205）读取位 0，并通过 GREENTRY5（0x4206）更改它。当输出被禁用时，笔位置继续变化，并且 GpiErase 保持其效果。DCTL_ERASE（1）允许在 GpiDrawChain、GpiDrawFrom 和 GpiDrawSegment 之前清除，包括在 DCTL_DISPLAY 被禁用时。清除使用当前的 GpiErase 边界。

DCTL_DYNAMIC（4）默认被禁用。当启用时，GpiDrawChain、GpiDrawFrom 和 GpiDrawSegment 在普通绘制之前移除可见的动态，并在结果之上输出整个动态链。GpiDrawSegment 使用普通属性绘制指定的段本身。被调用的段继承其父级的动态模式。对于微 PS，DCTL_DISPLAY、DCTL_BOUNDARY 和 DCTL_CORRELATE 可用。查询 DCTL_ERASE 或 DCTL_DYNAMIC 返回 −1，尝试更改它们返回 0。

GpiEndProl（203）和 GpiNoop1（204）在段记录模式下将命令 `3E 00` 和 `00` 存储为单独的元素。在读取段数据和转换坐标格式时，命令被保留。在原生配置文件中，它们的回放既不绘制也不更改属性。单独序言模式的处理仍未确定。

GpiSegmentCharacteristics（205）将 1 到 255 字节的参数复制到应用程序提供的打开段缓冲区中。命令 `04` 包含有效载荷长度、标识符的低字节和参数。对于 255 个参数，长度字段为零，如同在编码器 4.99 中一样。原生读取器将此组合视为长度为 258 字节的记录。此类记录与原始播放器的读取兼容性尚未确认。

GpiCreatePSCompat（8）支持在普通 PS 中使用负段名。GpiOpenCompatSegment（45）和 GpiOpenSegment（44）使用共同的名称检查，并在同一个 SegmentStore 中打开记录。负名称可以传递给 GpiGetData、GpiQuerySegmentLength、GpiDrawSegment、GpiDrawFrom 和 GpiDeleteSegment。OS/2 中额外的序数 45 参数指定初始分配大小。原生 SegmentStore 预先分配槽位，因此此参数不会改变其容量。

GpiDeleteSegments（48）和 GpiQuerySegmentNames（49）将边界作为无符号 32 位名称进行比较。反向范围仅选择第一个名称。在兼容的 PS 中，允许零作为命名段的范围边界。GpiQuerySegmentNames 在 SegmentStore 之前接受 PS，并在缓冲区容量内按升序返回名称。GpiMoveData（76）在兼容的 PS 中接受负的源和目标名称。偏移量和部分传输的结果遵循与正名称相同的规则。内部字节编辑模式的完全兼容性仍未确定。

GpiSetSegmentAttrs、GpiQuerySegmentAttrs、GpiSetSegmentPriority 和 GpiQuerySegmentPriority（53–56）与兼容 PS 的 SegmentStore 中已存在的负名称一起工作。优先级设置链中的顺序，与名称的数字顺序无关。优先级查询中的零锚点表示根据所选方向的链末端。

在屏幕设备上的 OS/2 4.99 中，GpiErase 和 DCTL_ERASE 即使在部分清除时也会重置有关先前绘制的动态段的信息。GpiRemoveDynamics 将 XOR 图像的幸存部分留在屏幕上。下一次 GpiDrawDynamics 在当前输出边界内再次执行 XOR。原生配置文件使用相同的规则。

每次显式调用 GpiDrawDynamics 都会对所选范围重复 XOR。在连续两次调用后，即使原始像素颜色已恢复，该段仍被标记为已绘制。然后 GpiRemoveDynamics 再次执行 XOR 并清除标记。此序列已在内存上下文中的 EGA 上与 OS/2 4.99 进行了验证。

在 XOR 之前，普通动态段返回原始属性，而 FASTCHAIN 继承状态，包括来自前一段的更改。隐藏的动态段更改属性而不输出像素。GpiRemoveDynamics 在移除时考虑可见性。隐藏段如果后来变为可见，则仍被标记为重复 XOR。在移除时，FASTCHAIN 采用当前模型矩阵，因此绘制和移除之间的传输会改变重复 XOR 的位置。进入普通段也会为后续段重置模型矩阵。显式调用 GpiDrawDynamics 和 GpiRemoveDynamics 在成功完成后返回原始属性。在通过 DCTL_DYNAMIC 自动更新期间，链回放的规则适用。这些场景已在带有 EGA 的 OS/2 4.99 上验证。

GpiCreateBitmap（序数 206 PMGPI）使用选择器 0x4210 调用 GREENTRY7。DLL 导出将位图写入结构槽 `CreateBitmap`，成功时返回 1，错误时返回 0。原生 API 在应用程序提供的缓冲区中创建深度为 1、4、8 或 24 位的单平面位图。使用 CBM_INIT 时，它自下而上复制行，对齐到四字节，并复制 RGB 表。没有初始数据的变体用零填充像素。生成的位图可以传递给 GpiWCBitBlt 或通过 GpiSetBitmapId 注册。

GpiDeleteBitmap（序数 207 PMGPI）将位图句柄传递给带有选择器 0x0211 的 GREENTRY3。原生操作清除传递的 `Option<Bitmap>`。在重复删除时，Rust API 返回 INVALID_HANDLE，DLL 导出返回 0。当呈现空间使用对位图的引用时，Rust 排除通过此句柄删除。

在可加载 DLL 中，GpiSetBitmapDimension 和 GpiQueryBitmapDimension（209–210）将 SIZEL 传递给带有选择器 0x0215 和 0x0214 的 GREENTRY4。尺寸以十分之一毫米为单位指定。GpiQueryBitmapParameters（212、0x0213）用实际像素尺寸、平面数和深度填充 12 字节的 BITMAPINFOHEADER。


GpiSetBitmapId（142）通过带有选择器 0x4226 的 GREENTRY5 为位图分配标识符。GpiQueryBitmapHandle（143）使用带有选择器 0x4225 的 GREENTRY4 并返回借用的位图句柄。如果标识符没有位图，则返回零。位图可以通过 GpiSetPatternSet 选择为图案，标识符可以通过 GpiDeleteSetId 释放。

GpiSetBitmap（序数 208 PMGPI）使用带有选择器 0x4212 的 GREENTRY4。通过 `Gpi::new_memory` 创建内存空间。调用 `ps.set_bitmap(&mut handle)` 将选定的位图与应用程序的句柄交换。DLL 导出使用相同的槽用于输入和先前的句柄。传递 `None` 取消选择。来自 GpiCreateBitmap 的可变位图适合绘制。上下文缓冲区为所选位图的每个像素保存一个字节。上下文通过其索引调色板转换颜色，并将更改写入位图的原始格式。未被绘制触及的像素保留其原始值。

GpiSetBitmapBits 和 GpiQueryBitmapBits（213–214）通过 GREENTRY8（序数 18 PMGRE，选择器 0x4031 和 0x4030）处理所选位图的行。导出接受具有显式长度的缓冲区（通过 `BitmapScans`），并返回处理的行数或错误时的 −1。当格式和颜色表匹配时，像素索引被保留，包括重复颜色。读取 24 位位图返回其 BGR 数据以及任何上下文调色板。部分写入保留剩余行和对齐位。

GpiBitBlt（215）和 GpiWCBitBlt（284）将光栅操作传递给 GREENTRY9（序数 19，选择器 0x4026）。GpiBitBlt 在设备坐标中工作，接受两到四个点。要在单个表面内传输，应用程序通过 `BlitSource::WithinTarget` 传递源的快照缓冲区。GpiWCBitBlt 接受四个点，并对两个目标角应用世界坐标变换。客户机验证所选位图内的重叠传输，然后通过 GpiWCBitBlt 将其输出到 Hercules。

GpiImage（201）从当前位置自上而下绘制并保留位置。在 OS/2 中，1.1 PMGPI 为每一行调用 GREENTRY6（0x4029）。原生导出使用相同的选择器传递整个缓冲区 `ImageBits`，并在绘制前检查其长度。

序数 144–149 设置和读取填充集、符号和锚点。在写入时，PMGPI 将 AREABUNDLE 传递给带有选择器 0x4218、基元类型 4 和掩码 0x10、0x20 或 0x40 的 GREENTRY7。原生查询接受 SegmentStore 以检查打开段模式。

GpiSetMarkerSet（193）选择内置集（LCID 0）或通过 GREENTRY7 以选择器 0x4218 选择逻辑字体。GpiQueryMarkerSet（194）返回当前 LCID，并在 DM_RETAIN 模式下对打开的段产生 −1。段通过 GSMS（0x3C）和 GPSMS（0x7C）命令保留集选择。GpiMarker 使用 GpiSetMarkerBox 中的尺寸沿每个轴缩放 FOCA 轮廓。不透明背景在输出轮廓之前填充字体单元格，包括使用 XOR 时。Courier A 和 g 的五个掩码（包括分数大小）以及背景掩码在 EGA 上与 OS/2 4.99 匹配。当旋转 90° 时，边界匹配，八个像素不同。轮廓标记可以从段中重放；尚不支持写入 MET。

GpiCharString 和 GpiCharStringAt（189–190）通过 GREENTRY5（0x4035）使用当前光栅字体绘制。GpiCharStringPos 和 GpiCharStringPosAt（191–192）通过 GREENTRY10（序数 20，选择器 0x4036）传递标志、矩形和间距。At 变体首先通过 GREENTRY4 移动笔。GpiQueryTextBox（166）通过 GREENTRY7（0x4037）最多写入五个相对点。原生查询接收 SegmentStore 以检查打开段模式。

元文件 HDC 记录普通字符串和具有显式定位的字符串。当输出开始时，PS 中注册的所有逻辑字体的 MCF 被放入 MET 环境组。之后，当选择字体时，其 MCF 根据需要添加。如果 PS 标识符被重用于不同的字体，MET 为其分配一个空闲的本地标识符。使用 LC_LOADDISC 回放会在应用程序的字体目录中解析记录的名称和度量。

GpiSetCharSet 和通过 CHARBUNDLE 的字体选择在调用时立即记录命令 0x38 或 0x78。GpiPop 恢复先前的 MET 本地标识符，即使没有后续字符串。当记录恢复时，使用暂停期间选择的字体。

当使用 LC_LOADDISC 回放 MET 时，带有子类型 02 00 的 FE D5 命令从 FATTRS 创建逻辑字体，子类型 03 00 删除本地标识符。这些命令按流顺序执行。LC_NOLOAD 保持应用程序的字体表不变。

在活动记录期间，初始目录被捕获后，GpiCreateLogFont 和 GpiDeleteSetID 会将这些命令记录到流中。已释放的标识符可被另一个字体重用。GpiDeleteSetID 以参数 −1 逐个按顺序记录已注册 ID 的删除，以保留在重放之前加载的后续目录记录。

在带 GRES_ALL 的 GpiResetPS 上，记录器移除已记录的属性保存，恢复原始字符集和笔位置，然后记录本地字体的删除。这为后续 MET 命令释放相同的标识符。

模式、单元大小、角度、倾斜和文本方向记录在 MET 中。AM_PRESERVE 命令按 GpiPop 使用的顺序堆叠先前的值。记录会考虑输出开始前和暂停期间配置的几何。

来自 CHARBUNDLE 的文本颜色、背景颜色以及两种混合模式以 PRIM_CHAR 的命令 0x14 或 0x54 记录。在重放期间，它们仅更改文本属性。对于 AM_PRESERVE，GpiPop 恢复每个属性的先前值，包括共享绘图参数的继承。

GpiQueryFontMetrics 和 GpiQueryKerningPairs（159–160）通过 GREENTRY5（0x4231 和 0x40A0）查询当前字体的度量和字距对。GpiQueryWidthTable（161）使用 GREENTRY6（0x4039）获取当前代码页中的字符宽度。GpiQueryCharStringPos 和 GpiQueryCharStringPosAt（260–261）通过 GREENTRY9（0x4038）计算字符的世界坐标。两个查询都接受 SegmentStore 并保持笔位置不变。

GpiCreateLogFont（154）通过 GREENTRY6（0x422D）传递 58 字节的 FATTRS。GpiDeleteSetId 和 GpiQueryNumberSetIds（155–156）使用 GREENTRY4（0x4222–0x4223）。GpiQuerySetIds 和 GpiQueryFonts（157–158）调用 GREENTRY8（0x4224 和 0x4230）。GpiSetCharSet（171）将 CHARBUNDLE 传递给 GREENTRY7，掩码为 0x10。GpiQueryCharSet（172）检查打开段模式。客户机验证 Courier 选择、拒绝删除所选字体，以及在取消选择后成功删除。

GpiLoadFonts 和 GpiUnloadFonts（152–153）使用 GREENTRY3（0x022E 和 0x022F）。沿 LIBPATH 搜索和读取文件通过 POSIX 和 9P 执行。原生 ABI 为每个呈现空间建立一个私有目录，并使用与呈现空间同生命周期的应用程序缓冲区。卸载在关联的逻辑字体被删除后清除目录槽。对于共享会话目录，使用单独的调用 GpiLoadPublicFonts 和 GpiUnloadPublicFonts。GpiQueryFontFileDescriptions（170）通过 GREENTRY5（0x0236）返回字族和字样对以及剩余条目数，包括轮廓字体的描述。

序数 173–182 设置和读取字符单元大小、角度、倾斜、方向和字符模式。写入通过带选择器 0x4218 和 CHARBUNDLE 掩码 0x40、0x80、0x100、0x200 和 0x20 的 GREENTRY7 进行。查询检查打开段模式。客户机验证垂直 Courier 输出和水平角度的恢复。

GpiSetAttrs 和 GpiQueryAttrs（97–98）接受带显式长度的数据包，并使用 GREENTRY7（0x4218）和 GREENTRY6（0x4217）。原生配置文件支持 CHARBUNDLE 以及 LINEBUNDLE 的宽度、类型、端帽和连接字段。掩码为零的查询返回默认值掩码而不写入缓冲区。

动态的 GpiCreateRegion、GpiEqualRegion、GpiPtInRegion、GpiRectInRegion 和 GpiQueryRegionBox 使用 GREENTRY5。GpiSetRegion 使用 GREENTRY6，GpiDestroyRegion 和 GpiPaintRegion 使用 GREENTRY4。原生创建调用将句柄写入应用程序槽。该句柄属于创建它的呈现空间的设备，并在删除后失效。

GpiCombineRegion（221）和 GpiQueryRegionRects（227）使用带选择器 0x4065 和 0x405E 的 GREENTRY7。在原生 ABI 中，源位置中的 `None` 表示当前目标。CRGN_COPY 模式忽略第二个源。GpiOffsetRegion（223）调用 GREENTRY5（0x405F）并在坐标溢出时保留区域。GpiQueryClipBox（230）调用 GREENTRY4（0x406E）并返回世界坐标中可见区域的边界。

GpiSetClipRegion（228）调用 GREENTRY5（0x4074）并通过 `ClipSelection` 返回先前的句柄。GpiQueryClipRegion（229）调用 GREENTRY3（0x4073）并返回所选句柄的值或 0。取消选择后，正常的区域操作可用。方法 `Gpi::save` 保留对区域的引用。GpiIntersectClipRectangle、GpiExcludeClipRectangle 和 GpiOffsetClipRegion（231–233）使用 GREENTRY4（0x4075、0x4076、0x4070）。矩形以设备坐标指定；偏移以世界坐标指定。如果尚未选择任何区域，原生调用会为结果获取一个回退应用程序句柄。

GpiLoadMetaFile（235）和 GpiSaveMetaFile（238）使用以空字符结尾的字符串传递的 POSIX 名称。文件操作通过 POSIX 和 9P 进行。在原生 ABI 中，应用程序为加载或通过 GpiCopyMetaFile（236）进行独立复制分配缓冲区和空句柄槽。GpiSaveMetaFile 在成功写入后释放句柄。出错时，句柄保留在应用程序中。GpiDeleteMetaFile（239）仅释放内存中的句柄。GpiQueryMetaFileBits 和 GpiSetMetaFileBits（240–241）在元文件内的偏移处传输字节。GpiQueryMetaFileLength（242）返回以字节为单位的长度，对于空槽返回 −1。GpiPlayMetaFile（237）在当前呈现空间中重放支持的命令，返回 Begin Document 三元组中的描述，并支持 SUP_SUPPRESS。该调用要求关闭打开段。在重放期间创建段仍在进行中。

OD_METAFILE 生成器将交换类型 "resource document"、级别 12 以及带代码页 850 的字符集标识符写入 Begin Document。在 OS/2 4.99 上验证期间，由原生 HDC 创建的文件在 EGA 光栅上下文上重放了一条线。在同一上下文中，由 OS/2 自身记录的原始 GpiImage 文件在 GpiPlayMetaFile 内挂起。

RES_RESET 从 Graphics Data Descriptor 获取页面大小和单位。对于物理单位，原生库根据关联设备的度量计算输出区域。设置几何后，执行 GRES_ALL。如果 GDD 不存在，重置使用先前的几何。SUP_SUPPRESS 允许在不绘图的情况下执行重置。原生调用接受可变段存储。

GpiAccessMetaFile（280）对于有效句柄返回 1，对于空槽返回 0。在原生 ABI 中，句柄已在应用程序地址空间中持有元文件缓冲区。可以在记录、加载和复制后检查该句柄。

MTStartReadRequest（274）返回相同的原生描述符并打开一个读取请求。嵌套请求通过 MTEndReadRequest（265）一次关闭一个。当至少有一个请求打开时，GpiSetMetaFileBits 和 GpiDeleteMetaFile 返回错误，而读取和复制仍然可用。GpiSaveMetaFile 可以通过 POSIX 和 9P 写入文件，但如果打开的请求阻止释放源描述符，则返回错误。

FmtConvertGocaPoly（271）在四种格式之间转换单个坐标数组。格式 1 和 2 包含带符号的 16 位 S/370 和 PC 坐标，格式 3 和 4 以相同顺序包含带符号的 32 位坐标。加宽保留符号，收窄保留低 16 位。原生调用接受两个不重叠的缓冲区，并返回紧接已写入字节之后的指针。

FmtOrderTable（267）从 OS/2 1.10（4.99）导出 256 字节的 GOCA 命令描述符表。索引等于命令字节。原生加载器通过 `data_export` 和 `data_export_by_ordinal` 将其作为具有模块生命周期的不可变切片公开。

Recorder::begin_for_ps 将源呈现空间的页面大小、测量单位和视图矩阵写入 GDD。图形命令以 PCLONG 坐标记录。生成的 MET 支持通过 RES_RESET 重新设置页面，并通过 LT_ORIGINALVIEW 重新设置矩阵。

`Recorder::wc_bit_blt` 将源位图的调色板和未压缩行复制到图像对象中，并将其标签写入 D6。在容量错误后，可以继续记录先前的图形对象。原生 `DevOpenDC(OD_METAFILE)` 使用页面几何打开 HDC。如果应用程序在字段 `DeviceOpen::pixels` 中传递了缓冲区，则将其用于 MET 并立即开始记录。没有缓冲区时，记录打开 `GpiOpenMetaFile`（257），它也接受描述。记录存储在 HDC 上下文中，并在 PS 解绑后仍然存在。`DevCloseDC` 完成打开的记录，并将完成的 MET 保存在已关闭 HDC 的槽中。在原生 ABI 中，应用程序通过 `GpiCloseMetaFile`（258）检索此描述符。同一调用可以在 `DevCloseDC` 之前完成记录。移动、线、点、颜色、混合模式、OS/2 线型和 `GpiWCBitBlt` 已连接。记录装饰性和几何宽度、端帽和连接形状。对于装饰性宽度，MET 格式指定精度 8.8。连续段保留虚线相位。完成描述符的文件记录通过 `GpiSaveMetaFile` 执行。HDC 类型 9（`OD_METAFILE_NOQUERY`）在配置文件 1.10（4.99）中被拒绝，如同原始 PMGPI 的 `DevOpenDC` 中一样。

使用 CTAB_DEFAULT 或 CTAB_NOMODIFY 时，GpiPlayMetaFile 使用应用程序的当前颜色表。CTAB_REPLACE 检查绘图命令和第一个 CAT 表，替换呈现空间的逻辑表并在重放后保留它。如果不存在表，则使用默认调色板。CREA_NOREALIZE 禁止随后实现导入的表。SUP_SUPPRESS 跳过替换。

命令 `FE D5 … 01 00` 在 MET 流的当前位置更改逻辑表。HDC 在调用 `GpiCreateLogColorTable` 时以及记录恢复时记录它。如果绑定的 PS 中已配置表，`GpiOpenMetaFile` 将其记录在序言中。在模式 `CTAB_REPLACE` 中，播放器按顺序应用命令，包括绘图操作之间的颜色更改。

LT_ORIGINALVIEW 在绘图前从第一个 GDD 的 Set Current Defaults 0x07 设置视图矩阵。调用后矩阵保留在呈现空间中。如果 0x07 不存在且使用 LT_NOMODIFY，则使用应用程序的矩阵。Set Current Defaults 参数 0x08 确定 GVM Subset 之前的图形命令的坐标格式。SUP_SUPPRESS 跳过设置矩阵。

MTGetDescription（266）从 MET 头读取描述而不重放。应用程序在 16 位字段中传递缓冲区容量。成功时函数返回 1 并将复制的字节数（包括终止零）写入此字段。如果描述三元组不存在，结果是一个单零字节的字符串。

MTGetCodePage（268）从 OS/2 1.10 格式的 Map Coded Font 的第一个字段返回代码页。结果写入应用程序的 32 位字段。如果 MCF 不存在，结果为零。截断的 MCF 返回错误，结果字段保留其先前值。

当图形记录开始时，HDC 添加一个带本地标识符 0 和呈现空间源代码页的 MCF。即使记录期间编码发生变化，MTGetCodePage 也返回此代码页。在使用 LC_LOADDISC 重放期间，后续编码更改命令按流顺序应用。

MTGetLct（269）读取 Color Attribute Table 的第一个字段。使用 LCTID 0 时，元素列表为每个条目提供一个索引/RGB 对，生成器给出直接 RGB 模式。缺少 CAT、空表或不同的 LCTID 给出默认格式。容量以字节传递，返回元素数以 32 位字计数。仅完整对写入缓冲区。

当图形记录开始时，HDC 在 Graphics 对象之前将源逻辑表保存在 CAT 资源中。在记录内更改表并恢复记录会向图形流添加命令。MTGetLct 请求继续返回源表。

MTGetGddInfo（270）从第一个 Graphics Data Descriptor 返回呈现空间的单位和坐标格式设置、框架的右上角，以及（如果存在）24 字节的视图矩阵和默认格式标志 0x0F。如果 GDD 不存在，函数在单独的结果字段中报告数据缺失。框架从 Set Picture Descriptor 参数读取。对于坐标格式，使用 Set Current Defaults 0x08，如果它不存在，则使用 GVM Subset 或 PCLONG 格式。

在 MET 回放期间，类型为 0x0F 的 Set Current Defaults 字段为图形对象设置 DCTL_DISPLAY。16 位值中的掩码 0x4000 禁用栅格输出。当该位被清除时，输出被启用。笔位置在两种情况下都会变化，并且新的 DCTL_DISPLAY 值在回放后生效。此行为已在 OS/2 4.99 中录制并回放的 MET 上验证。

在回放期间，OS/2 4.99 跳过未知 MET 字段、GDD 参数和扩展 GOCA 命令 `FE FF`。相邻的 Graphics Data 字段（EEBB）形成连续流。如果它们之间出现另一个字段，回放仅使用来自第一个字段序列的完整命令。截断的第一个段头会产生错误。对于带有 Picture 参数（F6）的描述符，32 位坐标由 Set Current Defaults 0x08 中的值 5 选择。如果该值缺失或未知，则使用 PCSHORT。早期 DCPU-32 元文件的短头仍可通过 GVM Subset（F7）指定格式。

绘制 MET 时，段头属性 0x70 的第一个字节中的标志 0x80 仅在段内抑制输出。当启用 DCTL_BOUNDARY 时，其命令会改变笔位置并累积边界。下一个段再次使用呈现空间的 DCTL_DISPLAY。第二个属性字节中的标志 0x80 将段标记为链外。播放器跳过头部中指定的其数据量。这些规则已针对 OS/2 4.99 验证。

GpiPlayMetaFile 默认以 DM_DRAW 模式绘制。显式设置 DM_RETAIN 后，命名段被保留，并应用描述符中的输出设置，而笔和像素保持原始状态。DM_DRAWANDRETAIN 也会执行输出。RES_RESET 将模式恢复为 DM_DRAW，PMF_SUPPRESS 跳过导入。保存前会检查名称、命令支持性和缓冲区容量。名称匹配会在输出前和修改存储前导致错误。

如果字段中断 Graphics Data 序列，DM_RETAIN 和 DM_DRAWANDRETAIN 会在完整头部之后保存命名段。段中只包含完整命令。如果没有此类命令，则保存空段。导入在保存前消耗标记 `3E 00`，并将扩展命令 `FE FF` 保存在段字节中，绘制时跳过它。这些规则已通过 GpiGetData 以及在 OS/2 4.99 中删除源 MET 后重绘得到确认。

本机应用程序通过 SegmentStore::provide_metafile_storage 提供缓冲区。段将命令副本存储在此缓冲区中，并在源 MET 关闭后仍可用。缓冲区按顺序消耗。再次调用 provide_metafile_storage 会为后续导入提供空间，先前保存的段继续使用其缓冲区。

通过 HDC 记录 MET 会将页面大小和单位、PCLONG 格式以及视图矩阵保存在 Graphics Data Descriptor 中。对于打开的记录器，这些参数在首次 PS 绑定时获取。如果 HDC 已绑定，则参数在 `GpiOpenMetaFile` 时刻固定。与未绑定 HDC 的最小头部相比，缓冲区必须多容纳 81 字节。

`GpiMTDisassociate`（282）暂停打开 HDC 的记录。`GpiMTAssociate`（281）继续同一图形对象，并记录当前位置、颜色、混合、线参数以及绑定 PS 的模型矩阵。要切换，当前路径必须完成并使用，且保存属性栈必须释放。如果没有足够空间记录状态，记录保持暂停，并且可以保存前面的命令。

通过 HDC 的第一条命令以及恢复后的第一条命令会获得 16 字节的 GOCA 段头 `70 0E`。暂停或关闭 MET 时，会向其写入 32 位命令长度，不包含字段头和位图资源。低字写入偏移 8，高字写入偏移 14，均为大端序。

每个段开始时，会写入输出标志 `DCTL_DISPLAY`（`FE D5 00 06 06 00`）和 PS 代码页（`FE D5 00 06 08 00`）。两条命令均以小端序传递 32 位值。`GpiSetDrawControl` 和 `GpiSetCp` 记录活动记录期间的更改。暂停期间的更改进入下一段的前导部分。播放期间，该标志控制后续命令的输出。`LC_LOADDISC` 应用 MET 中的代码页，`LC_NOLOAD` 使用应用程序的页面。

前导部分还保存图形字段（`FE D5 00 12 0A 00`）和 DefaultView 矩阵（`FE D5 00 1E 09 00`）。记录期间，`GpiSetGraphicsField` 添加字段边界，`GpiSetDefaultViewMatrix` 添加系数和合成模式。`LT_ORIGINALVIEW` 应用两条命令。`LT_NOMODIFY` 使用应用程序的字段和变换。

MTGetFirstGraphicsData（275）打开 Graphics Data 字段的第一行并复制第一部分。MTGetNextGraphicsData（277）从光标位置继续。每次调用复制的数据不超过一个字段的剩余部分，不同类型的第一个字段会结束读取。MTGetNextGraphicsData 中的单独标志区分空部分与行结束。本机光标借用打开的 MET 的字节。

MTGetFirstFont（272）和 MTGetNextFont（276）遍历 OS/2 1.10 格式的 Map Coded Font 记录，直到文档结束。它们返回八字节资源名、本地 ID 和 58 字节的 FATTRS。光标借用打开的 MET。在列表末尾，记录存在标志为零，并保留先前结果。短的 MCF 记录返回错误。

GpiPlayMetaFile 中的 LC_LOADDISC 从 MCF 导入逻辑字体并替换匹配的本地 ID。ID 为 0 且指定代码页的记录会更改播放代码页。物理字体由已加载的 DCPU-32 目录中的保存属性选择。在 LC_NOLOAD 模式下，字体由应用程序确定。

在 `GpiPlayMetaFile` 中，常规链段（包括隐藏段）的头部会恢复源颜色、混合模式、线型、宽度、端帽和连接、标记和图案符号、图案参考点、框、模式、字符角度和倾斜、弧参数以及标签。标记大小以及所选字符、标记和图案集也会重置。已注册字体和位图仍可通过其标识符使用。笔位置返回原点，模型矩阵变为单位矩阵。属性模式和代码页保留。FASTCHAIN 头部继承这些值。对于常规导入段（包括链外段），在单独的 `GpiDrawSegment` 上应用相同的重置。两种场景均已在 OS/2 4.99 上验证。本机请求在 DCPU-32 中接受的枚举中呈现默认值。

路径通过 `GpiBeginPath`、`GpiMove`、`GpiLine`、`GpiPolySpline`、`GpiCloseFigure` 和 `GpiEndPath` 记录。`GpiFillPath` 和 `GpiStrokePath` 与所选操作形成 D7。`GpiModifyPath(MPATH_STROKE)` 使用当前路径标识符（1）记录 D8。播放期间，扩展路径保留此命令生效时的宽度、端帽和连接。GpiSetClipPath 使用标志 4（SCP_AND，奇偶）、6（SCP_AND，非零环绕）或 0（SCP_RESET）记录 B4。选择记录消耗已完成的路径。播放期间，应用程序通过 provide_metafile_clip_storage 将 ClipPath 槽传递给呈现空间。输出前会检查其数量。每次选择借用单独的槽，以便保存的状态可以引用先前的裁剪。播放单段文件后，如果文件不包含 SCP_RESET，则保留裁剪。进入常规链段时，GpiPlayMetaFile 会重置裁剪，包括第一段或隐藏段。FASTCHAIN 继承裁剪，链外段不改变它。在隐藏段中使用 B4 命令选择路径会产生空裁剪。在隐藏段中构建的路径可在下一可见段中选择。命名段在其自己的 GOCA 流中保留路径命令和 B4。GpiDrawSegment 在删除 MET 后重现裁剪，并事先检查空闲槽数量。常规导入段在单独调用 GpiDrawSegment 时会重置裁剪，即使它未包含在链中。FASTCHAIN 继承裁剪。GpiCallSegmentMatrix 在调用链外段时继承调用者的裁剪，无论 FASTCHAIN 如何。

`Metafile::read_bitmap` 按标签读取 OS/2 1.10 对象的未压缩单平面位图。对于 4 位和 8 位图像，它还会加载对象中指定的颜色表。`CTAB_REPLACE` 使用文档的颜色表并跳过位图对象内的调色板。在两种字体加载模式下，`GpiPlayMetaFile` 允许 D6 命令的位图标签并将位图传递给 PMGRE。播放工作缓冲区必须容纳当前图形对象的命令和源位图。本机导出以 OS/2 1.10 格式写入 D6，并读取没有源的先前 DCPU-32 记录。


DCTL_BOUNDARY（3）在裁剪前以模型坐标累积 GpiSetPel 点、GpiLine 线段、GpiPolyLine 折线、GpiPolySpline 三次曲线、GpiFullArc 完整椭圆、GpiPartialArc 部分弧和 GpiBox 矩形的包含边界。对于 GpiPartialArc，会考虑弧内的极值以及从笔到其起点的初始线段。笔位置本身、清除和动态线段不计入。原生 PMGPI 通过 GpiResetBoundaryData（序数 42，带选择器 0x40AE 的 GREENTRY4）重置边界，并通过 GpiQueryBoundaryData（序数 43，带选择器 0x40AF 的 GREENTRY5）返回累积的 RECTL。GpiFillPath 和 GpiEndArea 在输出时添加已保存路径的模型边界。对于路径内的三次曲线，会考虑内部极值。填充边界覆盖所有图形的几何形状，包括开放线段、零长度线和相互抵消的路径。单次笔移动不添加边界。这与 GpiFillPath 和 GpiEndArea 的 4.99 构建一致。GpiCharString 和 GpiCharStringPos（包括 At 形式）的光栅输出会考虑使用活动混合的字形和背景像素。CHS_CLIP 限制字符串输出，CHS_OPAQUE 添加背景矩形的边界。GpiBitBlt 将受影响的矩形从设备坐标转换为模型坐标，而 GpiWCBitBlt 在模型变换后取矩形，不进行旋转。位块传输矩形的上边界和右边界不计入。GpiImage 考虑整个图像矩形，包括透明像素。启用 DCTL_BOUNDARY 时，无法从设备坐标转换回来会在输出前引发 GpiBitBlt 或 GpiImage 错误。这些规则已在具有 EGA 的内存上下文上针对原始 OS/2 4.99 验证：默认视图旋转 90° 时，位块传输到矩形（10、20、30、28）得到的边界为（15、16、22、35），而退化默认视图仅在启用 DCTL_BOUNDARY 时引发错误。GpiStrokePath 和 GpiModifyPath 之后的填充会添加宽线几何轮廓的模型边界，包括端点和连接。GpiModifyPath 的轮廓宽度和样式在路径加宽时固定。计算在裁剪前投影轮廓。对于两个轴边界，应用 floor(坐标 + ¼)。在具有 EGA 和内存上下文的原始 4.99 构建上，宽度为 3、圆端的线（10、20）–（30、20）得到（8、18、31、21），平端得到（10、18、30、21）。该规则也与对角笔画、三种连接形式、负坐标、90° 的视图旋转和 ×2 的缩放测量结果相符。
