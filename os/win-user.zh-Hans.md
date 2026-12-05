[English](win-user.md) · [Русский](win-user.ru.md) · 简体中文 · [日本語](win-user.ja.md)

<a id="user-в-гостевой-ос-dcpu-32"></a>

<a id="user-in-the-dcpu-32-guest-os"></a>

# DCPU-32 客户机操作系统中的 USER

`dcpu32-win-user` 按照 Windows 1.x 模型提供原生窗口类、窗口和消息传递。句柄、消息代码、参数和坐标使用 32 位值。应用程序窗口过程在其进程内被调用。内置桌面拥有背景，顶层窗口及其子窗口放置在其上。

<a id="инвентарь-compudata-oem"></a>

<a id="compudata-oem-inventory"></a>

## CompuData OEM 清单

[USER 表](win-user-exports.tsv) 列出了 431 个 NE 条目，包括 234 个命名条目和 197 个未命名条目，对应 CompuData OEM `USER.EXE`，SHA-256 为 `b25ff609e95380208230e2363f412bd63113d62240d137ed1d21c98569219b40`。编号和地址取自二进制文件。`native` 行指示与 32 位类型契约的有效入口点。`partial` 行描述其余语义。对于 `pending`，给出了下一步工作；对于 `unidentified`，需要确定内部过程的用途。

[到 Microsoft 符号的映射](../docs/win1_0/compudata-user-symbols.tsv) 覆盖 OEM 表中所有 197 个未命名条目。其中 195 个在 Windows SDK 1.01 中找到了对应名称。SDK 列指示零售版 `USER.EXE` 中的地址、其 NE 条目编号（如果存在）以及 `USER.SYM` 中该地址处的所有名称。每行给出了映射依据。它考虑了匹配字节、地址偏移的指令或对同一数据的引用。OEM USER.412 在发行版中地址 `01:264F` 处有对应项，同样没有符号。OEM USER.473 指向行 `CtlFont`，该行在已验证的发行模块中不存在。

已验证的归档 `Microsoft Windows 1.01  SDK.7z` 位于 `docs/win1_0` 中。发行模块从 `Runtime/DISK02.IMG` 中提取，其符号从 `DISK04.IMG:/SYM/USER.SYM` 中提取。模块的 SHA-256 为 `bcdf488987cc4633bd3d246f6327df3239c03bec5bc9ffba478e23ab1f5eb237`，符号文件的为 `6fd8d268838073cc4929b84fbf9c5b7c47158187b344cefa53d6c50b28abbe16`。[SDK 磁盘内容](https://www.pcjs.org/software/pcx86/sdk/windows/1.01/)

USER.432 从 USER 模块自身的资源编号 1 打开一个隐藏对话框。对于 USER.477，在光栅资源编号 1 中从偏移 32 开始，存储两个标题和 20 个列表字符串。初始 XOR 密钥为 `0x4D`，然后前一个编码字节成为密钥。零字节分隔字符串，`0x1A` 终止解密数据。原生对话框由模块通过通用 NE 加载器接受，并使用普通窗口元素和 USER 模态循环。当列表失去焦点时，每秒一次的定时器将最后一个字符串移到开头。OK 和 Cancel 命令以结果 1 结束对话框。USER 输入在更新状态后检查 Esc、Alt、Shift 和 Enter 的高位。即使按键释放后，应用程序循环仍会收到请求。在客户机示例中，它通过 POSIX 和 9P 从 `/windows/USER.EXE` 读取模块。如果在另一个模态对话框内按下组合键，请求将在返回主循环时得到处理。双击时的嵌套打开和模式填充仍在运行。[对话框实现](win-user/src/credits.rs) · [使用原始模块验证](win-user/tests/credits.rs)

USER.358 设置所有者并设置鼠标捕获模式。在模式 1 下，窗口即使没有 `CS_DBLCLKS` 样式也会在客户区接收双击。普通的 `SetCapture` 传递模式 2。USER.404 调用 USER.358 并将第一个事件传递给处理程序。在原始版本中，地址 `01:289C` 处的循环在从处理程序返回后将当前捕获所有者与原始窗口进行比较。所有者变更会结束循环。在范围选择模式下，该过程首先查找鼠标消息（`0200h–0209h`），然后，如果设置了位 0，则查找键盘消息（`0100h–0107h`）。原生 `track_capture` 使用通用 USER 队列。处理程序的系统键盘消息经过 USER.362 规范化。应用程序通过函数传递输入等待和分派，以便窗口代码可以使用自己的图形上下文。在处理程序之后以及从等待返回之后，循环将所有者与记录 `/dev/usercapture` 进行比较。如果捕获已转移到另一个进程，USER 重置本地状态并结束循环。客户机等待处理程序可以将描述符 `/dev/usercapture` 包含在与输入相同的 `poll` 中。描述符在捕获期间、所有者检查之前打开：在检查和睡眠之间所有者变更也会产生 `POLLIN`。在选择模式下，当前 USER 任务的锁也保持打开。357。

USER.416 为合成的 `WM_PAINT` 选择一个窗口。在地址 `01:328E` 处，该过程从窗口获取任务字段，并在 `01:329C` 处检查请求的窗口或其后代。对于第一个匹配的窗口，它形成一条参数为零的消息并停止遍历。原生 USER 在读取队列时检查 PID。在 `fork` 之后，对父窗口已发布窗口的损坏仍由父窗口承担。没有自己会话记录的子控件使用最近注册祖先的归属。原始版本首先检查桌面（`01:324D`）。在 `01:79D9` 处检查下一个窗口，在 `01:7A03` 处遍历其后代，然后移动到下一个兄弟窗口。原生队列在树内遵循此顺序：两个兄弟窗口中，先检查前面的那个。本地 `EnumWindows` 和 `WM_PAINT` 从通用遍历中取顶层窗口。在 CompuData OEM 中，`EnumWindows` 在地址 `01:7957` 处以零标志调用它，以不下降到后代。会话 `enum_session_windows` 从 9P 读取堆叠顺序；进程间平铺布局仍待确定。对于平铺，过程 `01:7980` 以 14 字节的步长遍历列数组，并将每列的 +12 字段传递给窗口链遍历。原生 USER 对 USER.388 和 USER.416 使用通用布局顺序：列从左到右，行从上到下。最大化的平铺根据其正常矩形保持位置。通知另一个队列仍待确定。如果任务不匹配，原始版本在其队列中偏移 `38h` 处设置字节。如果 `0Eh` 处的等待字非零，该过程清除它并调用 `KERNEL.31 POSTEVENT`（移动 `01:59ED`）。[为重绘选择窗口](win-user/src/paint.rs)

USER.392 向弹出窗口发送 `WM_SHOWWINDOW`，并附上可见性变化的原因。进入全屏模式时，原因 2 和 4 还会触发对图块的遍历。地址 `01:1307` 和 `01:130A` 处的移动表指向 USER.373 回调。它跳过传入的窗口，在图块被全屏窗口覆盖时，用代码 4 向其余窗口发送 `WM_SIZE`，重新显示时则使用代码 3。原版通过客户区矩形对应边的差值计算宽高。原生 USER 将这两个值经由 `Message.client_point` 传递，并保留 32 位。窗口过程返回后仍会继续遍历。[处理模式切换](win-user/src/iconic.rs)

当活动任务改变时，内部过程 USER.407 使用 USER.415 回调（段 1 中的 `2E9C–2EB7`）调用 `EnumWindows`。对于新任务的窗口，它发送 `WM_ACTIVATEAPP(1, предыдущая задача)`，对于其他窗口——`WM_ACTIVATEAPP(0, новая задача)`。原生 `notify_app_activation` 从图形会话中的注册获取窗口所有者，并保留进程标识符的所有 32 位。进程间激活变化时的自动窗口遍历仍在运行。

在段 1 中，地址 `0BDC–0CEA` 处存放数据。对于此块中导出的 20 个地址，[oem_data::export](win-user/src/oem_data.rs) 接受 32 位序号并返回带有原始 NUL 终止符的字节。导出 450 默认对 `GetProfileString` 包含空字符串。窗口过程表从 `01:5C8F` 处单独开始。导出 472 包含相对于类列表起始（461）的五个单字节偏移，449 包含相对于系统颜色名称列表（451）的十个偏移。

CompuData OEM 中的 `USER_FARFRAME`（USER.300，`01:7F3F`）和 `GDI_FARFRAME`（GDI.147，`01:457C`）使用相同的指令序列，但栈清理字段的地址不同。在原生 `user_farframe` 中，描述符的低字节设置本地 32 位字的数量，高字节设置参数字的数量。处理程序接收两个切片，成功调用后，已处理的前缀从输入切片中移除。USER 和 GDI 在进程内使用通用实现。[USER 导出](win-user/src/lib.rs) · [帧实现](gdi/src/call_frame.rs)

在最小化期间释放最后一个平铺时，USER.330 填充工作区暴露的背景。在 CompuData OEM 中，该过程获取屏幕 DC，保存可见区域，将其与工作矩形相交，调用 USER.380，并使用 COLOR_BACKGROUND 画刷和 PATCOPY 操作执行 PatBlt。之后它恢复可见区域并释放 DC。原生 [erase_tiled_background](win-user/src/paint.rs) 使用现有的 USER 可见性规则和 GDI 设备画刷。对于不同进程的窗口，与原始重叠链的像素精确对应仍待确定。

USER.380 在地址 `01:3976` 处读取与 AnyPopup 相同的字段。如果该字段为零或遍历立即到达指定窗口，则保留 DC 可见性。在其他情况下，该过程构建屏幕区域，减去直到指定窗口的可见弹出窗口矩形，并通过 GDI SelectVisRgn 选择结果。目标窗口为零时，遍历继续到列表末尾。因此，当弹出窗口处于活动状态时，对于 USER.330，新区域替换先前设置的工作区裁剪。在原生 USER 中，此序列针对单个进程的窗口实现。

处理 `WM_NCHITTEST` 时，过程 USER.351 将鼠标坐标与当前客户区进行比较。底边框和右边框不包括在内。在底边框上，水平条在右边缘左侧产生 `HTHSCROLL`，从边缘开始产生 `HTGROWBOX`，即使窗口没有 `WS_SIZEBOX` 也是如此。如果没有水平条，则在底部条带中返回 `HTNOWHERE`。在客户区高度处，窗口右边缘的点在有垂直条时产生 `HTVSCROLL`，没有时产生 `HTCLIENT`。[USER 中的坐标处理](win-user/src/windows.rs)

当布局变化时，USER.388 在列中搜索前一个窗口。地址 `0C:10DF` 处的调用按编号选择列记录，然后将此记录和窗口传递给 `01:1351`。该过程从 +12 字段取第一行，并通过 +0 字段移动到下一行。对于顶层窗口，结果为空。如果指定窗口不存在，该过程返回列的底部窗口。原生 [previous_tiled_window](win-user/src/tiling.rs) 遍历 USER 在调整大小时使用的同一布局的行。

STATIC 窗口过程对普通标题直接调用 USER.476，并将同一过程传给 GrayString 以处理禁用标题或图标。原始实现有两个分支。对于文本，它调用 DrawText，计数为 −1、标志为 `0x150 | выравнивание`，并返回 1。对于图标，它在点 (0, 0) 处调用 DrawIcon 并返回 0。这个零告诉 GrayString 以计数 −1 传输图标而不使用灰色掩码。在 32 位 USER 中，两个分支均可通过 [draw_static_output](win-user/src/static_control.rs) 使用。在 STATIC 中通过 GrayString 填充禁用标题的完整路径仍在运行。

USER.353 通过光栅掩码传输画刷。当标志非零时，GDI BitBlt 接收操作 `0x00B8074A`，并用画刷颜色在源的黑位上绘制。当标志为零时，操作 `0x00E20746` 在白位上绘制。其他目标像素保持不变。原生 [blit_brush_mask](win-user/src/gray_string.rs) 接受带有选定光栅的源 DC 以及该光栅中的偏移。GrayString 以黑色极性调用它。传输后，恢复选定的目标画刷，文本和背景颜色保持黑色和白色。

渲染按钮标签时，USER.354 将最多 128 字节传递给 GDI `TextOut`，而 USER.355 通过 `GetTextExtent` 测量相同的前缀。长度是显式指定的，因此嵌入的 NUL 被计为字符串字节。该限制适用于这两个 USER 入口点。应用程序可以直接将更长的字符串传递给 GDI。[USER 适配器](win-user/src/text_layout.rs)

菜单使用 USER.368 查找第一个制表符或 Backspace 字节。该过程也在 NUL 处停止并返回字节偏移。OEM 中地址 `02:04DB` 处的标题处理程序分别输出字符串的各个部分。原生 USER 对普通和灰色菜单绘制以及显示图标名称时使用相同的文本调用。在弹出菜单中，USER.364 测量标题直到制表符，并将外部行间距加到字体高度上。对于位图项，取图像尺寸。列内的键盘快捷键从同一垂直线开始。在最宽标题之后，留下数字 0 的宽度（USER.367 数据）。在获取屏幕 DC 之前，菜单窗口的几何形状仍以 8 像素的网格计算。[菜单绘制](win-user/src/menu_bar.rs)

使用双字节键盘配置文件时，`EDIT` 通过 USER.51 从字符串开头确定字符边界。如果最后一个字节是配对的第一个字节，则在文本后单击会将插入符放在它之前。在原始实现中，USER.488 仅根据前缀值将索引增加二，而 USER.489 使用相同的检查将单元格宽度加到右偏移上。[插入符处理](win-user/src/edit.rs)

<a id="окно-преобразования-ввода"></a>

<a id="input-conversion-window"></a>

## 输入转换窗口

进入全屏模式时，如果输入转换窗口可见或全屏窗口类具有 `CS_KEYCVTWINDOW` 样式，USER 会在底部保留所请求的输入转换窗口高度。此条件由 OEM 在地址 `0C:0815` 处检查。全屏窗口保留外部屏幕边框。原生计算为平铺工作区留下至少一个像素的高度。工作区请求考虑了在全屏模式期间显示、隐藏和更改输入转换窗口的请求高度。已放置窗口的立即重新布局仍在运行。

`CreateConvertWindow`（USER.170）创建已注册类的隐藏弹出窗口，带有边框和系统菜单。它占据全屏宽度并锚定到底部边框。窗口过程在 `WM_NCCREATE` 和 `WM_CREATE` 期间在 `window_creation` 中接收 32 位参数。完成的窗口使用 9P 会话中的标准注册。`ShowConvertWindow`（USER.171）仅更改当前输入转换窗口的可见性。4 命令显示窗口而不激活。`SetConvertWindowHeight`（USER.172）在创建前存储高度，并通过标准窗口操作移动现有窗口。

在 CompuData OEM 中，输入 `06:0000`、`06:0057` 和 `06:0085` 分别导致 `CreateWindow`、`ShowWindow` 和 `MoveWindow`。CDMAGDA 的初始高度为零。USER 在创建此类窗口时保留空边框，因此显示它不会拦截鼠标。移动时，USER 将大小限制为最小 CDMAGDA 78 × 17 像素，保留根据请求高度计算的坐标。变体 `set_convert_window_height_on_display` 使用 GDI 设施保留可见的干净像素，并更新已发出的 DC。移动可见窗口后，它绘制其边框，然后从前到后遍历与先前边框相交的顶层边框。客户区和子区由标准队列处理。窗口与整个会话任务的绑定以及布局期间条带的保留仍在运行。[USER 实现](win-user/src/windows.rs)

当高度随屏幕 DC 变化时，USER 在窗口的先前边框和新边框中标记损坏。子窗口区域受其父窗口的客户区限制。当与先前边框相交时，子窗口接收延迟的边框重绘和背景擦除，即使交集位于客户区内部。在 OEM 中，标志 0x08 和 0x04 由地址 `01:0076` 处的遍历设置。边框标志在 `01:196A` 中读取，擦除标志在 `01:1A1D` 中读取。

USER.172 在每次调用时重新计算客户区。隐藏窗口在客户区起点变化时接收 `WM_MOVE`，然后在每次调用时接收 `WM_SIZE`。可见窗口经过重绘而不经过这两条消息，包括再次设置相同高度时。隐藏分支通过 `01:3F14` 以值 1 进入 `01:3F25`，可见分支将 0 传递给 `01:161A`。

在本地菜单或拖动期间，USER 将受影响的相邻边框的重绘推迟到其正常绘制周期。输入转换窗口的边框立即绘制。OEM 在强制传递 `01:0028` 中绕过类样式检查，并通过 USER.357 与调用 `KERNEL.33 LOCKCURRENTTASK` 一起设置的标志推迟边框。在同步遍历中，相邻窗口对 `WM_NCPAINT` 的非零响应导致 `WM_ERASEBKGND` 使用损坏区域的 DC。擦除为后续的 `WM_PAINT` 保留区域。输入转换窗口本身的边框绘制时不立即擦除，如同 OEM 调用 `01:0088` 和 `01:17A6` 使用它们自己的标志。该模式的进程间操作仍在运行。

<a id="включение-и-отключение-oem-слоя"></a>

<a id="enabling-and-disabling-the-oem-layer"></a>

## 启用和禁用 OEM 层

USER.3 和 USER.4 与屏幕生命周期相连。禁用会导致 GDI `Death`，并通过 `/dev/hgcctl` 将 Hercules 切换到文本模式。启用时对同一 DC 调用 `Resurrection`，恢复图形模式并将桌面标记为需要重绘。客户机适配器通过 POSIX 和 9P 执行命令。成功禁用后，USER 将光标可见性计数器减一；启用时则加一。所选光标形状和位置保持不变。原生计数器在驱动程序确认后更改，因此切换失败会保留可见性。当 OEM 层被禁用时，单调时间继续更新。USER 定时器和插入符闪烁保留剩余时间。适配器在模式切换边界传输时钟计数。当 OEM 层关闭时，USER 在转换为窗口消息之前拒绝新的硬件键盘和鼠标事件。POSIX 适配器在此模式下消费控制台输入，并在恢复图形之前调用 `tcflush(TCIFLUSH)`，以丢弃终端和 UART 中剩余的字节。已发布的消息和软件指针定位保持正常语义。USER.434（`0A:00E8`）从 `EnableOEMLayer` 调用。它清除 256 字节的 USER 表并调用 `KEYBOARD.2`。`KEYBUS.DRV` 通过 `01:0280` 轮询 BIOS 标志。此驱动程序恢复 Shift、Ctrl 和 Alt 按键以及 Caps Lock、Num Lock 和 Scroll Lock 状态。客户机适配器用 `O_RDWR` 打开 `/dev/hgcctl`。该服务切换 Hercules 并在单个读请求中捕获键盘快照。成功恢复后，USER 应用快照而不排队按键。该服务在板级事件和文本模式下更新快照。应用程序对 `/dev/userkbd` 的写入仅影响消息路由。OEM 服务和共享硬件队列的完整初始化仍在运行。[USER 实现](win-user/src/display_dc.rs)

<a id="порты-связи"></a>

<a id="communication-ports"></a>

## 通信端口

`CommPorts` 存储打开的 COM 和 LPT 端口的状态。打开时，应用程序将设备名与驱动关联。驱动接收初始 DCB 和请求的队列大小。客户机适配器 `PosixCommDevice::open_port` 以非阻塞模式打开指定的命名空间路径。对于 LPT，它请求写访问。`/dev/lpt1` 在 9P 中使用独占打开并将字节传输到 Hercules 打印机。`CloseComm` 释放文件描述符，之后另一个客户端可以打开端口。在客户机测试中，USER 写入 9P 上的文件，关闭端口，重新打开并读取写入的字节。单个 UART 的绑定和串行端口的进程间所有权仍在进行中。[USER 实现](win-user/src/comm.rs) · [POSIX 适配器](programs/src/user_files/comm.rs)

`UngetCommChar` 为每个串行端口存储一个字节。`ReadComm` 首先原样输出它，包括值 0 和 255。对于来自 OEM 驱动的字节，它使用有符号结果：零终止读取，负值返回已传输的字节数并带负号。在第一个字节之前出错时，结果为零。

当选择子的低字节为 1 时，`FlushComm` 清除输入队列，其他情况下清除输出队列。通过 `UngetCommChar` 返回的字节被保留。在终端上，适配器执行 `tcflush`；对于 LPT，USER 返回当前驱动程序错误。功能 `EscapeCommFunction` 的命令 `SETXOFF` 和 `SETXON` 通过 `tcflow` 暂停和恢复本地终端输出。物理 RTS/DTR 线和打印机复位需要设备支持。

`SetCommState` 支持从 50 到 19200 波特的整个 OEM 范围。`tcgetattr` 和 DCB 返回请求的值。对于 UART，驱动像 COREDRV 一样向下舍入除数 `115200 / baud`。寄存器存储此除数和帧格式。

`GetCommError` 检索驱动状态并计入未读字节 `UngetCommChar`。对于 `/dev/tty`，POSIX 服务在单个响应中返回接收的输入字节数、待处理输出量和软件流控制状态。`ReadComm` 输出保存的字节 `UngetCommChar`，即使 UART FIFO 溢出。确认错误后恢复读取驱动队列。UART FIFO 溢出时，第一次调用 `GetCommError` 返回 `CE_OVERRUN`，UART 帧错误时返回 `CE_FRAME`。如果 DCB 中启用了奇偶校验检查，奇偶校验错误被标记为 `CE_RXPARITY`。该调用返回所有累积位并重置它们，同时保留队列。`FlushComm`、BREAK 操作以及通过 `EscapeCommFunction` 的停止和恢复命令返回累积错误并将其留给下一次 `GetCommError`。

`SetCommBreak` 向驱动发送为 COM1 和 COM2 设置 BREAK 的命令。`ClearCommBreak` 仅在 COM1 上清除 BREAK。在 COM2 上清除时以及在 LPT 上执行两种操作时，OEM 返回累积错误，将其保留给下一次读取。POSIX 适配器通过终端描述符更改客户机 UART BREAK 电平。板卡只有一条控制台线。建模帧持续时间以及独立的 COM1 和 COM2 线仍在进行中。

`EscapeCommFunction` 的命令 3–6 独立地设置和清除控制台 UART 上的 RTS 和 DTR。POSIX 服务通过打开的终端描述符检查访问。在正常传输之前，USER 使用 DCB 中的超时检查 CTS、DSR 和 DCD。零禁用检查，`u32::MAX` 设置无限等待。在此版本中，OEM 不会在错误字中记录因超时导致的传输拒绝。对于有限超时，即使线路在等待期间恢复，OEM 也会保留当前写入的拒绝。下一次写入会重新检查电平。启用输入流控制时，DCB 可以选择 DTR、RTS 或两条线路。客户机终端在达到上限阈值时降低它们，并在读取到下限后升高它们。阈值根据打开时请求的队列大小以及 XonLim 和 XoffLim 字段计算。使用软件流控制时，相同的阈值决定 XOFF 和 XON 的发送。在 USER 模式下，当 XOFF 字符与 XON 匹配时首先检查 XOFF。如果 DCB 标志不要求丢弃 NUL，则零字节可以是控制字符。在规范模式下，终端保留接受未完成行分隔符的能力。POSIX 服务保留对打开的终端描述的设置的所有权，直到最后一个引用关闭。重复的描述符保留所有权。竞争的打开描述在尝试配置线路控制时收到 `EBUSY`。USER 在单个请求中传递 `termios` 参数和线路控制，因此拒绝会保留当前终端设置。

`GetCommEventMask` 通过 POSIX 终端描述符读取控制台 UART 累积的 CTS、DSR、RI 和 DCD 转换。对于 RI，考虑下降沿。来自板卡的传入 BREAK 设置 `EV_BREAK` 并且不在输入队列中放置字节。`EV_RXCHAR` 记录 UART 接收。`EV_RXFLAG` 标记终端接收的字节与 DCB 中 `EventChar` 的匹配。两个事件在通过 `ReadComm` 读取数据后均可用。控制台 UART 同步传输正常输出。通过 USER 完成的写入设置 `EV_TXEMPTY`。如果在输出停止时发送了优先字节，则在输出恢复后设置事件。`SetCommEventMask` 在替换之前用先前的掩码处理累积的转换。事件字在这些调用时更新。中断时的异步更新仍在进行中。


<a id="запуск"></a>

<a id="running"></a>

## 运行

构建[客户机工具链](README.zh-Hans.md)并安装 SDL3 后，运行：

```sh
make -C os user-window
```

要打开原始隐藏对话框，请传递来自 CompuData OEM 磁盘 2 的文件路径，并在 Hercules 窗口中按 **Esc + Alt + Shift + Enter**。构建将模块副本放入单独的客户机归档中。该参数也适用于 `user-window-check` 目标，以便通过模拟键盘进行测试。

```sh
make -C os user-window USER_OEM_EXE="$PWD/target/windows-1.01-compudata/disks/Disk02/USER.EXE"
```

琥珀色 Hercules 窗口显示两个面板、一个子窗口、一个 Input 标签、一个输入行和一个 Check 复选框。在启动终端中，`d` 从 NE 资源打开无模式 Setup 对话框，`m` 启动其模态变体。Tab 将焦点移到 OK，空格激活按钮，Enter 确认对话框，Esc 取消。`e` 键将焦点移到输入行，Esc 将其返回活动面板，`b` 切换复选框，`t` 切换独立插入符。`p` 键打开前面板菜单，Esc 关闭下拉菜单，`c` 通过加速键关闭前面板。`s` 键打开底部面板的系统菜单，`x` 选择打开菜单的最后一项，`q` 终止示例。不带 SDL 的测试通过 UART 发送按键并检查相应的帧。

```sh
make -C os user-window-check
make -C os user-system-menu-check
cargo test --manifest-path os/Cargo.toml -p dcpu32-win-user
```

`user-system-menu-check` 目标将单独的场景加载到 Hercules 客户机中。一个进程通过 POSIX 和 9P 发布位图项，第二个进程读取它并在渲染后检查大小和像素。

<a id="один-сценарий"></a>

<a id="single-scenario"></a>

## 单一场景

1. [user-demo](programs/src/bin/user-demo.rs) 注册窗口类，创建两个面板和一个子窗口，选择活动面板并设置焦点。
2. 等待消息会调用应用程序输入端口，该端口读取 POSIX 文件描述符 `0`。字符 `c` 变为 `WM_CHAR` 并交给焦点窗口。`TranslateAccelerator` 将 `WM_COMMAND` 投递给窗口过程，窗口过程同步发送 `WM_CLOSE`。[消息与输入](win-user/src/messages.rs)
3. 标准窗口过程销毁窗口，移除焦点和捕获，并删除该窗口的消息和定时器。更改窗口顺序后，USER 将桌面和窗口标记为需要重绘。[生命周期](win-user/src/windows.rs)
4. `WM_PAINT` 在普通消息队列为空时出现。USER 将更新区域与窗口的可见部分求交，同时考虑其父窗口、子窗口和重叠的相邻窗口。应用程序通过 GDI 在客户区坐标中绘制。GDI 在绘制前后保存和恢复 DC 状态。[重绘](win-user/src/paint.rs)
5. 应用程序将帧写入共享的 Sysmem 缓冲区，并通过 9P 发送显示命令。驱动程序在合成后切换 Hercules 页面。[GDI 与图形配置](gdi.zh-Hans.md)

底部窗口标题和加速键表通过[客户机文件适配器](programs/src/user_files.rs)从单个 NE 文件加载。适配器将文件内容从 POSIX 和 9P 传输到[共享 NE 解析器](ne-resources/src/lib.rs)。同一解析器为 GDI 定位字体资源。[USER.LoadString](win-user/src/resources.rs) 解码带单字节长度的 ANSI 字符串，并将其写入应用程序缓冲区，末尾带终止空字符。

[`LoadBitmap`](win-user/src/bitmap_resource.rs) 通过相同的 NE 解析器按名称或编号搜索 `RT_BITMAP`。如果应用程序模块中缺少该资源，搜索会在传入的显示驱动程序模块中继续。原生描述符使用由 `delete_packed_bitmap` 返回的应用程序缓冲区。对于带缩放标志的资源，Hercules 配置文件应用来自驱动程序 `CDMAGDA.DRV` 的资源 `OEMBIN` 编号 1 和 `COLORONCOLOR` 的 2×2 除数。来自 CompuData OEM 图像的 65 位图已验证，包括可缩放的 Calendar 资源。在第一帧中，演示在左下角从 POSIX 文件输出此类资源。

[`LoadIcon`、`DrawIcon` 和 `IconSize`](win-user/src/icons.rs) 对 `RT_ICON` 使用相同的搜索顺序。Hercules 通过 AND 在 2×2 块中压缩标记资源的两个掩码。GDI 将图标绘制为 `(фон AND маска) XOR изображение`，并进行裁剪和保留 DC 颜色。结果已针对 45 个 CompuData OEM 资源逐像素验证，包括 15 个可缩放资源。本机 USER 最多存储 16 个图标。对于从 POSIX 文件加载的图标和光标，当设备、inode、NE 条目和解码图像匹配时，重新加载会复用描述符。对于没有标识符的内置模块，保留按解码数据比较。`set_class_icon` 为类的最小化窗口分配图标，使其适应现有区域。模块卸载时释放描述符以及可移动资源的语义仍保留在清单中。

[`LoadCursor`、`SetCursor`、`ShowCursor`、`ClipCursor` 和 `SetCursorPos`](win-user/src/cursors.rs) 使用软件指针。`RT_CURSOR` 使用两个掩码的共享解析并存储热点。Hercules 保留资源大小和掩码。已针对 54 个 CompuData OEM 资源验证热点和像素。零或正的 `ShowCursor` 计数器允许显示所选形状。在原始实现中，显示分支调用未命名导出 347（递增计数器），隐藏分支调用导出 341（递减）。两个 DCPU-32 入口点更改同一个 32 位计数器。没有鼠标时，初始值为 −1。`ClipCursor` 在 `/dev/userpointer` 中设置会话范围区域，并立即将当前坐标约束到 `GetCursorPos`。在 OEM 中，这一对存储在 `55AA/55AC` 中。新消息标记的坐标保留在 `55AE/55B0` 对中，直到下一次硬件输入或 `SetCursorPos`。`SetCursorPos` 应用当前约束并排队移动，即使再次设置相同坐标。该服务通过与 SDL3 鼠标事件相同的队列投递 `WM_MOUSEMOVE`。Hercules 适配器将约束后的坐标传递给监视器，监视器可以在其活动窗口内移动主机指针。演示在发布帧时叠加指针。`v` 键切换显示，`w` 在客户机中移动指针。

导出 406（`01:3434`）在所选描述符更改时记住所选形状和回退形状。`SetCursor` 将当前系统形状作为回退传递给它。如果所选资源不可用，USER 绘制回退形状，并在下一次更改时返回原始选择的描述符。空选择隐藏指针。如果两个形状都不可用，DCPU-32 在该帧中跳过指针。原始 USER 会重试锁定回退资源。


`set_class_cursor` 和 `GCW_HCURSOR` 访问共享的窗口类字段。处理鼠标时，USER 在客户区中选择其形状。没有形状的类保留当前光标，因此窗口过程可以通过 `SetCursor` 选择它。捕获期间，自动选择暂停。对于桌面、菜单和其他非客户区，可以通过 `set_default_cursor` 设置驱动程序光标。

[USER 加速键](win-user/src/accelerators.rs) 按名称或编号读取类型为 9 的资源。在 CompuData OEM 中，一个条目占五个字节，标志的高位标记最后一个条目。`TranslateAccelerator` 区分字符事件和虚拟键，考虑 Shift 和 Ctrl，并检查应用程序菜单。演示传递通过 `/dev/userinput` 投递的消息中的修饰键快照。匹配按表顺序执行，直到遇到禁用的匹配或窗口销毁。USER 同步发送 `WM_COMMAND`，其中 `wParam` 为原始命令编号，`lParam` 的高字为加速键标志。如果位 `0x02` 被清除，USER 在包含该命令的顶行菜单项上设置 `MF_HILITE`，并在调用后清除它。变体 `translate_accelerator_on_display` 通过应用程序提供的函数在调用前后绘制并发布帧。演示通过 POSIX 将帧写入 9P 上的 Hercules 设备。如果处理程序移除了窗口或其菜单，暴露区域通过正常重绘更新。

[USER 菜单](win-user/src/menus.rs) 从类型为 4 的资源加载，并存储在应用程序进程中。支持文本命令、分隔符、嵌套菜单，以及按位置或命令编号对项进行操作。绑定的菜单在窗口销毁时释放。通过 `SetMenu` 分离的树可以再次使用。在投递与菜单关联的命令之前，USER 发送 `WM_INITMENU` 和 `WM_INITMENUPOPUP`，然后重新读取项状态。如果窗口过程使该项保持禁用，则该键被视为已处理，命令不会到达窗口。

在 CompuData OEM 中，`LoadMenu` 读取字符串直到零字节，并在调用 `05:00EE` 中的 `ChangeMenu` 之前用掩码 `0x7B` 清除位 `0x04`。空项成为带有前一个 ID 的分隔符，接收 `MF_DISABLED`，保留 `MF_GRAYED`，并清除检查和中断标志。对于空子菜单，`GetSubMenu` 返回零。原生加载器在解析后释放其树。对于带有图像的项目，应用程序可以通过 `ChangeMenu` 传递现成的 GDI 对象。

`ChangeMenu` 接受 `MenuItemKind::BitmapCommand` 和 `MenuItemKind::BitmapPopup`。`MenuBitmap::new` 读取 GDI 对象的尺寸。高位图会增加窗口菜单栏和下拉菜单中的行高。在两个菜单中，图像顶部像素与项的上边框重合，包括通过灰文本掩码绘制时。在下拉菜单中，位图项的高度等于 GDI 中图像的高度，即使位图只有两个像素高。CDMAGDA 在图像每侧保留 16 个像素。位图命令和具有相同图像的位图子菜单看起来相同。USER 将复选标记资源 32760 加载到地址 `04:042A` 处表的第八个条目中。来自 GDI GetObject 的大小进入 `DS:041E`，USER 在布局和绘制时从中获取宽度。在 OEM 中，地址 `02:0278` 处的指令将此坐标传递给 GDI BitBlt。位图项的 `GetMenuString` 返回零并保留缓冲区内容。图像仍归应用程序所有。如果位图已选入另一个 DC，USER 跳过它并继续绘制菜单。位图释放后，下一次重绘会再次绘制图像。

当标识符匹配时，USER 从菜单末尾开始搜索命令，递归进入子菜单。对于高亮和加速键，OEM 过程 `03:0531` 将找到的命令的所有者与面板的直接项进行比较。如果匹配位于深两个子菜单处，加速键传递 `WM_COMMAND`，而不高亮，也不执行 `WM_INITMENU` 或 `WM_INITMENUPOPUP`。绘制时，只有状态 `MF_GRAYED` 使用灰色掩码。组合 `MF_GRAYED | MF_DISABLED` 保留禁用项的正常绘制。

变体 `hilite_menu_item_on_display` 接受屏幕 DC，并同步反转面板中项或打开的弹出菜单行的可见部分。使用相同状态的重复调用保留像素。面板边框和列分隔符保持在反转之外。如果指针移动时该项已高亮，USER 在更新软件高亮时考虑这一点。没有屏幕 DC 的应用程序可以通过 `hilite_menu_item` 更改状态，并在重绘时获得结果。[高亮处理](win-user/src/menus.rs)

在插入、替换和删除时，如果位置超出范围，`ChangeMenu` 搜索具有该 ID 的命令。搜索覆盖子菜单。`Append` 和在位置 `u32::MAX` 插入会将项添加到末尾。如果搜索未命中，调用返回错误，同时保持列表不变。替换命令或子菜单会保留高亮。通过 `ChangeMenu` 添加的分隔符接收状态 `MF_DISABLED`，并清除传入的断点标志和先前的高亮。

打开的菜单在下拉列表更改时保留窗口、指针捕获和当前布局。插入会继承被移位项的单元格，如果单元格重合，鼠标选择第一项。添加到末尾的项在下次打开时获得选择区域。当活动子菜单被删除时，USER 在释放菜单树之前释放捕获并关闭窗口。

处于状态 `MF_GRAYED` 的项通过公共 `GrayString` 绘制。单色棋盘掩码沿文本或位图的形状传递颜色 `COLOR_MENUTEXT`，并保留背景。然后高亮反转该单元格。应用程序可以通过 `Gdi::replace_mono_workspace` 提供工作缓冲区。演示为一个单色 Hercules 帧分配缓冲区，并在项之间复用。如果缓冲区或 GDI 对象不可用，USER 直接绘制项，并将棋盘掩码叠加到单元格上。

如果菜单栏项缺少宽度，则将其换行到下一行。行高由最高的项决定。在通过 OEM `SetMenu` 或 `DrawMenuBar` 测量之前，文本宽度按 8 像素的单元格计算。OEM 调用使用 GDI 字体测量到第一个制表符之前的文本，并加上菜单复选标记的宽度。保存的尺寸用于行换行、绘制和指针处理。在 OEM 模式下，文本高度由带外部前导的 GDI 度量设置，位图项的高度由图像设置，分隔符高度占 16 像素，宽度为零。最后一行之后，添加来自 CDMAGDA 资源的一个像素。如果在处理弹出菜单打开时有 GDI 字体可用，USER 在 `WM_INITMENUPOPUP` 之后测量各项。列宽由标签和快捷键的最大宽度决定，窗口高度由最高列加上 CDMAGDA 底部边距决定。保存的尺寸用于绘制和项选择。没有 GDI 字体时，应用固定单元格布局。OEM 布局 `MENUCOMPUTE`（USER.356）使第一行中的第一项过宽。如果弹出菜单的第一项需要显式换行，则在左侧保留复选标记加分隔符的宽度。对于空的测量行，只保留底部边距。项边界用于绘制、鼠标选择和下拉菜单放置。总高度设置客户区的起点和子窗口的坐标。编辑附加菜单后，先前的高度和保存的单元格在 `DrawMenuBar`、`SetMenu` 或帧内可用大小变化之前仍然适用。插入继承被移位项的单元格，替换保留旧单元格，删除移动剩余项的单元格。添加到末尾的项在下次布局时获得选择区域。USER 在编辑期间以及应用布局时再次检查子窗口的未来坐标。

`DrawMenuBar` 通过 `WM_NCCALCSIZE` 应用布局，将可见客户机像素传输到传入的桌面表面，并发送 `WM_NCPAINT`。然后它发送 `WM_MOVE` 和 `WM_SIZE`，并附带更新后的 32 位坐标和客户机尺寸。对于传输，USER 在考虑位移的情况下求新旧客户机区域可见性的交集，排除先前的损坏和已绘制的插入符。没有可靠来源的区域留待重绘。`SetMenu` 立即应用布局并向可见窗口投递一对通知。变体 `set_menu_on_display` 传输干净的可见客户机像素，并通过与 `DrawMenuBar` 共享的路径同步绘制框架。不带 DC 的调用在正常绘制周期中更新框架。`set_menu_oem` 和 `draw_menu_bar_oem` 返回 `BOOL` 并拒绝子窗口。对于隐藏或最小化的窗口，`set_menu_oem` 立即更改菜单绑定，并将框架重新计算推迟到显示或还原时。在此状态下调用 `draw_menu_bar_oem` 会成功完成，同时保留延迟的布局。对于可见窗口，USER 重置子树中空闲 DC 的绑定，并在应用布局后更新活动 DC。如果框架无法绘制，OEM 调用保留 `TRUE` 的结果，并将框架排队等待重绘。

样式 `CS_HREDRAW` 在其宽度变化时将整个客户机区域留待重绘。`CS_VREDRAW` 在高度变化时做同样的事。这些标志可以在注册时通过 `register_class_with_style` 传入，或通过 `SetClassWord(GCW_STYLE)` 更改。这些值由该类的所有窗口共享。

`move_window_on_display` 使用传入的桌面 DC 执行 `MoveWindow`。它在考虑 `CS_HREDRAW`、`CS_VREDRAW` 以及 `WM_NCCALCSIZE` 期间添加的损坏的情况下传输客户机的可见部分。对于子窗口，源边界和新边界从父窗口的客户机坐标转换而来。父窗口的暴露部分排队等待重绘。不带 DC 的 `move_window` 更新几何形状并将区域标记为正常绘制。

带桌面 DC 的事件循环将消息传递给 `dispatch_message_on_display`。在正常窗口的交互式移动或调整大小期间，该过程在鼠标按钮释放或按下 Enter 时使用该 DC。在确认之前，轮廓保持为初步状态。Escape 和捕获丢失会取消该操作。

窗口可以通过 `WindowProcOnDisplay` 注册 `set_window_procedure_on_display`。通过 `set_window_procedure` 替换常规过程会移除该注册。当随 DC 一起传递时，处理程序可以自行处理该命令，或将其同步委托给 `def_window_proc_on_display`。委托会在 `SC_ZOOM`、最小化和打开图标期间保留可用的干净像素。弹出菜单命令接收发起事件的 DC。

当下拉菜单或系统菜单打开时，USER 将其窗口排队等待绘制。关闭后，它将原菜单区域添加到客户机损坏中，并标记相交的框架。累积的损坏被保留。来自菜单的命令可以传输其外部的干净像素。

当图标条中的行数变化时，USER 设置调整大小标志。`take_icon_band_resize()` 返回并清除它。如果图标条已增长并返回到先前的高度，第一次读取仍返回 `true`。在同一行内移动图标会保留先前的标志值。

`paint_icon_area_row` 实现图标区域第一行的绘制（USER.378）。调用代码传入区域窗口、行高和画刷。在 OEM 中，高度取决于驱动程序的垂直分隔线（`64 / делитель + 2`）。USER 通过窗口 DC 在考虑重叠的情况下填充图标条，并在绘制后释放 DC。当显示、最小化、还原或消息分派获取 DC 并更改图标条的高度时，原生 USER 立即在可见桌面区域中填充其顶行。当图标条消失时，填充原顶行。区域的其余部分通过 `WM_PAINT` 更新。

`repaint_icon_slot`（USER.467）立即重绘占用的槽位或用桌面颜色填充它。在 Hercules 上，桌面和槽位都使用相同的 CDMAGDA 光栅化实现，图案原点位于屏幕原点。裁剪保护重叠的窗口。该操作保留 DC 状态和待处理区域 `WM_PAINT`。

当 USER 拖动图标时，其源槽位显示桌面背景。如果 DC 可用，则立即填充该槽位，下一次 `WM_PAINT` 会考虑拖动。完成、Escape 和捕获丢失会将图标再次排队等待重绘。

`show_icon_name` 创建一个临时图标名称窗口（USER.471）。USER 通过 GDI 测量文本，并将窗口放置在桌面内图标上方，同时保留焦点和活动窗口。按住 Shift 时，指针移动会打开当前图标的名称（USER.468）。当指针离开它或释放 Shift 时，它会消失。恢复和销毁所有者也会关闭名称窗口。`WM_PAINT` 到达 `icon_name_window_proc`（USER.320），它绘制最多 62 字节的标题或位置 `(3, 1)` 处的本地化字符串。`load_icon_name_resources` 从 `RT_STRING` 读取它，使用所传递 USER 模块的 ID 0。默认情况下，使用来自 CompuData OEM 的 `Untitled`。其余消息由 `DefWindowProc` 处理。

在交换、插入和更改共享瓦片边界时，USER 从先前表面的单个快照中获取可见客户机像素。同一路径在跨图标条过渡期间保留剩余瓦片的像素。复制在窗口顺序更改前后考虑重叠。应用程序通过 `replace_snapshot_workspace` 传入快照 GDI 缓冲区。每个表面像素需要一个值 `u32`。

对于直接调用，提供 `show_window_mode_on_display`、`close_window_on_display` 和 `open_icon_on_display`。USER 在发送与新布局相关的 `WM_SHOWWINDOW`、`WM_MOVE` 和 `WM_SIZE` 之前完成瓦片传输。如果没有快照或显示上下文可用，则应用新布局并安排重绘。

双击图标以及系统命令 `SC_ICON` 和 `SC_ZOOM` 在还原图标之前同步发送 `WM_QUERYOPEN`（`0x0013`）。两个参数均为零。零结果取消该操作，`DefWindowProc` 允许该操作。直接调用 `OpenIcon` 会在无提示的情况下还原窗口，如同在 CompuData OEM 中一样。

当弹出窗口被直接隐藏时，`WM_SHOWWINDOW(0)` 在可见性标志更改之前到达。`WM_SETVISIBLE`（`0x0009`）在显示和隐藏时标志更改之后到达。在弹出对话框首次显示时，`WM_SETVISIBLE(1)` 在 `WM_INITDIALOG` 和焦点设置之后到达。

当所有者窗口最小化或打开时，其弹出窗口接收带有原因 `SW_PARENTCLOSING` 或 `SW_PARENTOPENING` 的 `WM_SHOWWINDOW`。`DefWindowProc` 应用可见性更改。如果应用程序自行处理该消息，它可以保留先前的状态。实际可见性通过 9P 反映在窗口列表中。

全屏转换会向具有不同所有者的弹出窗口发送带有原因 `SW_OTHERZOOM` 或 `SW_OTHERUNZOOM` 的 `WM_SHOWWINDOW`。退出时，先前隐藏的窗口也可能收到显示请求。与 OEM 中一样，可见标志和所有者状态决定窗口是否接收该消息，而其过程决定是否应用该请求。

`IsWindowVisible` 检查窗口及其父链的标志。对于最小化的窗口及其子窗口，该请求返回 `false`。图标保留在屏幕上，接收鼠标事件，并发布在 9P 会话的最小化窗口组中。全屏重叠为 API 保留相邻瓦片的可见性。当它们被重叠时，绘制和输入由全屏窗口处理。

`IsWindowEnabled` 读取独立窗口标志，如同 CompuData OEM 中 35 的导出（`01:5B4B`）。当父窗口被禁用时，子窗口保留其标志。USER 在选择输入接收者时检查整个父链。客户机 `is_session_window_enabled` 通过 POSIX 和 9P 接收另一进程的已注册窗口标志。窗口所有者服务 `SentMessageSource`。注销后，适配器返回 `InvalidWindow`。[POSIX 适配器](programs/src/user_files/sent_messages.rs)

`EnableWindow` 更改窗口标志，并返回窗口在调用前是否被禁用，如同 CompuData OEM 中 34 的导出（`01:30F4`）。禁用时，USER 释放不可用的输入，并在状态转换时投递 `WM_ENABLE`。`enable_session_window` 接受现有窗口 ID，包括另一进程的子窗口。[POSIX 适配器](programs/src/user_files/sent_messages.rs)

`GetWindowText`、`SetWindowText` 和 `GetWindowTextLength` 处理本地窗口和其他进程的已注册窗口，包括 EDIT。所有者的 USER 应用标准或自定义文本处理程序，并通过窗口过程请求长度。POSIX/9P 交换支持 512 字节的文本以及输出时 NUL 的空间。`FindWindow` 搜索使用同一客户机读取当前自定义标题，并保持其缓冲区限制。[POSIX 适配器](programs/src/user_files/sent_messages.rs)

`is_session_window_visible` 对已注册的 `SessionWindow` 执行相同的请求。对于外部窗口，调用通过 POSIX 和 9P 进行，所有者进程在处理传入 USER 调用时计算响应。窗口被销毁或所有者退出后，客户机接收 `InvalidWindow`。[POSIX 客户机](programs/src/user_files/sent_messages.rs)

当通过 `show_window_mode_on_display` 进入全屏模式以及通过 `toggle_fullscreen_on_display` 切换时，USER 使用 GDI 传输一个窗口的可见干净像素。传输遵循该类的重绘样式，并在 `WM_SIZE` 通知之前完成。退出时重新打开的相邻窗口接收正常重绘。桌面 DC 足以传输单个窗口。

`WM_NCPAINT` 以零 `wParam` 和 `lParam` 到达 `DrawMenuBar`，并在受损框架的客户端绘制之前到达，包括 `BeginPaint`。窗口过程通过调用 `DefWindowProc` 委托标准绘制，或通过 `User::set_non_client_paint` 设置自己的函数。如果两者都被请求，则先绘制标准框架。自定义函数接收窗口坐标中的 GDI DC，并裁剪到框架的可见部分。USER 恢复 DC 状态，并在 GDI 错误时保留重绘请求。

在 `WM_NCCALCSIZE` 上，窗口过程通过 `User::non_client_calc_rect` 读取屏幕坐标中的外部矩形。`DefWindowProc` 写入考虑框架、菜单和滚动条的标准客户机区域。该过程可以通过调用 `User::set_non_client_calc_rect` 更改它。结果限制在窗口的外部矩形内。USER 在检查子窗口坐标后应用它，并将其用于坐标变换、鼠标窗口选择和绘制裁剪。没有写入响应的原生调用使用标准计算。该消息在创建正常窗口时、`MoveWindow` 时、框架更改时以及应用菜单时连接。

当打开瓦片、重新分配行或列，或确认拖动时，USER 在更新布局之前向可调整大小的窗口发送 `WM_NCCALCSIZE`。在计算期间，`non_client_calc_rect` 返回建议的矩形，`GetWindowRect` 返回当前的矩形。USER 将所有响应与子窗口的未来屏幕坐标一起检查。如果检查失败，则保留瓦片布局。否则 USER 完全应用它，然后向窗口发送带有相应更改的 `WM_MOVE` 和 `WM_SIZE`。

当进入全屏模式、退出全屏模式、打开图标以及通过 `ShowWindowMode::Swap` 替换窗口时，USER 在应用接收窗口的边界之前检查新的客户机区域。随后的 `WM_SIZE` 接收已应用的客户机尺寸。图标保留自己的尺寸。

窗口过程在 `WM_CREATE` 之前接收 `WM_NCCREATE`。在这些调用期间，`window_creation` 返回原始的 32 位窗口参数。过程以非零结果确认创建，或调用 `DefWindowProc`。零取消创建，调用 `WM_NCDESTROY` 并使窗口处于 9P 发布之外。从 `WM_CREATE` 返回 `-1` 会保留带有 `WM_DESTROY` 的原生取消路径。

内置的 EDIT、BUTTON、STATIC、LISTBOX 和 SCROLLBAR 使用相同的生命周期。它们的状态在第一条消息时可用，并保留到 `WM_NCDESTROY`。对话框和 MessageBox 在连接对话框过程之前经过窗口创建。到 `WM_INITDIALOG` 时所有控件都存在。在 CompuData OEM 中，调用 `0D:0249` 和 `0D:03AA` 导致 `CreateWindow`，并且在遍历控件后在 `0D:03F6` 上调用 `WM_INITDIALOG`。

在 `WM_INITDIALOG` 期间，对话框仍然隐藏。对于即将显示的对话框，`SetFocus` 同步从其树中接受合适的控件。过程的非零响应在显示之前选择初始控件。通常的可见性检查适用于鼠标和绘制。嵌套模态调用将焦点返回到外部对话框，即使其初始化仍在进行中。如果过程调用 `EndDialog`，USER 结束模态调用，不显示也不在 9P 会话中发布。

CompuData OEM 函数 `01:040F`、`01:04C0` 和 `01:0936` 确认两条创建消息和两条销毁消息的顺序。当窗口被销毁时，属于它的弹出窗口首先关闭。子窗口在父窗口的 `WM_NCDESTROY` 之后销毁，如同从 `01:096B` 调用内部导出 333 时一样。

在 `DestroyWindow` 上，USER 在准备释放窗口之后计算剩余瓦片的客户机区域。对于图形会话窗口，检查先于通过 9P 的释放请求。成功写入后，USER 应用布局，并在处理传入同步消息之前将窗口标记为可销毁。检查或写入失败会保留窗口和先前的布局。

`MF_MENUBREAK` 在菜单栏中开始新行，或在下列菜单中开始新列。`MF_MENUBARBREAK` 还会在下拉菜单中绘制垂直分隔符。列的宽度由其最宽的项目决定。列之间的间隙保留在命令选择区域之外。`LoadMenu` 从 NE 保留这些标志。原生代码在通过 `change_menu_with_break` 添加、插入和替换项目时设置它们，或通过 `MenuItemState` 用掩码更改它们。布局更改会结束对打开子菜单的跟踪。

`GetMenuString`、`CheckMenuItem`、`EnableMenuItem` 和 `MenuItemState` 使用单一搜索。如果正位置越界，USER 从菜单末尾（包括子菜单）搜索具有该 ID 的命令。如果项目不存在，`GetMenuString` 返回零并保留缓冲区。在这种情况下，`CheckMenuItem` 和 `EnableMenuItem` 返回对应于零 OEM 标志的状态。对于文本项目，`GetMenuString` 考虑终止零的空间，并返回复制的字节数（不包括它）。

`MenuItemState` 按掩码替换启用、检查、高亮和中断位，并返回该掩码的先前位。`EnableMenuItem` 接受并返回四种状态，包括用于 `MF_GRAYED | MF_DISABLED` 的 `GrayedAndDisabled`。这两个位中的任一个都禁止执行命令。`CheckMenuItem`、`EnableMenuItem` 和 `HiliteMenuItem` 使用相同状态。更改项目类型通过 `ChangeMenu` 完成。直接更改位图位和通过掩码更改子菜单仍在运行中。

`CheckMenuItem` 标记下拉菜单行以进行重绘，并返回先前的检查状态。USER 从 CDMAGDA 资源编号 32760 绘制一个 16×16 的单色复选标记，按行高居中，并使用菜单文本颜色。复选标记在灰显项目上也可见。高亮会反转整行，包括复选标记。分隔符和顶部菜单行显示时不带复选标记。在 CDMAGDA 下拉菜单中，分隔符占据 16 像素的高度。在第九个像素行上，USER 以窗口框架颜色绘制一条横跨整个列宽的线。

[菜单栏](win-user/src/menu_bar.rs) 在客户区上方占据一条最高 18 像素的独立条带。附加或分离菜单会移动窗口及其关联子窗口的客户区原点。`DrawMenuBar` 通过 GDI 重绘它，并裁剪到重叠窗口。`HiliteMenuItem` 独立检查窗口和传入的菜单。指定菜单的项状态会改变，当状态改变时，屏幕调用会在指定窗口的可见区域内反转该单元格。不带屏幕 DC 的调用会通过 `User::paint` 将关联面板或打开的菜单标记为需要重绘。当跨整个面板宽度反转项时，最右侧像素被保留。级联的打开父菜单使用自己的坐标和可见区域，而捕获属于子菜单。对于打开的下拉菜单，行位置取自其布局，并从指定 HWND 的客户区原点测量。相同的矩形计算确定鼠标选中的项。标准窗口过程通过 `lParam=0` 传递直接命令。该示例从现有的 Hercules 文本模式字形中选择一个 8×14 的等宽字体。

[下拉菜单](win-user/src/menu_popup.rs) 在应用程序上方占据一个临时窗口。USER 向所有者发送 `WM_INITMENU` 和 `WM_INITMENUPOPUP`，然后检查子菜单是否仍然可用。菜单捕获鼠标并接受方向键导航、Enter 和 Esc。左右箭头选择移动方向上该列中最近的项。如果没有这样的列，USER 会以环绕方式切换顶行的可用项。悬停在另一个可用的顶行项上也会移动选择。每个子菜单打开时，所有者会收到 `WM_INITMENUPOPUP`，而 `WM_INITMENU` 在本次打开中保持一次性。

CompuData OEM 中的窗口过程 `MENUWNDPROC` (USER.306) 通过 BeginPaint、背景填充、项绘制和 EndPaint 处理 `WM_PAINT`。该过程将剩余消息传递给 `DefWindowProc`。在原生 USER 中，带屏幕 DC 的 `WM_PAINT` 的传递会为活动菜单和级联的可见父面板启动共享绘制会话。被覆盖的类过程会自行接收该消息。导航和捕获由菜单跟踪循环服务。

`MENUSDRAW` (USER.424, `02:1603`) 使用存储的菜单栏宽度和高度。当其中一个字段为零时，它会以当前窗口宽度调用 USER.356。OEM 首先用 `COLOR_MENU` 画刷填充整个矩形，然后用 `COLOR_WINDOWFRAME` 画刷绘制与垂直边框一样厚的底部条带。填充后，它在同一个 DC 中绘制各项。原生 USER 从窗口布局获取边界，并使用两个设备画刷，它们具有共同的屏幕绘制原点并裁剪到窗口的可见区域。在 Hercules 上，这会保留背景和分隔符上的半色调图案。

`VKCONVERT` (USER.469, `02:107D`) 将 Esc 和 Ctrl+Break 转换为 `0x001B`，将 Alt 转换为 `0x4D01`，并将左、上、右和下箭头转换为 `0x4B00`、`0x4800`、`0x4D00` 和 `0x5000`。对于其他键，结果为零。主菜单处理程序在普通或系统按键按下时以及 Alt 释放时调用该转换器。释放 Alt 会确认高亮的项。`vk_convert` 接受一个 32 位代码并返回一个 32 位动作。原始过程已在 QEMU 上对所有 65 个 536 输入值进行了验证。

顶层窗口的系统按钮参与相同的跟踪。在方向键导航期间，它位于应用程序菜单项之前。用鼠标和箭头切换会发送带系统菜单标志的 `WM_INITMENUPOPUP`。选中的系统命令以 `WM_SYSCOMMAND` 到达。在 `WM_CHAR` 和 `WM_SYSCHAR` 上，USER 按前导空格后的首字母搜索文本项。再次输入该字母会从选中项之后继续搜索并环绕。如果命令可用，Enter 会确认选择。

菜单关闭时，`DefWindowProc` 在收到 `WM_SYSCHAR` 后发送 `WM_SYSCOMMAND/SC_KEYMENU`，并置位 Alt 上下文位。Alt+字母打开匹配的应用程序菜单项，Alt+空格打开系统菜单。窗口过程可以拦截系统命令。在 `user-demo` 中，`TranslateMessage` 将来自 `/dev/userinput` 的、带 ASCII 字母、数字和空格的系统键盘事件转换为 `WM_SYSCHAR`。

当切换到直接顶行命令时，展开的面板关闭，捕获传递给所有者窗口。在项上按 Enter 或释放左键会释放捕获并发送 `WM_COMMAND`。Esc、外部点击和 `EndMenu` 会取消选择。`EndMenu` 也会在没有展开菜单时释放调用应用程序的捕获。原生结果报告跟踪是否已结束。正常的重绘循环会恢复被露出的区域。

[系统菜单](win-user/src/system_menu.rs)通过 `set_system_menu_enabled` 启用。CompuData OEM `USER.EXE` 的资源树 1 包含一个根，其下只有一个含五条命令的子菜单。USER 将根传递给 `WM_INITMENU`，`GetSystemMenu` 返回窗口副本的第一个子菜单。在 `WM_INITMENU` 之后，USER 重新选择该树，并将要展开的子菜单连同 `lParam` 高字中的系统菜单标志一起传递给 `WM_INITMENUPOPUP`。重置会关闭展开的副本，释放其树并恢复共享变体。共享根、其子菜单和子窗口的菜单在所有进程中具有相同的 32 位标识符。通过 POSIX 和 9P，各进程共享标准命令的标题和标志。`GetMenuString` 和绘制从会话中读取当前标题。打开时会重新计算列大小和换行。删除标准项会在整个会话中生效。已打开的菜单保留其余行的区域，被删除的命令变为不可用。窗口副本保留自己的状态。插入和替换文本命令、分隔符或文本子菜单会传播到所有进程。展开子菜单时，USER 将父面板留在屏幕上，并将捕获传递给子面板。左箭头和 Esc 将选择和捕获返回父面板。选择命令会关闭所有面板。在已发布的文本树中插入、替换、删除和编辑标志会通过 9P 更新它。客户端发送带有先前标识符的新版本，如果树已被替换，服务器会拒绝写入。`change_menu_with_graphics` 通过 9P 发布位图命令或位图子菜单。原始位图保留在应用程序中，菜单绘制已发布的快照。当位图子菜单树发生变化时，USER 从先前的包版本传输图像。该树可以包含具有 32 位标识符的嵌套位图项。每次确认编辑后，USER 更新新包中的图像引用。最大 64 KiB 的包通过 9P 分部分发布。POSIX 适配器为编码、读取和绘制此类包分配临时的私有内存映射。

在 `WM_INITMENU` 之前，窗口服务通过 POSIX 和 9P 从 `/dev/userlayout` 读取所有进程的瓦片数和普通窗口数。只有一个瓦片时，USER 禁用 `SC_SIZE`。对于 `SC_MOVE` 和 `SC_ICON`，还会考虑其他普通窗口（包括隐藏和最小化窗口）的存在。

当打开子窗口的系统菜单时，USER 使用共享资源 2，其中只有一个命令 `SC_CLOSE`。窗口过程收到带有此命令的 `WM_SYSCOMMAND`。标准过程向子窗口发送 `WM_CLOSE`，子窗口可以自行处理该消息。子窗口分支跳过 `WM_INITMENU` 和 `WM_INITMENUPOPUP`。

在 `WM_INITMENU` 之前，USER 重新计算标准命令的可用性。系统模态会阻止 Size、Move、Icon 和 Zoom。全屏模式会阻止 Size 和 Move，最小化窗口会阻止 Size。弹出窗口会阻止 Icon 和 Zoom，并且在没有 `WS_SIZEBOX` 时还会阻止 Size。只有一个瓦片时，Size 被阻止。如果同时 USER 中只有一个普通顶层窗口，则 Move 和 Icon 也会被阻止。隐藏和最小化的普通窗口会计入窗口总数。应用程序可以在通知处理程序中更改可用性。

[插入符](win-user/src/caret.rs) 属于 USER 实例内的单个窗口。它以隐藏状态创建，以客户区坐标存储其位置，并支持实心形状、灰色棋盘掩码和应用程序拥有的 GDI 位图。调用 `HideCaret` 和 `ShowCaret` 会更改隐藏计数器。在移动、闪烁和销毁时，USER 会将受影响的像素标记为需要重绘。`User::paint` 要求应用程序恢复受损区域的背景，然后在结果之上绘制插入符，并考虑窗口裁剪。该示例通过带 USER 超时的 POSIX `poll` 等待输入，并从单调时钟更新计数器。默认间隔为 500 毫秒，平面插入符的零尺寸会沿相应轴替换为一个像素。

[EDIT 类](win-user/src/edit.rs)可通过`find_class`、常规`create_window`或带有32位控制标识符的`create_edit`使用。单行模式最多存储512个 ANSI 字节。它接受`WM_CHAR`和导航键，可用鼠标和 Shift 选择文本，并将可见范围滚动到插入符处。在 USER.506 下，鼠标水平坐标会舍入到单元格边界，然后将索引吸附到字符起始处。拖动时，坐标被限制在客户区内。释放左键或右键会结束捕获并保留最后一次选择。在 USER.503 下输入双字节字符时，EDIT 会为同一窗口查找第二个`WM_CHAR`。客户机适配器通过`sched_yield`最多让出处理器九次，并通过 POSIX 和 9P 加载延迟的应用程序消息。系统`WM_CHAR`来自本地键盘转换。两个字节作为单次文本更改插入。当尝试次数耗尽时，第一个字节被丢弃。当超出边缘时，在 USER.495 下保留可见列三分之一的缩进。在右侧，滚动由`ES_AUTOHSCROLL`启用。常规`create_edit`和`create_window`默认启用它。插入符位置根据 GDI 字体度量计算。`GetWindowText`和`SetWindowText`使用控件的缓冲区。提供了用于选择和替换文本的类型化方法。`WM_CLEAR`消息删除所选范围并设置修改标志，即使选择为空也是如此。父窗口收到`WM_COMMAND`，其中 ID 在`wParam`中，通知代码在`lParam`中，完整描述符在`Message::source_window`中。`create_window_with_styles`中的`ES_MULTILINE`样式和对话框模板允许在同一缓冲区中编辑多行。如果`ES_AUTOHSCROLL`关闭，EDIT 会按格式宽度进行自动换行。长单词会被断开，双字节字符不会被分成两半。当宽度改变时，行会被重新计算。软换行参与绘制、导航和行查询，保留文本和剪贴板的原始字节。换行边界处具有共享字节索引的位置目前属于下一行。`ES_CENTER`和`ES_RIGHT`按格式宽度和到下一行的字节距离（包括分隔符或终止 NUL）设置每行的缩进。文本绘制、选择、插入符和鼠标处理使用相同的缩进。Enter 插入 CRLF。上下箭头移动到相邻行，并受其长度限制。Home 和 End 将插入符移动到行边界，Ctrl+Home 和 Ctrl+End 移动到文本边界。左右箭头、Backspace 和 Delete 将 CRLF 对视为单个换行。`EM_GETLINECOUNT`、`EM_LINEINDEX`和`EM_LINELENGTH`消息、选择绘制、插入符和鼠标选择会考虑显式和软换行。类型化`EM_REPLACESEL`替换当前选择，并可通过 POSIX 和 9P 上的`replace_session_edit_selection`使用。在单行字段中，粘贴到第一个 CR 之前的文本。如果结果长度超过字段限制，则保留文本和选择。在此类拒绝时，从剪贴板粘贴和替换选择会引发`MessageBeep(0)`。在客户机操作系统中，信号通过 POSIX 和 9P 发送到`/dev/speaker`。多行替换可用于撤销。`get_edit_line`方法实现`EM_GETLINE`（0x0414）。它将一个显示行的字节（不含 CRLF）复制到传入的切片中，并返回写入的字节数。`get_session_edit_line`通过 POSIX 和 9P 向 EDIT 所有者发出相同请求。响应的终止 NUL 不会写入应用程序缓冲区。对于跨多行的选择，`EM_LINELENGTH(-1)`会考虑选择的空闲边缘，并加上2减去第一行分隔符的长度。这会对布局中的软换行和记录的`CR CR LF`产生不同结果。当`EditClipboard`连接时，`WM_COPY`、`WM_CUT`和`WM_PASTE`消息通过 POSIX 和 9P 使用会话共享缓冲区的 CF_TEXT 格式。写入错误时剪切会保留选择。多行 EDIT 处理行命令和页命令`WM_VSCROLL`。`WS_VSCROLL`样式为字段边框添加垂直条。释放滑块时，`SB_THUMBPOSITION`将其位置从0到100转换为第一个可见行的编号。`ES_AUTOVSCROLL`样式启用 Page Up 和 Page Down，重叠一行，并在编辑期间将插入符保持在字段中。两种模式都处理`WM_HSCROLL`。这些请求更改文本、插入符和鼠标选择的共享第一个可见列。显式滚动在重绘时保留，新的插入符移动可以再次更改可见区域。`WS_HSCROLL`附加边框条并更新其滑块。当允许重绘时，父窗口收到`EN_HSCROLL`或`EN_VSCROLL`。在两个轴上，`0x406`请求设置带符号偏移，`0x40E`以百分比返回位置。设置滑块返回零偏移。页步长等于可见行数减一。垂直步长限制在倒数第二行。滑块可到达最后一行，此时位置请求返回超过100百分比。对于短于三行的文本，请求返回零。使用带 GDI 表面的直接分派时，滚动通过`ScrollWindow`在文本矩形内移动可见像素，并在从命令返回前绘制新暴露的条带。单击、滑块释放和窗口栏的系统自动重复会将表面传递给嵌套的 EDIT 命令。当通过 POSIX 和 9P 接收同步命令时，USER 可以使用接收进程的表面。如果没有表面，它会将客户区标记为需要重绘。当进程中或共享会话中可见弹出窗口时，USER 使用 GDI 上下文调用`UpdateWindow`并同步传递`WM_PAINT`。复制前，USER 从 EDIT 的可见部分移除插入符图像，绘制后将其恢复到新位置。应用程序设置的隐藏计数器会保留。本地`0x406`请求对焦点字段匹配的按住箭头的已传递记录`WM_KEYDOWN`重复该移动。重复时，USER 根据先前的屏幕点重新计算插入符位置，并在按住 Shift 时保留选择的起点。第一次释放或按下其他键仍留在队列中。当鼠标被捕获时，在没有指针事件排队的情况下，按住的左键继续移动。等待期间，USER 让出处理器并通过 POSIX 和 9P 接受一条设备记录。指针事件保留用于正常分派。在视口边界处，如果队列中没有匹配的重复，USER 将控制权返回给应用程序。通过 9P 的同步进程间请求执行移动而不读取接收方的输入队列。绘制上下文的具体细节以及 OEM 中在视口边界处的等待仍保留在清单中。软换行边界处的索引属于下一行。没有`ES_AUTOHSCROLL`时，位于格式边界右侧的插入符会绘制在下一行的左边缘，同时保留原始索引。带有非零参数的`EM_FMTLINES`消息（CompuData OEM 中为`0x0418`）在软换行边界处写入`CR CR LF`。文本和长度（包括通过 POSIX 和 9P）反映同一缓冲区。零参数和完整文本替换会移除这些标记。常规 CRLF 会保留。当原生 EDIT 缓冲区空间不足时，命令返回零而不进行部分写入。在`WM_CHAR`下的多行 EDIT 会用空格替换选择，直到距可见行起始处下一个八字节边界。在对话框中，常规 Tab 在转换为字符之前切换焦点。箭头、Backspace 和 Delete 会传递缓冲区中记录为单个分隔符的`CR CR LF`。多行 EDIT 存储一条撤销记录。`EM_CANUNDO`（`0x0416`）检查它，`EM_UNDO`（`0x0417`）恢复被替换的字节、选择它们并记住反向操作。这些命令可通过同步 POSIX 和 9P 消息使用。完整文本替换和通过`EM_FMTLINES`更改字节会重置该记录。类型化`get_edit_rect`和`set_edit_rect`使用客户坐标中的格式矩形。在多行 EDIT 中，`EM_SETRECT`变体显示字段并请求重绘，而`EM_SETRECTNP`应用坐标而不请求重绘。与 CompuData OEM 中一样，换行宽度和页行数会保留，直到`WM_SIZE`将矩形恢复为窗口大小。客户机适配器通过`/dev/usersend`将四个带符号的32位坐标传递给窗口所有者。当加载`HIFONTS.FON`时，EDIT 使用 GDI 目录中的系统光栅字体。如果没有加载系统字体，则使用当前 DC 字体。测量、绘制和滚动使用相同字体。之后，调用 DC 的字体被恢复。多行 EDIT 将外部行距加到行高中。CompuData OEM 中的`EM_SETFONT`消息编号为`0x0413`，并接受`wParam`中标准 GDI 字体的索引。在可用于绘制的 DC 上，度量会立即重新计算。在没有 DC 的情况下分派时，它们会在下次绘制时更新；如果已设置新矩形或在字体更改后更改了字段大小，则保留几何形状。OEM 操作合并中的差异仍保留在清单中。

导航键和鼠标选择使用与 `EM_SETSEL` 相同的绘制路径。当 GDI 表面可用时，USER 立即移动插入符并反转选择中更改的部分。当存在累积的更新区域、滚动更改或字体度量更改时，执行正常绘制。

当文本更改时，多行 EDIT 比较编辑前后的显示行（USER.511）。输入、选择替换和撤销更新更改行的范围，包括软换行。如果视口已移动或字体度量已更改，则更新整个字段。当存在 GDI 表面时，处理程序在从命令返回之前更新字段，包括通过 POSIX 和 9P 替换文本时。没有表面或禁用绘制时，更新留在队列中。

EDIT 中的 `Insert` 插入文本。当剪贴板连接时，`Delete` 执行剪切。选择为空时，向 `CF_TEXT` 写入单个 NUL，并保留字段文本和插入符位置。`Shift+Delete` 和 `VK_CLEAR` 删除选择，保留之前的 `CF_TEXT`。粘贴和剪切使用与窗口消息相同的 POSIX 和 9P 缓冲区。未连接剪贴板时，`Delete` 删除选择或下一个字符。

EDIT 通过 GDI 在客户区和更新区域内绘制文本并反转选择像素。当获得焦点或具有 `ES_NOHIDESEL` 样式时，选择可见。

`set_session_edit_selection` 通过 POSIX 和 9P 传递两个 32 位字节偏移。EDIT 所有者将它们限制在文本长度内并保留选择方向。`get_session_edit_selection` 返回有序边界。`EM_SETSEL` 和 `EM_GETSEL` 保留两个 16 位字段的打包格式。如果接收方使用 GDI 表面处理请求，可见字段在响应前更新选择。当重绘暂停、绘制会话处于活动状态或没有表面时，更新留在队列中。如果区域已经绘制且字体度量和滚动未变，EDIT 移除旧插入符，反转选择中不匹配的部分，并在当前位置绘制插入符。当视口更改或重绘不完整时，使用正常绘制。

通过 POSIX 和 9P 的 `WM_SETREDRAW` 更改所有者进程中 EDIT 的内部标志。字段保留可见性、焦点和累积的更新区域。非零参数将延迟的重绘返回到消息循环。

[BUTTON 类](win-user/src/button.rs)通过`create_window`或`create_button`以显式样式创建。支持按钮、复选框、单选按钮、三态复选框和组框架。当鼠标在按钮内释放或空格键释放时，USER 通过与`EDIT`相同的`WM_COMMAND`向父窗口发送`BN_CLICKED`。自动复选框在通知前更新其状态。`BM_GETCHECK`和`BM_SETCHECK`与复选标记配合，`BM_GETSTATE`和`BM_SETSTATE`与按钮状态配合。`GROUPBOX`绘制标题和框架，保留内部区域开放，并将鼠标传递给位于其下方的控件。在对话框中，它可以启动一个`WS_GROUP`组。

`BS_USERBUTTON` 创建具有自定义绘制的按钮。处理 `WM_PAINT` 向父窗口发送 `BN_PAINT`，并在必要时发送 `BN_HILITE` 或 `BN_DISABLE`。当按下状态更改时，USER 发送 `BN_HILITE` 或 `BN_UNHILITE`。所有通知都携带完整 ID 和控件描述符。应用程序在 `User::paint` 中传递其绘制函数，USER 应用更新区域并在绘制后恢复 DC。

[STATIC 类](win-user/src/static_control.rs)支持带对齐和自动换行的标题、黑色、灰色和白色填充以及框架。框架仅通过边缘条带与下层窗口重叠。`WM_NCHITTEST` 返回 `HTTRANSPARENT`，常规鼠标输入传递给标题或框架下方的窗口。标题重用 [DrawText](win-user/src/text_layout.rs) 根据所选 GDI 字体的度量来布局文本。

`DrawText` 支持对齐、自动换行、外部行距和裁剪。在多行模式下，CR、LF、CRLF 和 LFCR 转换为单个换行。在单行模式下，CR 和 LF 字节传递给字体而不换行。`TextFormat::tab_columns` 字段启用制表，使用指定列数的字体平均宽度。`DEFAULT_TAB_COLUMNS` 设置八列的标准步长。测量和绘制时会考虑制表位置，位置之间的区域保留背景。

[ScrollWindow](win-user/src/scroll.rs) 在选定了桌面表面的 GDI 上下文中移动客户区内容。正偏移将像素向右和向下移动。裁剪矩形限制目标区域。USER 复制可见且最新的源像素，并将新暴露的区域标记为 `WM_PAINT`。滚动整个客户区时，USER 还移动子窗口和窗口插入符，保留其闪烁相位。

[GetDC、GetWindowDC 和 ReleaseDC](win-user/src/display_dc.rs) 在已打开的 GDI 表面上最多分发五个临时绘图上下文。`GetDC` 使用客户区的原点，在没有窗口句柄时覆盖整个屏幕。`GetWindowDC` 使用窗口的外角并包含菜单栏的可见部分。`register_class_with_dc_style` 允许为客户区上下文选择 `ClassDcStyle::Own` (`CS_OWNDC`) 或 `ClassDcStyle::Class` (`CS_CLASSDC`)。永久上下文在 `ReleaseDC` 之后保留其设置。当类上下文传递给另一个窗口时，USER 重置应用程序裁剪、窗口原点和缩放，同时保留输出区域设置和选定的 GDI 对象。永久上下文占用 GDI 表中的槽位。USER 在分发上下文时计算可见性，并在下一次请求时释放已销毁窗口的临时和私有上下文。`move_window_on_display` 在发送 `WM_MOVE` 和 `WM_SIZE` 之前更新已发出上下文的原点和可见性。GDI 应用程序裁剪和当前 `BeginPaint` 的更新区域继续适用。在通过 API 更改窗口的几何形状或顺序而没有显示设备后，在下一次绘图前调用 `refresh_display_dcs(None, gdi, display)`。`release_display_dcs` 在关闭表面前释放 USER 上下文。

[LISTBOX 类](win-user/src/listbox.rs) 最多存储 32 个字符串，每个字符串 96 字节，支持单选和多选，并在从键盘选择行时滚动列表。`create_listbox` 允许为 `LB_ADDSTRING` 启用垂直滚动条和排序。排序在根据 OEM 规则将 ASCII 字母转换为大写后，对 ANSI 字节进行有符号比较。新字符串插入在第一个相等字符串之前。`LB_INSERTSTRING` 无论排序样式如何，都在指定索引处插入。这两种操作都可通过 POSIX 和 9P 供窗口所有者使用。在对话框中，滚动条由 `WS_VSCROLL` 样式设置。当字符串超出窗口时出现。箭头、轨道和滑块移动可见区域，同时保留选择。拖动期间，USER 显示预览选择，并在指针超出顶部或底部边缘时通过定时器滚动列表。在多选列表中，如果起始行未被选中，Shift 添加整个范围；如果已被选中，则清除该范围的选择。在按钮释放时，LISTBOX 仅在通过 9P 确认其捕获释放后才提交选择。如果另一个进程已经获取了捕获，过时的释放或定时器滴答会取消预览选择和自动重复。先前的选择和新所有者的捕获被保留。键盘和鼠标通过 USER 队列工作，绘图通过 GDI 进行。数值操作接受 `LB_*` 消息，字符串操作接受字节切片。`get_session_listbox_text` 通过 POSIX 和 9P 实现类型化的 `LB_GETTEXT`。它将窗口所有者的项字节复制到应用程序缓冲区，并返回不含终止 NUL 的字节数。`select_session_listbox_string` 在列表所有者处执行 `LB_SELECTSTRING`。按 ANSI 前缀的搜索从给定索引之后开始，到达末尾时回绕到第一个字符串。未命中时，`LB_SELECTSTRING` 清除选择并保留行指针，如同 `LB_SETCURSEL(-1)`。

在可见行及其紧邻区域内插入和删除时，如果有屏幕 DC 可用，LISTBOX 会重绘整个可见客户区。没有屏幕 DC 时，USER 从更改位置或从更早的行（如果选择在那里发生变化）开始排队损坏。超出已检查 OEM 行的远距离插入会保留项像素。滚动条范围或位置的变化会将其区域添加到更新中。当第一行的位置、行高或滚动条可见性发生变化时，整个列表会更新。当屏幕 DC 可用时，`LB_SETSEL`和`LB_RESETCONTENT`也使用常见的直接绘制路径。在单模式下，OEM 在插入或删除后传递索引1，在`WM_ENABLE`后传递索引0。如果允许更新且请求的行存在，它将成为当前行并被选中。在删除或清除时，先前的索引可能保留在列表末尾之后。文本请求会检查该行是否存在。当屏幕 DC 可用时，第一遍通过`GetDC`获取客户 DC，在没有`WM_PAINT`消息的情况下绘制，并通过`ReleaseDC`释放它。客户 DC 句柄在`WM_CTLCOLOR`中传递。`WM_CTLCOLOR`处理程序在滚动条范围保持活动时看到先前的选择和先前的滑块位置。第一遍之后，USER 更新滑块，然后设置新索引并反转更改的可见行。如果新索引移动视口，USER 使用正常滚动路径。没有屏幕 DC 的调用会立即设置新索引，并将绘制留给下一遍。在多模式下，选择标志随项一起移动。当通过 POSIX 和 9P 处理插入、删除、清除和选择更改命令时，如果有 GDI 表面可用，所有者会在回复前绘制更新区域。`WM_SETREDRAW(0)`暂停绘制，同时保留通过`LB_SETSEL`和`LB_SETCURSEL`更改选择的能力。绘制恢复后，USER 显示当前选择。当可用性通过`EnableWindow`变化时，列表会像 OEM 一样重新启用重绘。`WM_ERASEBKGND`请求父窗口的画刷`CTLCOLOR_LISTBOX`，并使用传入 GDI 上下文的裁剪填充背景。`BeginPaint`对更新区域使用相同路径。绘制选择时，USER 在输出文本后反转该行的像素，就像 OEM 中的`USER.82 InvertRect`调用一样。文本颜色和父窗口的画刷参与反转。在正常绘制期间，LISTBOX 获取父窗口的画刷，将其选入裁剪后的 DC，并通过`FillWindow`请求一个画刷以在同一 DC 中填充。如果父窗口在`DefWindowProc`中转发请求，USER 按照与`FillWindow`相同的规则创建系统画刷。输出行后，USER 恢复先前的画刷并释放临时画刷，包括在绘制错误时。对于禁用的列表，USER 在反转选择之前对字形应用`GrayString`掩码。该掩码保留字形后面的背景以及跳过像素中的背景。当接收焦点时，LISTBOX 创建一个共享的闪烁灰色插入符，宽度为客户区宽度。其上边缘与当前行的底部像素重合。滚动时，位置相对于第一个可见行重新计算，并通过 9P 发布。失去焦点会释放插入符。

在 `WM_VSCROLL` 上且有 GDI 表面可用时，LISTBOX 通过 `ScrollWindow` 移动干净的可见像素。然后 `UpdateWindow` 同步为新暴露的行传递 `WM_PAINT`。内置滚动条保持在复制区域之外。滚动条上的点击和自动重复使用相同路径。拖动滑块时，滚动条显示预览位置，行在释放时滚动。位置以 0–100 比例传递。滚动时，USER 根据超出页面的行数计算百分比。在可见内容更改但未移动视口后，它相对于项数减一计算百分比，如同 OEM。用于行、页和百分比滑块位置的进程间命令通过 POSIX 和 9P 到达列表所有者。没有表面时，绘图推迟到 `WM_PAINT`。箭头和 Page Up/Down 显示预览选择，并在按下和自动重复时滚动列表。当键盘预览打开时，点击不会开始捕获。当列表持有鼠标捕获时，导航键不改变选择。释放键提交选择，在多选中使用 Shift 时，范围在 Shift 释放时提交。不带 Shift 的 Ctrl 仅移动行指针。失去焦点移除插入符并保留键盘预览。焦点返回后，正常的键释放提交先前的手势。在提交之前，`LB_GETCURSEL` 返回先前的选择。在多选中，`LB_GETSEL` 临时显示清除的选择或范围起始行的反转。Home 和 End 作为 DCPU-32 扩展立即选择极端行。空格在接收 `WM_CHAR` 时起作用。它在单选中选择指针下的行，在多选中切换其状态。当鼠标在多选模式下被捕获时，空格更改被跟踪行的高亮，为 `LB_GETSEL` 切换其位并发送 `LBN_SELCHANGE`。如果该行已经绘制且列表不需要滚动，USER 首先直接反转其像素而不使用 `WM_PAINT`，如同 OEM。捕获被保留。释放时，最终范围之外被切换的位被保留。滚动后，USER 重绘选择或指针发生变化的行，然后在需要时发送 `LBN_SELCHANGE`。在客户区内的移动立即更新预览。超出其边界时，USER 保留坐标，系统定时器将它们传递给滚动处理程序。捕获时，USER 启动系统定时器编号 1，间隔为 400 毫秒，并将其注册到 9P 服务。超出垂直边界的第一个滴答将列表滚动一行，并将后续滴答的间隔设置为 `max(1, 400 − 16 × расстояние)` 毫秒。到达列表边缘时，定时器保持活动，但视口不再移动。释放按钮或失去捕获取消定时器。两条路径都更新选择预览。在按钮释放时，USER 提交最后一次指针跟踪的结果并通知父窗口。在滴答之前超出侧边界的释放保留先前跟踪的行。如果滴答已经处理了越界坐标，则清除单选。Shift 范围选择将锚定行的状态应用于直到列表开头的有效索引。点击空列表使焦点留在先前的窗口。点击非空列表时，USER 首先获取捕获，然后转移焦点。按下部分可见的行开始其选择，图形被裁剪到列表边界。按下非空列表最后一项下方开始捕获，指针下没有行。无移动释放时，清除单选。同步的 `WM_COMMAND` 首先看到 `WH_CALLWNDPROC`，然后是父窗口的窗口过程。两者都接收完整 ID 和源项的句柄。字符输入从当前行之后开始从标题开头搜索匹配。比较时忽略 ASCII 字母的大小写，高于 `0x7F` 的字节按原样比较。使用 Shift 时，搜索在最后一行结束，使用 Ctrl 的控制代码转换为可打印字符。找到的行通过相同路径带到屏幕上。正常输入选择找到的行，而 Ctrl 仅移动指针。`LB_GETCURSEL` 和 `DlgDirSelect` 即使指针在不同行上也读取先前的选择。在多选模式下使用 Shift（包括 Ctrl）时，直到找到的行的范围接收指针下行的原始选择状态。USER 在没有鼠标捕获的情况下完成选择，并在启用通知时发送 `LBN_SELCHANGE`。仅移动指针不会触发通知。

[`LB_DIR`、`DlgDirList` 和 `DlgDirSelect`](win-user/src/directory.rs) 使用 [POSIX 目录适配器](programs/src/user_files/directory.rs)。它通过 `read_dir` 和 9P 服务器读取目录。`DlgDirList` 替换列表内容，更改进程工作目录，更新标题，并将名称掩码留在缓冲区中。启用目录显示时，无论文件掩码如何，它们都可用于导航。名称与 `*` 和 `?` 进行匹配，对于 ASCII 不区分大小写。`dlg_dir_list_oem` 重复两次 USER 遍历。100。在地址 `1A:01E3` 处，原始实现用匹配给定掩码的文件填充列表，在 `1A:020E` 处，它添加目录和传入的驱动器号，使用掩码 `*.*` 和标志 `DDL_EXCLUSIVE`。适配器通过 `lseek` 回绕同一个已打开的目录，保留允许的 9P 对象。路径可以使用 `/` 或 `\`。前缀 `X:` 与传入的驱动器掩码进行核对。打开器分别接收字母和路径，初始的 `/` 表示所选驱动器的根目录。如果驱动器不存在，该方法返回 `true` 并保留对话框和缓冲区的内容，与 OEM 分支 `1A:005B` 类似。演示将 `A:` 链接到其根目录和 POSIX 工作目录。仍然需要共享驱动器表和它们各自的工作目录。如果传入一个不带掩码的现有目录，`*.*` 被写入缓冲区。如果不带掩码的目录不存在，OEM 方法返回 `false` 并保留对话框和缓冲区的内容。如果路径中带掩码的目录不存在，该方法将该掩码应用于当前目录并返回 `true`。POSIX 适配器为 `ENOENT` 和 `ENOTDIR` 应用这些分支。其他错误传递给调用代码。`dlg_dir_list_oem_on_display` 更新标题，并在重置列表时以及 `LBDIR` 的两次遍历中传递一个 DC。可见行在调用返回之前绘制。对于显式选择的驱动器，标题以 DOS 格式写入。带显示的变体使用绘制标题所用的 GDI 字体测量文本，并将前导路径组件缩短为省略号，保留完整的尾部组件。这重复了过程 `1A:0221` 的主路径。对于不带驱动器号的名称，标题仍显示 POSIX 路径。`dlg_dir_select` 返回原始文件名或带尾部 `/` 的目录名。`dlg_dir_select_oem` 实现来自 CompuData OEM 的 USER.99 格式。分支 `1A:039C` 和 `1A:03B0` 将 `[DIR]` 转换为 `DIR\`，将 `[-C-]` 转换为 `C:`。对于不带点的文件名，代码 `1A:03F9` 添加一个点。点搜索遵循 OEM 字符边界，如同地址 `1A:03E2` 处的 KERNEL.77 调用。如果没有选择或缓冲区不足，结果保留在内存中。隐藏文件属性对应于带点的名称，只读属性对应于常规文件上缺少写位。USER.515 到 `listbox_directory_oem` 应用 DOS FindFirst 属性过滤器，并且使用 `DDL_EXCLUSIVE` 保留至少设置了所请求位之一的条目。使用标志 `DDL_DRIVES`，行 `[-A-]` 及其他行根据应用程序传入的驱动器掩码形成。该调用返回最后一次插入的索引。POSIX 提供目录、隐藏和只读文件位。OEM 掩码比较两个空格填充的 DOS 字段 8.3。字符 `*` 填充其字段的其余部分，`?` 匹配单个字节，包括填充空格。可用单字节格式 8.3 表示的名称保留其 POSIX 拼写。OEM 调用在禁用重绘的情况下添加行。当容量耗尽时，已添加的行在 `LBN_ERRSPACE` 期间可供父级使用。完成后，USER 启用重绘并更新滚动条。`listbox_directory_oem_on_display` 立即通过传入的 DC 绘制客户区，如同地址 `1A:053D` 处的 CHECKREDRAW 调用。不带 DC 的变体将列表标记为 `WM_PAINT`。POSIX 读取错误以原始代码返回，在其之前添加的行保留在列表中。如果传入无效的 DC，重绘标记与已添加的行一起保留。调用 `listbox_directory_oem_with_wait_cursor` 接受光标句柄和帧输出函数。原始实现在 `1A:0476–048A` 处首次 DOS FindFirst 匹配后加载 `IDC_WAIT`（显示驱动程序资源 `0x7F02`），并在 `1A:0501–0508` 处恢复先前的光标，然后添加驱动器号、通知空间不足并重绘。USER 重复此顺序，包括读取和帧输出错误。清单仍包含驱动器到命名空间的自动映射、来自文件服务器的系统和归档属性、短别名和区域名称转换。[在 MS-DOS 中解析掩码 2](https://github.com/microsoft/MS-DOS/blob/main/v2.0/source/FCB.ASM#L88) · [与目录项比较](https://github.com/microsoft/MS-DOS/blob/main/v2.0/source/DIR.ASM#L261)

[SCROLLBAR 类](win-user/src/scrollbar.rs)创建水平和垂直控件。箭头、轨道、滑块拖动和导航键会向父窗口发送`WM_HSCROLL`或`WM_VSCROLL`。请求代码位于`wParam`，滑块位置位于`lParam`，控件句柄位于`Message::source_window`。按下滑块时，父窗口在鼠标捕获前会收到带有当前位置的初始`SB_THUMBTRACK`。如果释放滑块时指针已移动且其位置发生变化，父窗口会在鼠标被捕获期间收到`SB_THUMBTRACK`，然后在捕获释放后收到`SB_THUMBPOSITION`。拖动区域在左右方向超出滚动条8像素，在上下方向超出4像素。在该区域之外，滑块会返回原始像素位置，当指针返回时它继续移动。如果释放时位置未改变，`SB_THUMBPOSITION`就足够了。拖动期间，USER 使用操作`PATINVERT`以8×8的画笔在滚动条上绘制由交替像素构成的边框。应用程序在处理请求后自行更新滑块位置。范围由两个有符号32位边界设定。当设置了样式`WS_TABSTOP`时，单击单个控件会将键盘焦点移到该控件。按住箭头或轨道时，USER 将系统定时器`0xFFFE`设为200毫秒。处理程序`CONTSCROLL`收到`WM_SYSTIMER`，从`GetMessagePos`检查位置，并在指针位于按下部分时于50毫秒后请求重复。当指针返回原始按下区域时，请求会立即重复。释放箭头或轨道后，如果指针位于该区域内，窗口会收到`SB_ENDSCROLL`，其中`lParam`中包含1；如果在区域外释放，则收到0。LISTBOX 复用此机制并自行处理滚动请求。调整大小控件和普通窗口的滚动条仍保留在清单中。

[对话框模板](win-user/src/dialog_template.rs) 通过共享解析器从类型为 5 的 NE 资源中读取。解码器已在 CompuData OEM 的 87 个模板和 639 个控件上验证。它保留样式、坐标单位、资源名称或编号以及创建数据。[CreateDialog](win-user/src/dialog.rs) 使用支持的样式 `BUTTON`、`EDIT`、`STATIC`、`LISTBOX` 和 `SCROLLBAR`（类名或 OEM 代码 `0x84`）创建无模式窗口。坐标根据所选 GDI 字体缩放。创建子窗口后，调用 `WM_INITDIALOG`。如果创建失败，USER 释放已创建的窗口。

对于键盘输入，`IsDialogMessage`向控件请求`WM_GETDLGCODE`。Tab 和 Shift-Tab 遍历可用的停靠点`WS_TABSTOP`，箭头遍历组`WS_GROUP`。EDIT、LISTBOX 和 SCROLLBAR 自行处理箭头。移入 EDIT 时，对话框会选中所有文本。如果控件将这些键的处理留给对话框，Enter 和 Esc 会发送`WM_COMMAND`，其中包含`IDOK`和`IDCANCEL`。普通窗口可通过`set_dialog_navigation`使用相同的规则。`CheckRadioButton`在给定的32位标识符范围内选择一个单选按钮。

[`SetDlgItemInt` 和 `GetDlgItemInt`](win-user/src/dialog.rs) 使用控件文本和 `u32` 或 `i32` 的完整范围。有符号模式标志决定如何解释 32 位值。读取时，USER 跳过前导空格，对于外来后缀返回数字前缀并清除转换标志。溢出返回零并设置错误标志。原生有符号模式支持写入和读取 `i32::MIN`。

[窗口文本函数](win-user/src/windows.rs) 也为对话框控件服务。模板中的命名控件可以使用已注册的类。该类通过 `set_class_text_handlers` 设置读取和写入处理程序。原生读取返回借用的切片，写入接受不带 NUL 的切片。处理程序可以通过 `default_window_text` 和 `set_default_window_text` 访问标准存储。`GetWindowText` 将数据复制到带有终止 NUL 的缓冲区中，`GetWindowTextLength` 发送 `WM_GETTEXTLENGTH`。演示场景加载 NE 资源，创建自定义控件，并通过 EDIT 使用的相同函数读取数字。

[DialogBox 和 EndDialog](win-user/src/modal_dialog.rs) 使用相同的模板和 USER 队列。模态循环在创建窗口之前禁用所有者，如果创建失败则恢复其状态。运行期间，模态循环将对话框树之外可用窗口的重绘和输入传递给应用程序。此路由考虑可见性、启用状态和系统模态的边界。`EndDialog` 存储 32 位结果，包括来自 `WM_INITDIALOG` 的结果。即使所有者在 DialogBox 调用之前已被禁用，它也会启用所有者，然后隐藏对话框并激活可用的所有者。退出窗口过程后，循环销毁对话框并恢复保存的活动窗口和焦点。`WM_QUIT` 仍可供外部循环使用。演示对两种模式使用相同的 POSIX 适配器 `poll` 和通过 9P 的 Hercules 设备。其余类、对话框键和会话范围模态仍保留在清单中。

[BeginPaint 和 EndPaint](win-user/src/paint.rs)可通过`begin_paint_dc`和`end_paint`使用。第一次调用会按窗口类策略发出一个上下文，将其裁剪到可见更新区域并清除该区域。如果需要擦除背景，USER 会同步发送`WM_ERASEBKGND`，其中`wParam`中包含一个32位 DC 句柄。非零结果表示处理程序已擦除背景。如果窗口过程将消息传递给`DefWindowProc`，USER 会使用通过`set_class_background_brush`设置的画笔。图案锚定到客户区的原点。上下文设置和画笔本身会被保留。如果没有画笔，应用程序会收到`erase_background`。如果处理程序添加了新的更新区域，它会保留到下一次`WM_PAINT`。`EndPaint`验证这对调用，释放临时上下文或恢复永久上下文的可见区域。绘制前，如果更新区域与已绘制的插入符相交，USER 会移除该插入符。DC 释放后，`EndPaint`会考虑当前位置和闪烁阶段来恢复插入符。如果窗口在绘制期间被销毁，`EndPaint`可能会结束其会话。临时 DC 和私有 DC 会被释放。类 DC 保留其设置，其可见区域保持为空，直到为另一个窗口调用`GetDC`。下一次发放 DC 时也会释放已销毁窗口的剩余会话。

[窗口树查询](win-user/src/windows.rs) 在应用程序桌面内操作。`EnumWindows` 首先按列从左到右、从上到下遍历平铺窗口，然后遍历其他普通顶层窗口、最小化窗口、可见弹出窗口和隐藏弹出窗口。在组内，遍历从前窗口到后窗口。`EnumChildWindows` 按深度优先顺序遍历后代。两个函数都向回调传递一个有符号 32 位参数，并在其请求时停止。已移除的窗口被跳过；新窗口将在下一次遍历时出现。

客户机 `enum_session_windows` 向回调传递标识符 `SessionWindow` 和有符号 32 位参数。它通过 POSIX 和 9P 从 `/dev/usertoplevel` 读取顶层窗口的原始列表。服务器按正常位置的已发布坐标枚举平铺窗口。当坐标匹配时，对于同一组的其他窗口，应用共同的 Z 顺序。每个进程目前自行计算其平铺窗口的位置。回调之后，根据当前注册表检查下一个窗口是否存在。`Ok(false)` 表示在回调请求时停止，`Ok(true)` 表示完整遍历。[POSIX 适配器](programs/src/user_files/window_session.rs)

客户机 `enum_session_child_windows` 按深度优先顺序遍历已注册的树，包括来自其他进程的后代。对于每个父级，本地子级首先按 USER 顺序排列，然后来自其他进程的子级按 ID 升序排列。回调在调用应用程序的进程中执行。在下降之前，遍历读取当前子级，并跳过在被访问之前已移除的窗口。[POSIX 和 9P 适配器](programs/src/user_files/sent_messages.rs)

进程间`DialogBox`与`WS_CHILD`在创建消息之前注册结构关系。USER 将对话框相对于另一个进程窗口的客户区定位，并将本地绘制和鼠标命中测试限制在该区域内。通过 POSIX 和 9P 的`GetParent`返回 PID 和父 ID。该窗口不出现在顶层窗口列表中。当客户区被移动或调整大小时，9P 将最新的边界传递给子窗口。`DS_ABSALIGN`在创建时设置屏幕坐标。随后对话框存储相对于父窗口的偏移。硬件鼠标通过 9P 到达对话框的本地分支。命中测试考虑顶层窗口的捕获和重叠。Hercules 适配器允许进程通过 Sysmem 集合发送其结构子窗口的单色层。服务将该完整层与基础帧合成，并应用公共顶层窗口顺序。`session_dialog_box_on_hgc`适配器将普通绘制消息传递给本地 GDI，并在等待输入之前，从对话框的位图缓冲区发布已完成的层。关闭对话框会从图形服务中移除该层。适配器接受窗口坐标中的可选覆盖区域。透明区域让下层帧透过，覆盖区域内的黑色像素将其抹除。合成按祖先的掩码裁剪嵌套层。硬件鼠标考虑已发布窗口的掩码及其进程间祖先的掩码。指针捕获保持优先级。`WindowFromPoint`在形成候选列表时使用相同的掩码，并在每个候选者的进程中调用`WM_NCHITTEST`。重叠的进程间分支的位置决定了 9P 中子窗口的公共顺序。合成、鼠标和`WindowFromPoint`使用此顺序。`BringWindowToTop`发布已注册窗口的提升。`write_user_frame`发布在基础帧中绘制的子窗口区域。输出层考虑这些区域和分支顺序。`WindowFromPoint`按分支顺序合并本地和进程间窗口。USER 在其进程中检查候选者，并在`HTTRANSPARENT`或窗口拒绝后继续搜索。硬件鼠标按公共顺序在本地和进程间分支之间选择。如果该点被基础帧覆盖且 USER 已发布可用输入的边界，则本地子窗口参与。捕获保持优先级。如果显式选择的窗口返回`HTTRANSPARENT`且其本地分支不处理该事件，USER 通过`/dev/userwindow`报告拒绝。服务在该分支下继续搜索，并将原始事件传递给下一个候选者。[创建对话框](win-user/src/dialog.rs) · [POSIX 和 9P 适配器](programs/src/user_files/sent_messages.rs)

[`SetProp`, `GetProp`, `RemoveProp` 和 `EnumProps`](win-user/src/properties.rs) 使用 32 位应用程序值。一个 USER 实例的窗口共享 32 个属性槽。最多 255 字节的名称根据 OEM 规则进行不区分大小写的比较。数字原子等价于形式为 `#42` 的名称。与类一样，十进制数字根据 KERNEL 规则累积在一个 16 位字中。例如，`#65578` 引用原子 `42`。显式传递的 32 位原子会被完整检查。遍历保持插入顺序并返回最后一个处理程序结果。在 CompuData OEM 中，在 `01:0B70` 中调用处理程序后，循环恢复计数器并继续遍历，即使结果为零。`enum_props_oem` 服务于这一行为。通过 `01:0B57–0B6C`，OEM 将回调接收到的同一属性值字传递给 `KERNEL.72 GetAtomName`。客户机 `enum_window_props_compudata` 重现此调用。数字原子格式化为 `#номер`，字符串原子通过 POSIX 和 9P 解析。零、缺失的字符串原子或超出原子范围的值会产生空名称。回调接收原始的 32 位值。变体 `enum_props_oem` 和 `enum_props` 传递存储的属性名称。根据 SDK 指南 1.03，`enum_props` 在零处停止。所有变体在重入时跳过已删除的记录，并将新记录推迟到下一次遍历。属性在 `WM_DESTROY` 期间可用。处理后，USER 释放记录，应用程序负责值所引用的数据。在客户机操作系统中，`find_window_property_atom` 通过 POSIX 和 9P 查找活动字符串原子。一个标识符对所有存储此名称的窗口有效。删除最后一个引用会关闭按标识符的访问，注册消息或交换格式会保持同一原子直到图形会话结束。即使其窗口在首次查找之前终止，只要另一个窗口持有该名称，首次拼写就会被保留。OEM KERNEL.68 从地址 `01:40E9` 处的 `DS:[0008]` 读取表指针。KERNEL.70 通过 `01:4269–426D` 写入原始名称字节，`01:4272–427C` 从记录偏移量获取标识符。OEM USER 将自动数据段 28 标记为共享。条目 24–26、118、145 和 146 使用此段。在客户机操作系统中，标识符由图形服务分配。当窗口被销毁时，OEM USER.521 通过 `01:0B87` 调用特殊的属性遍历，该遍历将带有从 `0x8000` 到 `0x8100`（含）的原子的属性值传递给 `KERNEL.7 LocalFree`；此遍历中没有 `DeleteAtom` 调用。名称引用的本机释放仍属于会话策略，保留的 OEM 描述符的处理记录在清单中。[POSIX 客户端](programs/src/user_files.rs) · [Microsoft NE 格式](https://github.com/qb40/exe-format#readme)

[窗口和类字段](win-user/src/windows/metadata.rs)支持可索引内存。`GCW_HINSTANCE`（−16）和`GWW_HINSTANCE`（−6）存储独立的32位应用程序标识符。`register_class_fields`在创建第一个窗口之前设置类实例、样式、图标、光标、背景、菜单资源以及额外字段的大小。`create_window_with_instance`在`WM_NCCREATE`之前传递窗口实例，并将原始值保存在`window_creation`中。通过`set_class_word`或`set_window_word`写入会返回相应字段的先前值。NE 和 9P 客户机加载器仍通过标识符验证模块和进程。`get_class_long_value`使用来自 SDK 的索引。索引`GCL_MENUNAME`（−8）返回资源编号或名称，`GCL_WNDPROC`（−24）返回当前类过程，非负偏移从类额外区域读取四个字节。`get_class_long`返回数值字段。带零的`set_class_long`清除数值选择器并返回先前的 ID。类型化`replace_class_menu_name`替换或清除任何选择器并返回先前的选择器。先前的名称被复制到调用者的缓冲区中，不带终止零。缓冲区容量不足时，先前的选择器保持有效。后续窗口通过类加载器按新选择器加载菜单。如果不存在加载器，则创建窗口时不带菜单。对于显式打开的 NE 模块，`set_class_menu_resource`可用。在显式加载时，读取资源后，选择器随原型一起被替换。已创建的窗口保留其菜单。`register_class_with_extra`为类分配最多64字节，并为每个窗口单独分配最多64字节。通过`set_class_word`写入`GCW_CBCLSEXTRA`和`GCW_CBWNDEXTRA`时适用相同的限制。当类区域缩小时，被移除的字节被清零。写入后创建的窗口接收新的窗口区域大小。已注册类和内置类使用公共路径读写 SDK 字段。对于类字段，本机`Word`和`Long`使用单一选择器处理程序。系统类缺少菜单会产生数值结果0。本机`Word`和`Long`在给定偏移处读写四个字节，即使该偏移未对齐。常规注册为每个窗口保留四个字节，`window_data`访问偏移0。内置类的菜单和过程也可通过类型化操作`GetClassLong`和`SetClassLong`获得。更改存储在当前任务的 USER 中，并在其终止时重置。窗口在创建时继承类过程。`set_window_procedure`为单个窗口替换它，`set_class_procedure`为未来窗口更改过程。`CallWindowProc`允许从新过程调用先前的过程。索引`GWW_HWNDTEXT`（−10）产生本地32位头部描述符。`create_caption`创建块，`caption_text`读取它，`set_window_word`替换窗口块并返回先前的描述符。零清除头部。交换后，如果先前的块不再被窗口使用，应用程序可以通过调用`free_caption`释放它。正常的文本更改在没有其他窗口使用此描述符时释放先前的块。在 9P 中，头部字节被发布。通过`set_window_word`写入`GWW_HWNDPARENT`替换普通窗口的本地结构父级或弹出窗口的所有者。零移除链接。普通窗口在 9P 中保留其屏幕矩形和标识符。客户端验证新边缘并在本地更改之前发布它。当父级更改时，平铺释放其在布局中的位置。最小化和全屏窗口恢复保存的正常边界。输入法转换弹出窗口在保持其角色的同时更改所有者。活动模态窗口的链接可以被替换。EndDialog 启用并激活当前所有者。退出 DialogBox 循环后，输入分辨率恢复为打开时保存的所有者。数值写入接受本地描述符。对于普通窗口，`set_session_window_parent`还接受另一进程的 PID 和父 ID。应用程序在其位图中绘制子窗口并通过`publish_child_surface`发布它。服务将表面裁剪到父级边界，并沿共享树路由输入。类型化写入还会在进程之间更改弹出窗口的所有者。它仍然是顶层窗口。父级查询在其注册有效时返回新所有者。9P 注册表沿结构父级和所有者链检查循环，传输所有者的最新可见性状态，并报告其销毁。Hercules 适配器通过 DialogBox 调用找到表面，并从当前父级获取裁剪区域。`get_window_long_value`将`GWL_WNDPROC`（−4）和`DWL_DLGPROC`作为类型化过程读取。`GWL_STYLE`将当前窗口状态与类样式、裁剪标志和对话框模板位组合。对于滚动条，它返回方向和原始对齐方式。读取标志`WS_CLIPSIBLINGS`和`WS_CLIPCHILDREN`保留 SDK 值。`set_window_long_value`在相同索引处交换类型化过程。通过`GWL_STYLE`还可以更改裁剪标志、类和模板位、系统菜单、输入可用性以及 EDIT 和 SCROLLBAR 样式。写入`WS_DISABLED`在没有`WM_ENABLE`的情况下释放不可用输入。写入`WS_VISIBLE`验证新几何形状，然后在没有`WM_SHOWWINDOW`的情况下更新可见性、布局和 9P 会话。如果验证失败，则保留先前的框架和可见性。写入`WS_ICONIC`在`IsIconic`中以及`IsWindowVisible`的本地和远程验证中立即可见。它保留当前窗口边界和布局。最小化和还原命令在几何形状更改时更新同一位。写入`WS_CHILD`和`WS_POPUP`保留屏幕矩形，并更改与父级或所有者的共享链接的角色。当两个位都被清除时，`GetParent`隐藏链接，直到下一次类型更改。9P 注册表在单个操作中更新角色，并移除先前的子层。如果设置了相应标志，`SBS_SIZEBOX`控件对齐到原始矩形的角落。单击向父级发送`SC_SIZE | HTGROWBOX`，双击发送`SC_ZOOM | HTGROWBOX`。通过`GWL_STYLE`更改模式会保留滚动条的范围和位置。绘制期间裁剪标志的应用以及其余样式转换记录在清单中。

已注册类的字段`GCW_STYLE`存储所有32位。同时具有`CS_OWNDC`和`CS_CLASSDC`时，每个窗口获得自己的绘制上下文。这就是 CompuData OEM 在地址`01:35F1`和`01:35FF`处的检查顺序。`set_class_word`完整返回先前的字段。样式更改后，下一次`GetDC`使用新模式。在 OEM 中，来自`01:02BA`的调用在创建窗口时保留 DC：私有 DC 仅对使用`CS_OWNDC`创建的窗口可用，而类上下文在第一个窗口以模式`CS_CLASSDC`创建后对其窗口可用。在 DCPU-32中，创建时考虑保留，而 GDI 对象本身在首次请求时创建。先前发出的 DC 按句柄和所有者释放。在 OEM 注册表中，ScrollBar 类获得0x000B（`04:10BA`），ListBox 获得0x0008（`04:0FD8`）。USER 在选择双击以及调整大小后重绘时使用此字段。

对于 USER 自身创建的窗口，`GetClassName`返回原子名称：弹出菜单为`#32768`，桌面为`#32769`，图标标签为`#32772`。在 CompuData OEM 中，它们的创建分别使用来自`02:0493`、`04:009A`和`09:0AE1`的原子。对于这三个类，`GetClassWord(GCW_STYLE)`分别返回`0x0080`（`04:0C9C`）、`0x000B`（`04:0C57`）和`0x0003`（`04:1024`）。注册这些类时，OEM 将结构清零，并将类和窗口额外内存的大小保留为零。DCPU-32对两个大小都返回零，并拒绝访问窗口额外内存中偏移0处。当菜单打开时，USER 在 9P 会话中将其类与窗口一起发布。应用程序可以通过`FindWindow`按原子`0x8000`找到打开的菜单。

与标准类进行对话框会通过`GetClassName`返回名称`#32770`。在 OEM 中，模板中的空类名对应原子`0x8002`（`0D:0218`），注册时已为其设置`CS_DBLCLKS`（`04:0D35`、`04:0D54`）。本地搜索和 9P 会话中的搜索也接受原生别名`Dialog`。

在 CompuData OEM 中，`RegisterClass`存储菜单选择器并复制字符串名称（`07:005C–00AC`）。注册时，调用`07:00B8`访问`KERNEL.47`（`GetModuleHandle`），`07:00BD`将结果存储在类字段中。创建窗口时，`USER`将类实例和选择器传递给`LoadMenu`（`01:0391–03AC`，序号150）。在 DCPU-32中，`register_class_with_module_menu`存储选择器的副本。在创建合适的窗口之前，USER 将当前类实例和选择器传递给加载器。如果资源不存在，则创建窗口时不带菜单。应用程序可以通过 POSIX/9P 读取 NE，如`user-demo`中所述。对于已打开的模块，`register_class_fields`还支持预加载原型。实例到模块的系统映射仍是操作系统加载器的任务。

`create_popup_window` 在树中单独设置弹出窗口的所有者，与父窗口分开。销毁所有者会销毁其弹出窗口。`AnyPopup` 检查应用程序的可见弹出窗口。本地 `FindWindow` 按 `EnumWindows` 的顺序按类和当前文本搜索顶层窗口，包括隐藏窗口。当给出标题时，如果类提供了读取处理程序，则调用窗口的读取处理程序。如果省略标题，则不需要读取。`ChildWindowFromPoint` 接受父窗口的客户区坐标，搜索直接可见且启用的子窗口，如果没有这样的窗口则返回父窗口。

`IsTwoByteCharPrefix` 和 `SysHasKanji` 使用键盘配置文件中的两个初始字节范围。CompuData 驱动程序的所有 12 都返回成对值 `FF FE`，因此标准配置文件没有此类前缀。适配器可以通过 `set_oem_lead_bytes` 传递不同的配置文件。本地搜索在比较标题时会考虑字符的两个字节。[键盘配置文件与比较](win-user/src/oem_text.rs)

客户机 `find_session_window` 通过 POSIX 和 9P 从共享注册表 `/dev/userfind` 遍历候选窗口。如果省略类或标题，则匹配任意值。类名比较时会考虑 OEM 注册规则。当给出标题时，USER 在比较源文本时会考虑调用进程的键盘配置文件前缀范围。普通标题来自注册表，而另一个进程中的自定义处理程序通过 `/dev/usersend` 响应。此类窗口的所有者必须服务 `SentMessageSource`。返回共享 Z 序中的第一个匹配项。[POSIX 适配器](programs/src/user_files/window_session.rs)

对于注册和查找，可以从1向`0xbfff`传递`ClassSelector::IntegerAtom`。字符串`#65538`和原子`2`给出同一个类`#2`，因为 OEM 在16位字中累加十进制值。在查找期间，字符串形式`#`、`#0`、`#65536`和`#49152`会移除类过滤器。KERNEL.69对这些名称返回零（`01:418D–41BF`），而 USER.50在比较类之前检查此值（`07:011D`）。显式参数`IntegerAtom`按32位标识符检查。`FindWindow`从大小为255字节且带 NUL 的缓冲区中取请求的前127字节以及窗口文本的最多254字节。普通窗口最多存储254字节的标题。如果标题长于96字节，客户机查找会通过 POSIX 和 9P 从窗口所有者处读取它。在本地 USER 中以及通过 9P，未知的字符串类名会移除类过滤器，就像 OEM 中的零结果`FindAtom`一样。已知类但没有窗口以及有效的数字原子会保留过滤器。9P 服务在注册时以及`fork`之后发布继承类时接收类列表。在 OEM 中，`FindWindow`通过重定位`07:01DE`调用 KERNEL.69，而`RegisterWindowMessage`和`RegisterClipboardFormat`通过`01:30EF`和`17:03BD`调用 KERNEL.70。通过 9P 查找会考虑已注册的消息和交换格式，包括长度为255字节的名称。调用 USER 的窗口属性名称也会保留类过滤器：OEM `SetProp`通过`01:0A7B`调用 KERNEL.70，而`RemoveProp`通过`01:0AF6`调用 KERNEL.71。只要此 USER 至少有一个窗口存储该属性，`FindWindow`就会查找的正是这个类。删除最后一个属性或销毁其窗口会在该名称没有其他所有者时释放它。客户机 USER 在 9P 会话中发布对字符串属性名称的引用。在`fork`之后，替换继承属性的值会以子进程的注册发布该名称。在从其他进程查找期间，名称会被考虑，直到最后一个引用被删除。服务还会在窗口被删除或进程终止时释放引用。KERNEL 字符串原子的完整表继续运行。[类实现](win-user/src/windows.rs) · [POSIX 适配器](programs/src/user_files/window_session.rs)

[CloseWindow、OpenIcon 和 IsIconic](win-user/src/iconic.rs) 管理最小化窗口。`CloseWindow` 将普通窗口放置在桌面下部区域，并隐藏其子窗口和拥有的弹出窗口，直到恢复。对于弹出窗口，`CloseWindow` 隐藏窗口本身。`OpenIcon` 和对图标的普通双击会将窗口返回到列中或返回到空闲窗口的已保存边界。Shift 双击会将其扩展为全屏。两次点击都会考虑对 `WM_QUERYOPEN` 的响应。USER 将模式（`SIZEICONIC`、`SIZENORMAL` 或 `SIZEFULLSCREEN`）传递给 `WM_SIZE`，完整尺寸可在 `Message::client_point` 中获得。标准处理程序将 `SC_CLOSE` 路由到 `CloseWindow`，并通过 `SC_ICON` 切换状态。

在将`WM_ERASEBKGND`投递到最小化窗口之前，USER 会在来自`wParam`的 DC 上重置`(0, 0)`中的画刷原点。`BeginPaint`以及带擦除的更新区域请求会使用此路径，使用 GDI 的显式分派也会使用它。窗口恢复后，正常擦除会保留画刷原点。

[`ShowWindowMode`](win-user/src/iconic.rs)设置子窗口或弹出窗口的隐藏、正常显示、不激活显示、最小化、图标位置选择和全屏模式。`show_window_mode`返回先前的可见性标志。`Swap`在可见普通窗口的位置打开隐藏窗口，并将被替换的窗口最小化为图标。在全屏模式下，交换期间它会传递给传入窗口。在全屏模式下，普通窗口占据桌面并接收带`SIZEFULLSCREEN`的`WM_SIZE`。其余展开的普通窗口在 USER 隐藏它们时接收`SIZEZOOMHIDE`，在再次显示它们时接收`SIZEZOOMSHOW`。在`Message::client_point`中，会传递它们32位客户区大小。`SC_ZOOM`命令切换全屏模式。

[`ShowWindowMode::Column`](win-user/src/tiling.rs) 将窗口包含在布局中。`Numbered` 向指定列添加一行，`Rightmost` 向最后一列添加一行，`NewRightmost` 在右侧创建一列。插入时，USER 分割相邻区域，在关闭或最小化时将释放的空间给予其邻居。`OpenIcon` 选择图标左边缘上方的列，在列边界处选择右侧的列。应用程序也可以创建具有自由坐标的普通窗口。

在列中或全屏打开隐藏窗口时，USER 在本地转换中更改顺序和可见性。使用屏幕 DC 调用会在发布前更新其裁剪区域。然后 USER 通过 POSIX 和 9P 发送顶层窗口的完成快照。快照立即包含鼠标的新边界和提升标志。[窗口发布](win-user/src/windows.rs)

在 `SC_SIZE` 上，平铺会更改行或列的共享边界。工作区的外边缘是固定的。如果最近的邻居缺少空间，USER 会均分受影响的列，并在考虑当前高度的情况下重新分配行。阈值 78×17 像素源自 CDMAGDA 显示器的标题和框架位图。对于已存在的较小尺寸平铺，其当前最小值保持不变。USER 在发送 `WM_MOVE` 和 `WM_SIZE` 之前应用所有受影响的矩形。

具有来自另一个进程的所有者的模态对话框通过 `session_dialog_box` 打开。适配器读取所有者的客户区原点，并通过 POSIX 和 9P 同步更改其状态。在创建错误或循环中断时，恢复先前状态。`EndDialog` 在隐藏对话框之前包含所有者。`GetParent` 在模态循环期间返回远程所有者的 PID 和 ID。此关系不会将对话框添加到子窗口树中。关闭或取消后，所有者进程的 USER 恢复可用的激活和已保存的焦点。如果会话已具有系统模态，对话框会临时承担它，并在恢复输入之前将其返回给先前的窗口。该返回在对话框保持系统模态期间适用，并保留更新的分配。在显式 `DestroyWindow` 时，服务器在移除对话框注册的同时返回模态，然后对话框循环恢复所有者的状态。当对话框进程退出时，图形服务将模态返回给存活的前任。所有者的 USER 通过 `/dev/usersend` 接收通知，启用窗口，并在控件仍然可用且会话模态允许时恢复已保存的焦点。[适配器](programs/src/user_files/sent_messages.rs)

<a id="границы-api"></a>

<a id="api-boundaries"></a>

## API 边界

`session_window_from_point` 为整个会话实现 `WindowFromPoint`。通过 POSIX 和 9P，客户端按重叠顺序接收该点下的可见窗口。所有者进程的 USER 检查子窗口并调用 `WM_NCHITTEST`。如果处理程序返回 `HTTRANSPARENT`，则在此窗口下继续搜索，包括在另一个进程中。根据 OEM 规则，禁用的子窗口连同其树一起被跳过。禁用的顶层窗口仍然重叠其下方的窗口，硬件鼠标处理程序会抑制传递。在系统模态下，被阻止的可见窗口在进程内以及 9P 会话的进程之间保留其命中区域。USER 在此窗口处停止遍历，直到调用 `WM_NCHITTEST`。模态窗口的成员资格由子窗口树确定。普通弹出窗口在激活时获得模态。服务菜单窗口在跟踪期间代表所有者行事。对于活动的嵌套子对话框，USER 保留通过其祖先的通道。如果屏幕内该点下没有窗口，请求返回桌面标识符。[客户端实现](programs/src/user_files/sent_messages.rs)

会话`SetDoubleClickTime`和`GetDoubleClickTime`通过 POSIX 和 9P 以32位毫秒设置双击间隔。零会恢复为500毫秒。在硬件按下时，适配器会为新配对更新该值。已启动配对的截止时间保持不变。按钮释放后，如果第二次按下及时到达、位于同一窗口内且处于第一次按下周围8×4屏幕像素区域内，USER 会将其转换为`WM_*BUTTONDBLCLK`。对于应用程序类，此行为包括`set_class_double_clicks`。列表、滚动条和最小化窗口默认支持它。合成输入可以使用 USER 实例的本地设置。[POSIX 适配器](programs/src/user_files/window_session.rs) · [识别](win-user/src/messages.rs)

`SetCaretBlinkTime` 和 `GetCaretBlinkTime` 通过 `/dev/usercaretblink` 使用共享设置。OEM 调用在返回之前将发布的间隔应用于调用进程的插入符。如果插入符属于另一个进程，新的版本号会通过 POSIX `poll` 唤醒它，所有者在处理通知时重新武装定时器。在 CompuData 配置文件中，新设置会清除待处理事件，并在从发布标记开始的 tick 网格上重新武装系统定时器。如果标记已被处理，USER 使用当前时钟样本。重新读取相同版本会保留截止时间。值零被读取为零，并设置所选配置文件的一个 tick。

CompuData 插入符占用系统定时器槽 `WM_SYSTIMER`，标识符为 `u32::MAX`。时钟将槽标记为就绪，相位在 `DispatchMessage` 上改变。在检索消息之前的多次到期会合并为单个事件。USER 队列在就绪定时器之前传递已发布消息、输入和重绘。所有者的更改和插入符的销毁会释放该槽。[POSIX 适配器](programs/src/user_files/window_session.rs) · [插入符定时器](win-user/src/caret.rs)

`CreateCaret` 通过 `/dev/usercaret` 将窗口指定为唯一所有者。在快照 `/dev/usercaretblink` 中收到所有者更改后，先前的进程删除本地插入符并将其区域标记为重绘。OEM `CreateCaret` 在所有者被替换时保留共享坐标，对于零宽度或高度，采用相应的框架度量。新所有者也会从先前位置的隐藏插入符开始。`SetCaretPos` 和整个窗口的滚动会发布移动。客户机适配器 `get_session_caret_pos` 即使在插入符被释放后也会读取坐标。本地 `User::get_caret_pos` 返回活动插入符的坐标。[9P 注册表](user/src/session_windows.rs) · [本地插入符](win-user/src/caret.rs) · [POSIX 适配器](programs/src/user_files/window_session.rs)

[`GetKeyState`](win-user/src/messages.rs) 将有符号虚拟键状态字节扩展为 `i32`。负值表示按下，低位在每次从释放状态到按下状态的转换时翻转。自动重复会保留此位。USER 在处理 `post_key` 和 `post_mouse` 时更新表，包括在 `SwapMouseButton` 之后的逻辑按钮。窗口过程看到已处理的状态，应用程序发送的消息本身不会更改表。OEM Ctrl 和 Alt 工作字节（`USER.342` 和 `USER.343`）可通过 `get_session_modifier_scans` 获得。图形服务在路由之前将它们在硬件输入时写入，因此通过 POSIX 和 9P 的共享快照不依赖于消息被传递到哪个窗口。本地 `control_key_scan` 和 `alt_key_scan` 反映 USER 实例接受的输入。

[`WaitMessage`、`GetMessagePos` 和 `GetMessageTime`](win-user/src/messages.rs) 使用 USER 队列和输入适配器时钟。等待会对新消息、定时器和重绘请求作出反应。读取队列会将当前事件标记为已见，即使消息仍留在队列中。成功的 `GetMessage` 和 `PeekMessage` 保留返回消息的时间和屏幕坐标。坐标作为两个 32 位分量 `Point` 返回。`WM_QUIT` 保留发布时刻标记，并从模态循环传递到外部循环。`Message.time` 包含 POSIX `CLOCK_MONOTONIC` 的毫秒数对 2³² 取模，而 `Message.time_us` — 以微秒为单位的原始标记。CompuData 配置文件在事件发生时从会话 tick 计算 `GetMessageTime`。如同 OEM USER.120（`01:2F77` → `01:5249`），结果等于 tick 的低 16 位乘以 55 毫秒。`User::new` 配置文件返回值 `Message.time`。

`MessageFilter::from_oem_bounds` 延续 `GetMessage` 和 `PeekMessage` 对于零上界的规则，将其替换为 `u32::MAX`。正常范围包括两个边界。如果下界高于上界，过滤器接受严格低于上界或严格高于下界的 ID。对于精确消息搜索，`0` 可以直接设置原生范围 `Some((0, 0))`。

`MessageFilter::application_messages` 对应于 OEM 中的特殊窗口选择器 `1`。过滤器接受没有窗口的记录，包括来自 9P 的应用程序消息和没有窗口的定时器。带有 `WindowHandle::DESKTOP` 的原生过滤器选择桌面及其子窗口的消息。

`peek_message_checked` 和 `get_message_checked` 按 OEM 规则检查选择器。被销毁的窗口产生 `InvalidWindow`，而队列被保留。阻塞变体在唤醒后重复检查。在首次读取 `WM_QUIT` 之后，两个已检查函数都保留原始完成码，并在后续发布之前返回它。在 OEM 中，`01:58C4` 分支合成一条消息，并保留先前读取记录的时间和位置。正常的原生 `PeekMessage` 和 `GetMessage` 即使在过滤窗口被销毁后仍继续投递 `WM_QUIT`，并且在带移除读取时清除标志。读取时首先在应用程序消息（包括通过 9P 接收的消息）中搜索合适的记录。然后搜索合适的本地输入事件。在应用程序发布耗尽后，`WM_QUIT` 优先于输入。OEM 通过 `01:589C` 搜索发布，然后通过 `01:28A6` 处理硬件队列。

`SetFocus` 通过 POSIX 和 `/dev/userfocus` 发布窗口标识符。`set_session_focus` 方法从更改焦点的同一交换中获取先前的 PID 和窗口 ID。9P 服务验证该窗口属于该进程。焦点移除应用于特定窗口，因此来自先前所有者的延迟请求会保留新焦点并返回空响应。当窗口被销毁且进程终止时，服务删除该记录。原生会话 `GetFocus`（`get_session_focus`）读取同一记录并返回一对 32 位 PID 和窗口 ID。`User::get_focus` 方法返回本地句柄。`get_session_capture` 类似地从 `/dev/usercapture` 读取当前捕获所有者。焦点记录决定键盘扫描码的接收者。在本地窗口更改时，`WM_KILLFOCUS` 在记录更改之前执行，`WM_SETFOCUS` 在之后执行。这对应于 OEM 调用 `01:2D50` 和 `01:2D74` 相对于记录 `01:2D60` 的顺序。在 `WM_KILLFOCUS` 之后，先前的顶层窗口接收 `WM_NCACTIVATE(0)` 和 `WM_ACTIVATE(0)`。然后 USER 发布新焦点。如果先前的窗口同意停用，USER 在 `WM_SETFOCUS` 之前向新的顶层窗口发送 `WM_NCACTIVATE(1)` 和 `WM_ACTIVATE(1)`。先前窗口对 `WM_NCACTIVATE` 的零响应保留激活并允许键盘焦点更改。初始化期间隐藏的对话框可以在激活之前将焦点分配给其控件。如果处理程序完成嵌套焦点更改，外部调用会保留其结果。当模态对话框关闭时，单独保存的焦点和活动窗口会被恢复。进程间通知和额外的 OEM 激活效果继续运行。[POSIX 适配器](programs/src/user_files/window_session.rs) · [窗口服务](user/src/ninep/graphics.rs)

`/dev/userkbd` 接受来自三个 32 位小端字段的记录：虚拟键、带释放位的扫描码，以及 Shift/Ctrl 掩码。由打开的 Hercules 的所有者写入。服务器添加接收方 PID、焦点窗口的标识符，以及以微秒为单位的 64 位单调时间戳。用于读取的键盘记录和鼠标记录各占 28 字节。服务器每个会话最多存储 30 条输入记录。同一窗口的相邻相同按键会递增第一条记录的计数器，如同 OEM `01:537C–5383` 中那样。USER 将此计数器带入 `lParam` 的低 16 位，保留第一条记录的时间。在硬件记录中，服务存储事件发生前 Ctrl 和 Alt 的状态。USER 用它来对普通消息和系统消息以及焦点变化后的 Alt 上下文位进行分类。服务还存储物理扫描码的先前状态。`lParam` 的位 30 在焦点变化期间保留此状态。合并重复项时，USER 使用第一条记录的位。`GetKeyState` 的本地状态在其自身事件被投递时更新。在已满队列中需要新记录的事件会收到 `EAGAIN`，延迟的鼠标移动除外。客户端仅通过 POSIX 和 9P 读取自己的记录，并将其传递给 USER 的标准键盘处理。SDL3 中的 Hercules 窗口按照 US 布局接受主键的物理位置，并通过 DCPU-32 板的单独寄存器传递按下和释放。中断唤醒 POSIX 服务，该服务请求图形服务读取寄存器并将事件放入同一个 9P 队列。在运行中的窗口里，Enter 和 Escape 被传递给客户机；窗口可通过系统按钮关闭。键盘和鼠标共享一个包含 30 条记录的队列，USER 通过 `/dev/userinput` 读取。服务将鼠标路由到持有捕获的进程，当指针空闲时，路由到光标下最顶层可见窗口的进程。在已发布区域之外，输入发送给屏幕的所有者。`/dev/usertoplevel` 在单个快照中传达顺序和边界。所选进程中的 USER 确定子窗口、框架或客户区。OEM 中的 `SetCapture`（`01:2F51`）从共享记录返回先前的所有者。原生 `set_session_capture` 通过 `/dev/usercapture` 更改所有者，并从同一交换中获取先前的 PID 和窗口 ID。方法 `set_capture` 返回本地句柄。服务验证窗口所有者，并在窗口被销毁或其进程终止时释放捕获。来自先前所有者的延迟 `ReleaseCapture` 会保留新的捕获。释放活动捕获会将 `WM_MOUSEMOVE` 放入当前点下窗口的队列中。在 OEM 中，分支 `01:273A` 设置移动标志，处理程序 `01:53C7` 从 `55AA/55AC` 读取坐标。每个读取样本都包含接收方的活动捕获，以便 USER 在路由前重置其过期记录。相邻移动会被合并。溢出时，保留最后一次移动。它在空间释放后变为可用。关闭屏幕并终止其所有者会重置延迟的移动。当不同进程的顶层窗口重叠时，USER 检查顶层候选的本地分支。如果其 `WM_NCHITTEST` 返回 `HTTRANSPARENT` 且该分支中没有其他目标，服务将原始事件提供给下一个窗口。拒绝的进程不会为该事件更新按钮状态、本地重排和点击历史。禁用的顶层窗口占据其区域。通过宿主布局的文本输入保持运行。[键盘处理](win-user/src/messages.rs) · [会话队列](user/src/session_input.rs)

`post_sys_error`（USER.322）将 `WM_SYSTEMERROR`（`0x0017`）放入窗口或应用程序的普通队列。错误码占据 `wParam` 的全部 32 位，且 `lParam` 为零。即使队列已满，该调用也返回 `true`，如同 OEM 中那样。OEM 初始化失败时，`InitApp` 将此处理程序连同代码 `8`（`01:3098`）传递给 `EnumWindows`。在 DCPU-32 中，应用程序首次注册期间注册表耗尽会导致 `ENOSPC`，并通过普通 9P 队列向每个已发布的顶层窗口广播。图形服务在注册失败的事实时形成该消息。NE 重定位 `InitApp` 将 `01:3044` 绑定到 `KERNEL.38 SetTaskSignalProc`，将 `01:305A/3070` 绑定到 `KERNEL.67 SetResourceHandler`。终止时的处理程序 `SIGNALPROC` 调用 `USER.410` 销毁窗口，并调用 `USER.411` 清理模块最后一个实例的类。在 DCPU-32 中，类的共享所有权限于进程。原生任务终止会在 9P 服务中释放其类，并将其 GDI 上下文标记为删除，直到槽位被重用。退出事件和 POSIX 服务中成功的 `exec` 会撤销该进程剩余的记录。

`init_app`（USER.5）在首次调用时将队列容量设置为八条记录，并在会话连接时通过 POSIX 和 9P 获取桌面标识符。如果注册失败，可以重复调用。重复启动保留消息和当前队列限制。初始化后的 `user-demo` 为其检查显式地将队列增加到 64 条记录。任务的信号处理程序和 OEM 紧急广播保留在清单中。

正常终止时，`user-demo` 调用 `destroy_task_windows`。此操作对应于 `SIGNALPROC`（USER.314）中的窗口清理分支以及 USER.410/321 的遍历。USER 获取当前实例顶层窗口的快照，并通过 `DestroyWindow` 销毁它们，包括子窗口和窗口拥有的弹出窗口。如果通过 9P 释放窗口失败，遍历继续，调用返回第一个错误。当进程退出时，POSIX 服务器清理会话的剩余记录。

`terminate_task_windows` 为当前 USER 实例实现两遍 OEM 变体。首先它将窗口过程替换为 `DefWindowProc` 并移除显示过程，包括子窗口的显示过程。然后执行窗口的普通销毁。如果释放会话记录失败，窗口保留 `DefWindowProc` 直到重试。`destroy_task_windows` 在正常退出时使用，此时应用程序的过程可用。

OEM `DispatchMessage` 在将消息投递给窗口过程之前调用 `WH_CALLWNDPROC`。如果 `WM_TIMER` 或 `WM_SYSTIMER` 有定时器过程，USER 直接调用它。传入的标量 9P 调用在传递给事件处理程序或等待对另一个同步调用的响应时，使用所有者的屏幕 DC。

应用程序可以设置窗口计时器，或在没有窗口的情况下获取计时器标识符。普通计时器创建`WM_TIMER`，系统计时器创建`WM_SYSTIMER`。它们有各自的标识符，并共享一个池，其中有两个额外的槽位用于系统计时器。在客户机操作系统中，9P 服务通过`/dev/usertimerctl`分配18个槽位；普通计时器占用前16个。USER 将截止时间和过程存储在所属进程中。`DispatchMessage`使用计时器标识符和消息时间调用计时器过程。在`fork`之后，子进程在访问池时丢弃继承的计时器，并跳过先前投递的关于父进程计时器的消息。多个错过的周期合并为一个事件。[会话池](user/src/session_timers.rs) · [POSIX 适配器](programs/src/user_files/window_session.rs)

`user-demo`通过`User::new_with_oem_timing`选择 CompuData 配置文件。在其中，`GetTimerResolution`返回54 925 µs，如同`SYSTEM.DRV`中的`InquireSystem(0, 0)`（SYSTEM.1，`01:0006`）。以微秒为单位的间隔除以时间片。如果余数达到时间片的一半（向下取整），则商加一（`USER.01:521C`）。结果为零时替换为一个滴答（`01:50AE`）。窗口计时器、系统计时器和脱字符使用来自客户机单调原点的同一网格。POSIX `poll`获取向上舍入到毫秒的最近截止时间。`User::new`为现有原生调用保留1 ms 的时间片。[计时器调度](win-user/src/messages.rs)

在 CompuData 配置文件中，`GetTickCount` 返回自会话开始以来共享滴答数对 2³² 取模。`synchronize_session_timer` 通过 9P 连同新的时钟样本获取原点。后续 POSIX 样本在同一网格上更新计数器。OEM `GetCurrentTime`（USER.15）返回计数器低 16 位乘以 55 ms 的舍入量子。方法 `get_oem_current_time` 保留此回绕。自由函数 `get_current_time` 保留读取单调毫秒的原生契约。[会话适配器](programs/src/user_files/window_session.rs) · [USER 计数器](win-user/src/messages.rs)

`SetTimer2` 返回一个 32 位对象 `TimerSlot`，其索引从 0 到 17。其在 OEM 表中的偏移计算为 `0x4eef + индекс × 16`。原生投递 ID 仍是窗口定时器的参数，或者对于无窗口定时器等于索引加一。OEM 条目 `set_timer_oem` 按定时器类别服务于 `SetTimer` 和 `SetSystemTimer`。它返回槽位偏移，或在池耗尽时返回零。对于无窗口的 OEM 定时器，同一偏移被传递给 `wParam` 并在重新安装时被接受。使用相同键重新安装使用同一槽位，替换处理程序，并清除待处理事件。`KillTimer2` 返回取消时表已占用部分的排他上界。`None` 表示没有匹配的定时器，`Some(0)` 表示成功释放最后一个槽位。OEM 条目 `kill_timer_oem` 按定时器类别服务于 `KillTimer` 和 `KillSystemTimer`。对于无窗口定时器，OEM 传递其槽位的偏移；对于窗口定时器，传递其 32 位 ID。调用返回 OEM 表中的边界偏移，如果没有匹配则返回零。9P 服务将边界与取消结果一起存储。在确认记录后，USER 移除本地定时器，即使读取响应失败。[实现](win-user/src/messages.rs)

[`FillRect`、`FrameRect` 和 `InvertRect`](win-user/src/rects.rs) 使用 GDI 裁剪在逻辑 32 位 DC 坐标中绘制。框架厚度为一个逻辑单位。填充和框架复制一个指定画刷，所有边上共享图案相位。反转翻转目标位。DC 的当前画刷被保留，包括写入元文件时。

[`GrayString`](win-user/src/gray_string.rs) 使用系统字体绘制文本，或在临时单色 GDI 表面上调用应用程序的过程。棋盘掩码应用指定画刷或 `COLOR_WINDOWTEXT`，保留背景像素。在传输期间，USER 将 DC 的文本颜色设置为黑色，背景颜色设置为白色，然后恢复先前的画刷。零计数取到第一个 NUL 之前的长度。如果任一维度为零，USER 测量两者。如同 CompuData OEM 中那样，测量和普通输出覆盖最多 128 字节，而应用程序过程接收完整计数。当计数为 `-1` 且回调结果为 `false` 时，图像在没有棋盘掩码的情况下传输。

[`MessageBox`](win-user/src/message_box.rs) 使用与 `DialogBox` 的共享模态循环。支持六组按钮、默认按钮的选择、四个单色图标以及默认标题 `Error!`。Enter 选择焦点按钮，如果存在 Cancel，则 Escape 起作用。完成时，焦点返回到可用的所有者。文本最多占 512 字节，并且必须适合桌面。两种模态模式在一个 USER 实例内运行。进程间的系统模态需要共享图形会话。在演示中，`g` 键打开消息窗口。

`message_beep`通过 POSIX 和 9P 重现两个 CompuData OEM 音调。消息窗口类型不改变信号。除数`0x0533`和`0x0633`给出大约896和752 Hz。在带有8088的 IBM PC 上，持续时间33和47 ms 由`SOUND.17`的周期舍入。该调用根据客户机的单调时钟等待80 ms。USER 演示在启动时检查信号。[入口点](programs/src/user_files.rs)

[`SetSysModalWindow`和`GetSysModalWindow`](win-user/src/modal_dialog.rs)控制当前系统模态窗口。USER 为此窗口、其子窗口及其拥有的窗口保留输入。其他窗口继续接收重绘和与输入无关的消息。显式激活会转移模态性，嵌套模态对话框会恢复先前的句柄。销毁当前模态窗口会清除该状态。带有`MB_SYSTEMMODAL`的`MessageBox`使用同一机制。

[`GetControlBrush`](win-user/src/control_color.rs)在绘制前发送给父窗口或所有者`WM_CTLCOLOR`，包括用于消息窗口的`CTLCOLOR_MSGBOX`。`wParam`包含DC句柄，`lParam`包含控件类型，`Message::source_window`包含完整的32位控件句柄。处理程序返回GDI画刷句柄，并可通过`set_control_colors`设置文本和背景颜色。该画刷仍归应用程序所有。零响应应用实心填充，`NULL_BRUSH`使背景保持透明。EDIT消息`EM_SETCOLOR`（`0x0419`）记住来自`lParam`的颜色。零`wParam`选择文本，非零选择背景。颜色的非零高字节恢复系统值。该命令不请求重绘。在下一次绘制时，如果父窗口未设置自己的颜色，EDIT使用这些值，并保留父窗口返回的画刷。父窗口可将`WM_CTLCOLOR`传递给EDIT自身。使用本地DC的直接`WM_CTLCOLOR`设置其颜色并返回画刷句柄。对于白色或黑色系统背景，返回标准画刷。其他实心画刷归调用代码所有，并通过`DeleteObject`释放。在直接请求或在`PaintRect`内重定向到EDIT时，临时画刷在填充后释放。自定义渲染器保留在清单中。

[`FillWindow`和`PaintRect`](win-user/src/control_color.rs)使用传入的DC及其裁剪区域。`FillWindow`获取窗口的客户区边界，并在必要时将其指定为`WM_CTLCOLOR`的接收者。`PaintRect`接受来自0到7的画刷句柄或控件类型。将处理传递给`DefWindowProc`会应用USER设置中的标准画刷、颜色和图案原点。滚动条应用一组单独的系统颜色。处理程序显式返回零会产生句柄错误。应用程序的画刷和DC保留其所有者以及所选画刷。

[`CompUpdateRect`和`CompUpdateRgn`](win-user/src/paint.rs)向待重绘区域添加区域或从中减去区域。该矩形首先被裁剪到源窗口的客户区。传入的区域保留其形状，每个受影响的窗口将其裁剪到自身边界。可包括子窗口、背景擦除和框架更新。在失效时，子窗口自动收到框架更新请求。不带窗口的调用`CompUpdateRect`将进程的桌面标记为待重绘。共享桌面的立即重绘取决于来自不同进程的窗口的组成。

OEM`InvalidateRgn`和`ValidateRgn`将区域应用于同一USER实例中的窗口及其子窗口。该区域以源窗口的客户区坐标指定。添加损坏时，USER将受影响的子窗口的框架标记为待重绘。空区域引用表示每个窗口的整个客户区。

OEM`InvalidateRect`和`ValidateRect`首先用指定窗口的外框裁剪传入的矩形。然后每个客户区（包括子窗口）处理自己的部分。使用指定HWND的会话调用通过9P以屏幕坐标将同一矩形传递给子窗口的所有者。减去区域不会重置剩余区域，禁用遍历会将操作限制在指定窗口。不带HWND的调用立即用桌面颜色填充屏幕，并更新当前USER实例中可见窗口的框架和背景。客户机`WM_PAINT`保留在队列中。会话入口`comp_update_rect_session_oem`在本地填充后，从9P注册表获取其他进程的顶层窗口以及具有单独所有者的子分支。它通过POSIX和9P向每个所有者发送请求。当屏幕DC可用时，所有者在响应前处理框架和背景，包括在等待对其自身使用屏幕DC的同步调用的响应时。没有DC的处理程序将该区域标记为队列。

[`GetUpdateRect`](win-user/src/paint.rs)返回待重绘的客户区边界。使用`bErase`参数时，如果窗口设置了擦除标志，该函数同步发送`WM_ERASEBKGND`，并将DC限制在更新区域的可见部分。成功擦除仅清除此标志。边界在窗口过程响应后读取，区域保留给`WM_PAINT`。如果清除区域后该标志仍然存在，CompuData OEM使用普通客户区裁剪并返回空边界。

[`GetSysColor`和`SetSysColors`](win-user/src/system_colors.rs)使用`CDMAGDA.DRV`调色板中的十种32位颜色。USER 应用整批更改，然后向其桌面的顶层窗口发送`WM_SYSCOLORCHANGE`。新颜色用于桌面背景、菜单、`EDIT`、`LISTBOX`和滚动条。GDI 在 Hercules 上将它们转换为黑色或琥珀色。设置生效于进程内存中。其余外观元素和跨进程通知仍留在清单中。

[`GetSystemMetrics`](win-user/src/system_metrics.rs)返回桌面、标准控件、菜单、标题和框架的32位尺寸。Hercules 上的标称图标和光标尺寸为32×32像素。在 CompuData OEM 中，代码`04:0975–097C`从屏幕高度中减去标题高度以得到`SM_CYFULLSCREEN`，而`04:0991`设置`SM_DEBUG = 1`。如果屏幕短于标题，原生高度度量返回零。`01:5D12`读取直到并包括24的索引，因此`SM_CURSORLEVEL`返回零。索引24从`DS:01B2`返回`0x21`。地址`01:6004`处的指令`LES`加载字对`0x00F00021`，`01:6011`将其作为操作`PATCOPY`传递给`GDI.29 PatBlt`。可通过`visible_fullscreen_window`获得可见的全屏窗口。`04:099B–099F`将代码段中有效的按钮交换值复制到度量表中。对于汉字窗口，原生配置文件当前返回零。在图形会话中，`SM_MOUSEPRESENT`通过 POSIX 和 9P 从`/dev/userpointer`快照读取虚拟鼠标标志。Hercules 服务在第一个输入事件之前从板卡接收它。在没有此字段的情况下操作时，USER 使用通过`set_mouse_present`设置的本地值。读取度量不会改变光标可见性计数器。`SwapMouseButton`返回先前的设置并交换逻辑左右按钮。在图形会话中，`swap_session_mouse_button`通过 POSIX 和 9P 更新共享设置。鼠标事件携带此设置的快照，因此队列中的延迟或将事件转发到另一个进程会保留其逻辑按钮。`get_session_mouse_button_swap`为`SM_SWAPBUTTON`读取当前共享值。本地`GetSystemMetrics`使用此 USER 实例观察到的逻辑值。OEM `01:5DBE`完全替换数值，处理程序`01:55D3`检查其是否为零。会话存储一个有符号32位值，并在下一次替换时返回它。

[`AdjustWindowRect`和`create_window_with_frame`](win-user/src/windows.rs)对`WS_BORDER`、`WS_DLGFRAME`和`WS_CAPTION`使用共享填充。应用程序可以计算外部边界，创建带框架的窗口，并在设置菜单后获得原始客户区尺寸。溢出时，`AdjustWindowRect`保留原始矩形。`GetDC`和`BeginPaint`将输出裁剪到客户区，`GetWindowDC`覆盖窗口及其框架。子窗口坐标从客户区角落测量。`SetWindowLong(GWL_STYLE)`更改应用程序类窗口的框架位，并在新子窗口坐标溢出时恢复先前的样式。

[`FlashWindow`](win-user/src/windows.rs)同步发送`WM_NCACTIVATE`并返回先前的突出显示状态。标准窗口过程在下一次绘制时更新标题、对话框框架或图标边框。重置会恢复实际活动或非活动窗口的外观。该调用保留活动窗口和焦点。在其自身打开菜单期间，窗口保持先前的突出显示。OEM任务切换限制保留在清单中。

本地USER队列首先寻找合适的就绪消息。未命中时，如果有空间且符合过滤器，它可能返回最后一个延迟的移动。使用`PM_NOREMOVE`窥视会将该移动留在队列中。下一个移动保持延迟。在将新的硬件按钮或按键转换入队之前，USER通过将延迟的移动放在该转换之前来保持顺序。`WaitMessage`检查就绪状态而不将移动入队。[读取队列](win-user/src/messages.rs)

在已验证的OEM调用`PeekMessage`和`GetMessage`中，全环规则适用。如果搜索未找到条目且范围包括`WM_MOUSEMOVE`，则在槽位被占用的情况下尝试会清除延迟移动标记，如同`01:53C7`中那样，并调用`MessageBeep(1)`，作为原始调用`SOUND.17`。不包含`WM_MOUSEMOVE`的范围保留该标记。[读取队列](win-user/src/messages.rs)

来自`/dev/userinput`的未显式寻址窗口的移动会立即更新光标位置。USER 在调用`WM_NCHITTEST`之前将消息范围应用于原始`WM_MOUSEMOVE`。当移动需要接收者时，窗口由当前几何形状选择。寻址的提议在从 9P 读取时处理，因此服务可以立即接受响应并在拒绝时继续搜索。[移动路由](win-user/src/messages.rs)

输入且未捕获时，USER 用 32 位屏幕点调用 `WM_NCHITTEST`。`HTTRANSPARENT` 将搜索传递给光标下的下一个窗口。客户区接收普通鼠标消息，而标题栏、菜单栏和窗口滚动条接收 `WM_NC*`，其中命中测试代码在 `wparam` 中，屏幕点在 `screen_point` 中。捕获期间，消息保留捕获窗口的客户区坐标。对于无边框窗口，旧原生窗口过程返回零时使用标准几何。系统菜单和普通菜单通过标准窗口过程打开。

[`ScrollBarTarget`](win-user/src/scrollbar.rs) 选择控件或水平或垂直窗口滚动条。创建带有 `WS_HSCROLL` 或 `WS_VSCROLL` 任一滚动条的窗口时，两个轴都获得范围 0–100。隐藏的轴保留此范围，且不占用客户区空间。移除最后一个滚动条后，每个轴的范围请求返回一对零。`set_scroll_range_for` 在边界不同时添加滚动条，在相等时移除它。两种情况下，USER 无论重绘标志如何都会重新计算客户区。拖动滑块会在消息 `WM_HSCROLL` 或 `WM_VSCROLL` 的 `lparam` 中传递完整的 32 位位置。接收方自身通过 `set_scroll_pos_for` 存储该位置。窗口滚动条将请求发送给窗口自身，并保留客户区焦点。有两个滚动条时，样式 `WS_SIZEBOX` 在右下角提供调整大小手柄。`AdjustWindowRect` 根据 CompuData OEM 代码考虑边框和菜单。

点击自由或平铺窗口的标题栏以及最小化图标会以 `SC_MOVE` 调用 `WM_SYSCOMMAND`。如果按钮在平铺窗口中间释放，窗口交换位置。如果源是图标，它会在平铺窗口的位置打开，而平铺窗口占据其在图标条中的先前位置。上下边缘添加一行，侧边缘添加一列。在图标条的空闲位置，平铺窗口最小化，图标改变位置。插入行时，USER 将目标行分成两半。创建列时，宽度均匀分配。

样式`WS_CAPTION | WS_SIZEBOX`在右侧添加一个按钮，用于启动`SC_SIZE | HTGROWBOX`。对于自由窗口，它更改右边界和上边界；对于平铺窗口，指针在穿过共享边缘时选择该边缘。对于来自系统菜单的命令`SC_SIZE`，每个轴上的第一个箭头选择边缘。后续箭头，如同`SC_MOVE`，根据OEM表给出八像素的步长。USER捕获输入并显示轮廓。Hercules适配器在将框架发送到9P之前，将其和列参考线叠加到缓冲区上。释放左键或按Enter应用几何形状。Escape和丢失捕获会移除轮廓。OEM定位和指针更改、最小自由窗口尺寸以及OEM自动重复间隔列在USER清单中。

已实现类注册、窗口生命周期、子窗口、z 顺序、窗口文本、焦点和捕获、同步和异步传递、消息过滤、按键到字符转换、鼠标坐标、计时器和无效区域。等待和重绘的语义已对照 [Microsoft Windows 1.03 SDK 指南](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf) 的第 2 章检查。

单个USER实例包含一个桌面、15个窗口槽（包括临时菜单窗口）、16个类、64条常规消息和16个计时器。队列和状态属于单个应用程序。时钟和事件通过应用程序端口传递；演示输入来自客户机控制台。

[`RegisterWindowMessage`](programs/src/user_files.rs)从图形会话的共享注册表返回32位消息号。名称最多包含255个OEM字节，并以不区分大小写的方式匹配。形式为`#173`的数字字符串返回整数原子。应用程序通过POSIX打开`/dev/usermsg`，在单个请求中写入名称，并从同一文件描述符读取编号。9P服务器将响应存储在打开的`fid`的上下文中，注册的名称持续到会话结束。图形服务为注册表分配64 KiB。当它填满时，已注册的名称继续解析，而新名称返回`ENOSPC`。应用程序之间的消息传递仍是USER的单独部分。

[`RegisterClipboardFormat`和`GetClipboardFormatName`](programs/src/user_files.rs)使用同一注册表。相同格式和消息名称接收单个ID。按ID返回第一个存储的拼写。查找返回复制的字节数（不包括终止空字符），并在截断时为其留出空间。对于预定义格式，结果为零且缓冲区保留。对于未知字符串原子，结果为零，非空缓冲区的第一个字节被置零。

[`OpenClipboard`、数据操作和格式枚举](programs/src/user_files/clipboard.rs)使用`/dev/userclipopen`与`O_CLOEXEC`。对同一窗口重复`OpenClipboard`或同一进程中的`NULL`会获得对同一捕获的访问。单个`CloseClipboard`在对应文件描述的最后一个POSIX引用关闭后释放捕获。此捕获的其余原生打开将变为无效。当从另一个进程使用`NULL`重复原生打开时，服务器以新标识符转移捕获，保留已写入的格式，并取消不完整的上传。当前的同步刷新或延迟渲染调用在响应之前保持捕获。如果它正忙于另一个进程，客户机让出执行一次并重试请求。非空HWND必须属于调用进程。当尝试从同一进程打开另一个窗口时，POSIX客户机返回`EBUSY`。文件接口`/dev/userclipboard`保留独占打开。

所有字节接收完毕后，新数据替换旧数据。如果写入被中断，则保留旧数据。最多支持32种格式和64 KiB的已发布数据。`/dev/userclipinfo`返回所有者的PID、其窗口在会话中的标识符以及格式数量。销毁窗口、进程退出以及成功替换图像会重置所有者，同时保留已发布的数据。如果图像上传失败，则保留所有者和打开的文件描述符。

所有者可以通过`defer_clipboard_data`声明一种格式。`GetClipboardData`对其同步调用`WM_RENDERFORMAT`。处理程序仅通过`set_rendered_clipboard_data`发布所请求的格式，而捕获仍留在读取方。在接收所有字节之前，该格式保持延迟状态，没有已发布数据的请求返回`ENOENT`。[POSIX客户端](programs/src/user_files/clipboard.rs)

`set_clipboard_bitmap`和`get_clipboard_bitmap`可与`CF_BITMAP`配合使用。`set_clipboard_bitmap_format`和`get_clipboard_bitmap_format`变体接受`CF_BITMAP`或`CF_DSPBITMAP`编号。`set_rendered_clipboard_bitmap`以通过`WM_RENDERFORMAT`请求的格式发布一个未选中的GDI位图。成功写入后，源文件描述符被释放。出错时，对象仍留在调用应用程序处。接收方创建一个独立的GDI对象，在缓冲区关闭后可通过GDI读取、绘制和删除。[POSIX客户端](programs/src/user_files/clipboard_bitmap.rs)

`set_clipboard_metafile`和`set_rendered_clipboard_metafile`将`MetafilePicture`发布为`CF_METAFILEPICT`或`CF_DSPMETAFILEPICT`。成功写入后，源文件描述符被释放，写入内存归还给应用程序。出错时，文件描述符保持有效。`get_clipboard_metafile`返回映射模式、带符号尺寸以及一个带有经过验证的本机或OEM流的本地文件描述符。接收方设置所需的映射，并可在缓冲区关闭后播放该元文件。[POSIX客户端](programs/src/user_files/clipboard_metafile.rs)

`set_clipboard_owner_display`发布`CF_OWNERDISPLAY`，不包含来自拥有该缓冲区的窗口的数据。当窗口被销毁、退出时或所有者的`exec`时，该格式消失。`scroll_clipboard_display`向请求时由9P服务选定的所有者发送`WM_HSCROLLCLIPBOARD`或`WM_VSCROLLCLIPBOARD`。`wParam`携带视图窗口在会话中的标识符；`lParam`的低字携带命令，高字携带`SB_THUMBPOSITION`的位置。[POSIX客户端](programs/src/user_files/clipboard.rs)

具有活动所有者的直接 `get_clipboard_data(CF_OWNERDISPLAY)` 在每次读取时同步向其发送 `WM_RENDERFORMAT`。所有者可以重新发布空标记。读取方收到零长度并保留其缓冲区内容。在 CompuData OEM 中，此调用经过 `USER.EXE` `17:02EF` 中空描述符的共享 `GetClipboardData` 分支。[POSIX 客户机](programs/src/user_files/clipboard.rs)

`resize_clipboard_display` 同步向所有者发送 `WM_SIZECLIPBOARD`。其窗口过程在 `wParam` 中接收视图窗口的标识符，并在 `Message::clipboard_rect` 中接收带有四个有符号 32 位坐标的矩形。视图应用程序在销毁或最小化窗口之前发送 `(0, 0, 0, 0)`，以便所有者可以释放资源。[POSIX 客户机](programs/src/user_files/clipboard.rs)

`clipboard_display_name` 通过 `WM_ASKCBFORMATNAME` 请求名称。处理程序在 `wParam` 中看到可用容量，不超过 256 字节（包括终止空字符），并在返回或 `ReplyMessage` 之前调用 `set_clipboard_display_name`。名称作为 OEM 字符串复制，并截断到容量。调用的结果包含不含终止空字符的字节数。如果没有响应，名称为空。嵌套请求具有单独的响应。[POSIX 客户机](programs/src/user_files/clipboard.rs)

`paint_clipboard_display` 为活动会话 `BeginPaint` 向所有者发送 `WM_PAINTCLIPBOARD`。所有者在 `wParam` 中接收视图窗口，在 `lParam` 中接收背景清除标志，在 `Message::clipboard_rect` 中接收边界。它将 GDI 命令记录到图元文件中，并在返回或 `ReplyMessage` 之前通过 `submit_clipboard_paint` 传递它。接收方在其 DC 上于可见更新区域重放这些命令。需要目标像素的命令在重放期间使用它们。从所有者窗口过程对实际表面的请求保持进行中。[POSIX 客户机](programs/src/user_files/clipboard_paint.rs)

`DestroyWindow`在窗口注销之前同步向所有者投递`WM_RENDERALLFORMATS`。处理程序打开缓冲区，验证其仍拥有该缓冲区，并通过正常的`SetClipboardData`调用发布就绪的格式。注销后，已发布的数据保留。到该时点尚未发出的格式被删除。当缓冲区更改时，`DestroyWindow`等待第一个剩余观察者对`WM_DRAWCLIPBOARD`的响应。处理程序已经看到没有所有者的缓冲区，并可能对销毁该窗口的应用程序进行嵌套调用。在强制退出和`exec`时，9P服务执行清理并排队一个通知。[生命周期适配器](programs/src/user_files/window_session.rs)

本机`EmptyClipboard`在清除格式之前同步向先前的所有者发送`WM_DESTROYCLIPBOARD`。在处理程序中，旧所有者和格式计数仍然可见，捕获仍留在调用应用程序处。响应后，该调用清除数据并将所有权转移给打开时指定的窗口。在确认之前关闭请求会取消清理。[POSIX客户端](programs/src/user_files/clipboard.rs)

[`SetClipboardViewer`和`GetClipboardViewer`](programs/src/user_files/clipboard.rs)通过`/dev/userclipview`工作。`SetClipboardViewer`将新窗口放在链首，并在返回应用程序之前用`WM_DRAWCLIPBOARD`调用其窗口过程。`wParam`接收注册时获得的缓冲区所有者ID。重新注册再次将窗口放在首位，调用其过程，并返回先前的头，包括同一窗口。如果窗口已从链中间移走，9P将其新的后继者报告给先前的先行者。使用`None`的调用清除链并返回先前的头。当修改过的缓冲区关闭时，第一个观察者收到`WM_DRAWCLIPBOARD`，其中`wParam`包含当前所有者ID，与CompuData OEM中相同。销毁窗口、退出以及替换图像会将其从注册表中移除。

本机`ChangeClipboardChain`通过`/dev/usersend`删除窗口。当头被删除时，该调用返回`true`，其后继者成为第一个观察者。在CompuData OEM beta版本中，此分支返回一并保留旧头。当删除头之后的窗口时，第一个观察者同步收到`WM_CHANGECBCHAIN`，其中包含被删除窗口的ID及其先前的后继者。返回值取决于处理程序的结果，因此`false`可能意味着通知已处理且窗口已删除。写入`/dev/userclipview`仍支持面向文件客户端的异步变体。[POSIX客户端](programs/src/user_files/clipboard.rs)

对最后一个引用的显式`CloseClipboard`释放修改过的缓冲区，然后同步调用第一个观察者。观察者可以打开缓冲区并向关闭它的应用程序发送嵌套调用。如果在`fork`之后仍有另一个引用，POSIX保留捕获直到其关闭。正常的文件描述符关闭以及退出或`exec`时的清理会异步排队一个通知。[POSIX客户端](programs/src/user_files/clipboard.rs)

[`forward_clipboard_message`](programs/src/user_files/sent_messages.rs)同步将`WM_DRAWCLIPBOARD`和`WM_CHANGECBCHAIN`传递给下一个观察者，并返回其窗口过程的结果。如果`WM_CHANGECBCHAIN`删除了窗口保存的后继者，应用程序通过`lParam`刷新它。在客户机操作系统中，销毁窗口、退出以及`exec`也会直接向存活的先行者发送`WM_CHANGECBCHAIN`。连续多次强制删除可能作为带有当前后继者的单个通知到达。为了在多次并发更改后协调后继者，使用`get_clipboard_viewer_successor`。

[`WindowSession`](win-user/src/lib.rs)通过[POSIX 适配器](programs/src/user_files/window_session.rs)将本地 USER 连接到`/dev/userwindow`。已完成的顶层窗口在`/dev/usertoplevel`中自动发布时获得一个32位会话标识符。其他窗口在首次共享访问时获得标识符。注册表最多容纳128个窗口。在`fork`上，即使本地 HWND 匹配，子进程也会获得自己的标识符。服务器根据打开描述符时保存的 PID 验证标识符的所有者。`DestroyWindow`在发送`WM_DESTROY`之前注销。快照使用本地`EnumWindows`的分组和顺序。不完整的窗口和子控件不包含在此快照中。USER 在下次列表更改时或在等待消息之前重试失败的更新。

`IsWindow`检查文件描述符的有效性。客户机`is_session_window`通过POSIX和9P检查`/dev/usersend`注册表中的PID和ID对。隐藏、禁用和已注册的子窗口产生`true`。服务自行应答，因此即使所有者进程被阻塞，请求也能完成。注销后，适配器返回`false`。[POSIX适配器](programs/src/user_files/sent_messages.rs)

`GetParent`返回子窗口的直接父窗口或弹出窗口的所有者。`IsChild`遍历子窗口链并在顶层窗口处停止。弹出窗口所有权不会在此链中创建链接。客户机`get_session_parent`和`is_session_child`通过POSIX和9P到达所有者进程的USER，由其服务`SentMessageSource`。树和所有者在单进程中创建窗口时设置。[POSIX适配器](programs/src/user_files/sent_messages.rs)

`GetWindowRect`返回屏幕坐标中的外部矩形，包括考虑父窗口的子窗口放置。`GetClientRect`从`(0, 0)`的原点返回客户区尺寸。客户机`get_session_window_rect`和`get_session_client_rect`通过POSIX和9P向所有者进程的USER请求已注册窗口的当前几何信息。响应包含四个带符号32位坐标。[POSIX适配器](programs/src/user_files/sent_messages.rs)

`ClientToScreen`和`ScreenToClient`加上或减去客户区的屏幕原点。原点考虑父窗口、框架和菜单。客户机适配器通过POSIX和9P在窗口所有者的USER中执行相同的变换。带符号32位坐标溢出返回`InvalidParameter`。[POSIX适配器](programs/src/user_files/sent_messages.rs)

`GetClassName`复制类名并带终止空字符，返回名称中的字节数。字符串名称保留其大小写和OEM字节。对于短缓冲区中的数字原子，`#`和与空字符一起容纳的最后几位数字保留。空缓冲区不变。例如，对于`#49151`，四字节缓冲区接收`#51\0`。客户机`get_session_class_name`访问已注册窗口所有者的USER，包括子窗口。在CompuData OEM中，输入`07:00D9`调用KERNEL.72 `GetAtomName`。[复制到USER](win-user/src/windows.rs) · [POSIX适配器](programs/src/user_files/sent_messages.rs)

如果可见组包含顶层弹出窗口，`AnyPopup`返回`true`。CompuData OEM 在`01:07C1`中读取此组的计数器。在显示和隐藏时，代码`01:0E44`在组之间移动窗口。打开的菜单属于同一组，如同从`02:04CD`调用`CreateWindow`以及从`02:0F67`调用`ShowWindow`。客户机`any_session_popup`通过 POSIX 和 9P 读取共享快照`/dev/usertoplevel`。被另一个窗口重叠后，可见窗口仍留在组中。[POSIX 适配器](programs/src/user_files/window_session.rs)

[`post_window_message`和`post_app_message`](programs/src/user_files/window_session.rs)通过`/dev/userevent`传递消息。第一次调用寻址会话窗口，第二次按注册的 PID 寻址应用程序。消息放入队列后调用返回。`SessionMessageSource`为`poll`提供句柄，并按发送顺序将待处理记录移入常规 USER 队列。演示程序等待此句柄以及控制台和最近的计时器。`GetMessageTime`使用进程间消息发布时获取的图形服务时间戳，并将其转换为所选配置文件的刻度。`GetMessagePos`返回服务在发布时保存的指针坐标。在 OEM 中，`PostMessage`将共享对从`CS:55AE/55B0`复制到队列记录（`01:2112`），`GetMessagePos`从最后读取的记录（`01:2FAD`）返回此对。硬件移动和软件`SetCursorPos`更新共享快照`/dev/userpointer`。发给应用程序的消息具有空窗口字段，`GetMessage`和`PeekMessage`应用常规过滤器。软件`PostAppMessage`接受任何数字代码。显式发布的`WM_QUIT`保留为具有自身参数和时间戳的队列记录，`PostQuitMessage`使用单独的完成状态。应用程序队列和待处理 9P 数据包共享常规消息的公共限制。导入会移动已占用的槽位，读取并移除或清除记录会释放它。在为本地 USER 发布保留空间之前，会导入较早的 9P 消息，同时保持队列顺序。窗口`PostMessage`传递用户代码、键盘记录以及若干带数字参数的系统命令。键盘记录保留原始参数和硬件按键状态。鼠标消息保留来自`lParam`的有符号坐标。窗口过程接收客户区和屏幕点，`GetMessagePos`返回发布时的光标快照。菜单命令和计时器以零`lParam`传递。对于来自控件的`WM_COMMAND`，`post_control_command`携带单独的会话 PID/窗口对。图形服务验证控件的所有者以及与指定父级的连接。接收方看到控件标识符、通知代码和会话源。`post_control_scroll`通过同一扩展传递子带的会话源。`WM_HSCROLL`和`WM_VSCROLL`保留请求代码和有符号32位位置。对于窗口自身的带，使用不带源的常规`post_window_message`。对于其他系统消息，包括带有本地句柄和指针的消息，支持仍不完整。`post_window_message_retail`支持零售版1.01中添加的`0xffff`分支。它从 9P 快照向每个顶层窗口发布记录，并在单个发布出错后继续遍历。CompuData OEM 和 Premiere Edition 输入立即检查收件人。[SDK 指南1.03，第18页](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

[`send_window_message`](programs/src/user_files/sent_messages.rs)同步调用窗口过程。对于另一个进程，调用通过`/dev/usersend`进行。当`SendMessage`等待结果时，它服务传入的同步调用。`SentMessageSource`将调用直接传递给窗口过程，绕过`PostMessage`队列。`ReplyMessage`可能在过程完成之前返回结果。演示程序在等待事件时检查传入调用。进程间传输支持来自`WM_USER`的标量消息以及两个带链验证的剪贴板观察者通知。其余系统消息的传输仍在进行中。

`SendAppMessage`（USER.117，`01:2478`）通过`USER_FARFRAME`以描述符`00 05`在地址`01:247D`进入同一主体`SendMessage`。OEM 参数占用五个16位字：窗口、消息 ID、`wParam`以及两个字`lParam`。原生`send_app_message`通过 POSIX 和 9P 提供对会话窗口的相同同步访问。在客户机测试中，它传递完整的32位`wParam`和有符号`lParam`，并用于回调发送方的嵌套调用中。[USER 导出](programs/src/user_files.rs)

在向另一个进程发送标量消息之前，USER 在发送方进程中调用 `WH_CALLWNDPROC`。`session_hook_target()` 在调用期间提供一个 PID 和窗口 ID 对。该钩子可以更改参数，并在 `WM_USER` 范围内选择不同的 ID。内部投递（USER.312）直接调用接收方的过程并返回其结果。

在 CompuData OEM 中，`ExitWindows` 以同步请求 `WM_QUERYENDSESSION`（`0x0011`）开始。调用 `EnumWindows` 通过 NE 重定位 `0A:0080` 获取 USER 处理程序。340（`0A:0098`）。它跳过调用任务的窗口，将请求结果传递给遍历，并在广播 `WM_ENDSESSION` 时始终继续遍历。`DefWindowProc` 返回一，应用程序可以返回零并取消会话终止。对于通知 `WM_ENDSESSION`（`0x0016`），窗口过程默认返回零并保留窗口。原生 `negotiate_session_end` 根据 `/dev/usertoplevel` 快照轮询顶层窗口，直到第一次失败。然后它获取新快照并通过 `/dev/usersend` 传递结果。两种遍历都跳过调用进程的窗口。9P 服务器接受来自已注册进程的这些消息，并验证允许的参数。[协商](programs/src/user_files/sent_messages.rs) · [默认处理](win-user/src/windows.rs)

获得同意后，原始程序在地址`0A:0051`处调用`Death`（GDI.121），并在地址`0A:006C`处调用`ExitKernel`（KERNEL.2）。如果参数的第一个16位字为零，则第二个字通过`ExitKernel`传递。否则传递一。原生`exit_windows`使用32位参数执行相同的检查。屏幕所有者销毁其窗口并释放上下文。然后`GDI.Death`通过9P终止会话，关闭Sysmem集合会为下一个会话释放设备。在POSIX注册被撤销后，`poll`用`POLLHUP`唤醒USER循环。如果读取结果为`EBADF`，适配器检查桌面注册。如果它被撤销，外层循环销毁本地窗口树，清空队列和定时器，并接收`WM_QUIT`。应用程序可以在离开循环后完成自己的清理。屏幕所有者的代码被传递给POSIX`exit`，并通过`waitpid`对父进程可见。[终止适配器](programs/src/user_files.rs) · [撤销处理](programs/src/user_files/sent_messages.rs)

来自`SIGNALPROC`的信号`0x10`的原生对应项通过`/dev/usersend`就绪状态接收通知。主循环`user-demo`在读取本地队列之前检查就绪状态，并且每轮最多处理一个同步调用。本地消息仍然可用。当没有事件时，通过阻塞式POSIX`poll`与其他源一起监视设备。

`User::send_message(WindowHandle::BROADCAST, …)`同步遍历顶层窗口。当会话连接时，来自`WM_USER`的消息通过现有`/dev/usersend`以单个`/dev/usertoplevel`快照传递。组按照`EnumWindows`的顺序排列。在组内，服务器维护共享的Z顺序并计入`BringWindowToTop`，即使进程中只有一个窗口。不同进程的视觉合成仍然是单独的任务。在快照读取后被销毁的窗口会被跳过，新窗口将出现在下一次广播中。成功遍历后，无论窗口的响应如何，调用都返回`1`。在另一个传递错误上，遍历继续，并且调用返回第一个此类错误。对于低于`WM_USER`的消息以及没有会话的USER，适用本地广播。[POSIX适配器](programs/src/user_files/sent_messages.rs)

`set_windows_hook(WH_MSGFILTER, …)` 替换本地过滤器并返回先前的过程，以便应用程序可以继续链。`call_msg_filter` 将可变的 `Message` 和上下文代码传递给它。`true` 响应完成消息处理。在 `false` 上，循环处理更新后的消息。`DialogBox`、`MessageBox` 和菜单用代码 `MSGF_DIALOGBOX`、`MSGF_MESSAGEBOX` 和 `MSGF_MENU` 调用过滤器。在 USER 实例内，`WH_KEYBOARD`、`WH_GETMESSAGE` 和 `WH_CALLWNDPROC` 也工作。键盘钩子在选择窗口和更新键状态之前接收虚拟键和转换位。当转换被吞掉时，键状态被更新，消息不会进入窗口队列。本地 WH_JOURNALRECORD 接收带有时间的输入事件副本，包括被 WH_KEYBOARD 吞掉的键，以及转换为客户区坐标之前的鼠标屏幕位置。记录按单个输入事件进行。在窗口队列中，连续的指针移动事件被最后一个事件替换，包括其坐标、时间和接收者。按钮转换在输入队列中分隔移动记录。程序化投递在其自己的队列中读取。对于本地硬件输入，分配 30 条记录，与应用程序的投递容量分开。当这些记录填满时，新的转换被拒绝，最后一个指针移动等待硬件记录中的空间释放。禁用 OEM 层会重置此延迟移动。会话范围的 OEM 硬件队列、日志回放和会话范围注册继续运行。[消息处理](win-user/src/messages.rs)

所有 14 已验证的 CompuData OEM 菜单资源最多使用一个展开级别。Windows 1.03 SDK 文档描述了资源菜单的相同限制。为了兼容性，键盘打开和菜单切换、标准系统操作“大小”、“移动”、“图标”和“缩放”，以及最小化窗口的系统菜单仍然可用。对话框、标准控件、进程间共享的剪贴板以及单独的图形会话服务也保持开放。导入原始 x86 Win16 程序需要 x86 和 DOS 环境。
