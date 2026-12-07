[English](pmwin.md) · [Русский](pmwin.ru.md) · 简体中文 · [日本語](pmwin.ja.md)

<a id="presentation-manager-в-dcpu-32"></a>

<a id="presentation-manager-in-dcpu-32"></a>

# DCPU-32 中的 Presentation Manager

本机 Rust 模块 PMWIN 使用 OS/2 1.10（4.99）的名称和序数。来自 `Disk04.img` 的原始 PMWIN.DLL 具有 SHA-256 `26bd7c68fe20bf6036473215fbb80ec4615b934be784be7848667f1612edc977`。[列表](pmwin-exports.tsv) 枚举了常驻表和非常驻表中的 321 个命名导出。原生 DLL 导出 314 个名称。`native_entry` 中的破折号标记下文说明的七个 16 位内部入口。函数契约在 [Microsoft OS/2 Programmer’s Reference, Volume 2](../docs/os_2/Microsoft_-_OS2_Programmers_Reference_Volume_2_Version_1.1_1989.pdf) 中描述。

[本机 DLL](win-user/examples/pmwin.rs) 管理 HAB 和 HMQ，发送和过滤消息，并返回时间和指针位置。应用程序传递线程上下文和 QMSG 缓冲区。图形服务器通过 `/dev/pmqueue` 发出 HMQ。队列绑定到线程和打开的文件描述符，发送方通过 HMQ 寻址。服务器在发送时记录时间和指针位置。大小为零时选择十个条目。使用 PM_REMOVE 读取会移除所选条目，同时保留其余条目的顺序。WinGetMsg 等待合适的消息，并在收到 WM_QUIT 后返回 FALSE。WinWaitMsg 等待自上次队列扫描以来的合适新消息，保留消息以供读取。根据构建 4.99 的行为，WinTerminate 返回成功，并保持队列可访问，直到 WinDestroyMsgQueue。

WinSystemShutdown 通过图形服务启动 PM 关闭流程。服务依次将系统 WM_QUIT 放入参与的消息队列，并等待队列关闭或确认。WinCancelShutdown 可以确认本轮请求，也可以禁止后续各轮的系统 WM_QUIT。应用程序投递的 WM_QUIT 保留在队列中。按照 PMSHELL 约定，最后一个队列确认后，发起方的队列会收到完成消息 0x0054。 服务先按关闭流程开始时的桌面窗口堆叠顺序选择队列，再处理其余队列。如果活动窗口属于确认队列，确认当前请求时会将该窗口移至底层并取消激活。

WinSetQueueProc 在队列所属线程中注册回调。WinSendQueueMsg 等待回调返回，并在队列属于其他线程时使用现有的 9P 发送端点。WinDispatchMsg 对没有窗口句柄的消息调用队列过程。原生 WinQueueWndProc 接受队列句柄。WinDefQueueProc 将应用程序消息发送到该队列的桌面顶层窗口。空回调会禁用队列过程，直到重新创建队列。

EngCreateRectRgn、EngSetRectRgn、EngOffsetRgn、EngGetRgnBox、EngRectInRegion、EngCombineRgn 和 EngDestroyRgn 共享 PMGRE 的区域操作。原生调用显式接收 Gpi 上下文，区域句柄属于创建它的设备。EngCombineRgn 中省略的源表示目标区域。

EngGetClipBox、EngIntersectClipRect 和 EngExcludeClipRect 使用设备坐标，包含右边界和上边界。裁剪区域为空时，EngGetClipBox 返回全零边界。未选择区域时，调用方为第一次矩形编辑提供区域句柄。EngGetClipRgn 返回选中的区域，EngSetClipRgn 在替换或清除选择时释放原句柄。返回的复杂度描述实际裁剪区域，该区域遵循图形服务通过 9P 提供的窗口可见性。

EngTextOut 使用选中的 GPI 字体从指定位置绘制文本。EngSetTextColors 设置前景色和背景色，EngGetTextColors 读取字符颜色。EngGetTextExtent 返回 GPI 文本框的宽度和高度。EngGetFontAttributes 返回当前字体度量中的六项数值。原生文本调用通过 EngineString 接收字节切片。 未选择字体时，演示空间使用系统字体。

EngCreateBitmap 在调用方提供的存储中创建位图。两个分配标志都使用本机光栅存储。EngSetBitmap 将应用槽中的位图与内存上下文中选中的位图交换。EngGetBitmapParams 返回尺寸和位深，EngDeleteBitmap 释放槽中的位图。EngSetBitmapBits 和 EngGetBitmapBits 从第零行起按自下而上的顺序传输扫描行。显式传入位图可在选择前传输。省略位图时使用当前设备位图。

EngBitBlt 在设备坐标中从源上下文复制，并应用指定的光栅运算。同一上下文内的复制使用调用方提供的暂存区，以保留重叠的源像素。EngPatBlt 对设备矩形应用无源光栅运算。两者都通过 PMGRE 光栅并遵循当前裁剪区域。

EngCreateDC 通过桌面的 9P 端点打开显示光栅。传入有效的参考设备时，会在调用方存储中打开内存上下文。EngDeleteDC 关闭所属的上下文，并通过传入的槽返回选中的位图。EngGetVisRgn 将图形服务维护的窗口可见区域复制到调用方拥有的区域。EngSetVisRgn 和 EngSetDCState 沿用原版的直接返回行为。

EngSetDCOrg 设置设备原点，EngGetDCOrg 返回原点。原点偏移将绘制坐标转换为底层光栅坐标。裁剪边界和应用区域保持设备坐标。窗口光栅的读取和写入在同一个 9P 端口中转换坐标。

EngSetProcessControl 根据掩码设置显示输出、模型边界、命中关联和屏幕边界。EngGetDCBounds 返回累计的屏幕矩形（包含边缘坐标），随后将其重置为空边界标记。屏幕边界按裁剪前的请求几何图形累计，关闭显示输出后仍会累计。

EngSetFillColor 设置颜色并恢复实心填充。EngSetFillPattern 选择位图图案集 64。重复调用保留最先绑定的位图，传入空位图时返回 0 并保留当前图案。EngSetPointer 通过 9P 图形服务设置或清除带热点的设备单色指针。WinQueryPointer 仍返回窗口管理器的指针句柄。

参考版本中的 WinResetHang、WinQuitApp、DebugInput、DebugOutput、DebugCurPos 和 DebugCls 直接返回成功。WinDebugBreak 向调用它的客户机线程发送 POSIX SIGTRAP。

WinSyncStartPgm 通过 POSIX 命名空间执行指定路径，传递参数和环境变量向量，并等待子进程终止。只要启动成功，即使子进程以非零状态退出，函数仍返回成功。

WinLoadVkeyGlyphXlateTbl 通过 POSIX 文件描述符从 OS/2 资源加载虚拟键或字形表。原生布局最初选择系统表。WinSetVkeyGlyphXlateTbl 交换所选的表，WinQueryVkeyGlyphXlateTbl 返回当前选择。WinVkeyToScanID 在所选虚拟键表的基本层查找扫描码。原生调用方拥有加载的表，并在选用期间保持其有效。

WinLoadCharXlateTbl 构造系统代码页表或通过 POSIX 文件描述符加载字符表资源。WinSetCharXlateTbl 交换调用方选择槽中的字符表并返回先前的表。WinQueryCharXlateTbl 读取该槽。加载的表将字形 ID 映射为相应代码页字符，并报告未映射的字形。

WinVkeyGlyphCharXlate 使用所选虚拟键表、字形表和字符表转换原生键盘消息。每个输入流的 KeyboardTranslation 保存扫描码状态与待处理的死键组合。调用方提供其布局适用的死键组合。

WinMsgSemWait 和 WinMsgMuxSemWait 等待调用方信号量清除时变为可读的 POSIX 描述符。事件保留给其消费者，等待期间通过 9P 队列端点处理其他线程的同步 PM 消息。多路等待最多接受 15 个描述符，并返回从零开始的索引。

PMWIN 本地堆使用进程拥有的存储空间，并保持稳定的平坦基址。WinCreateHeap 接受初始大小、增长量和上限。WinLockHeap 返回基址，原生堆按分配句柄解析当前字节范围。WinAvailMem 返回最大可用块的大小，并可合并空闲块或压缩可移动堆。WinReallocMem 通过独立分配扩展块并保留原有字节。适用大小验证时，WinFreeMem 会核对传入的大小。

FSRSemEnter 和 FSRSemLeave 使用调用方拥有的 FsrSemaphore。同一 PID 和 TID 可以递归获取。FsrSemaphore::new 选择阻塞等待或立即尝试。放在共享内存中的信号量可供多个进程使用。FSRSemExit 释放当前进程的所有持有层级。FSRSemCheck 在未持有时返回全一，当前线程持有时返回零，其他情况返回持有者标识。AABAllocReg 在首次调用 AABGetReg 或 AABSetReg 前分配连续索引。寄存器值按 POSIX 线程隔离，初始值为零，AABSetReg 返回原值。

WinSaveWindowPos 在处理 WM_ADJUSTFRAMEPOS 时暂存窗口位置数组。框架窗口过程接收临时句柄，最多提交一个非空数组。WinSetWindowPos 和 WinSetMultWindowPos 将框架位置与同一父窗口下暂存的窗口位置放在同一批 9P 请求中应用。

标准框架向同一图形会话内且具有相同结构父窗口的属主层次结构发送 WM_OWNERPOSCHANGE。跨队列时，9P 将位置记录传给目标线程，并将修改后的位置返回给发送方。回调接收所属窗口的当前位置以及根框架的拟议位置。标准所属框架跟随根框架左上角的位移，设置了禁止随属主移动的样式时除外。它们还跟随显示、隐藏及框架状态变更。WM_QUERYFRAMEINFO 报告这些规则以及框架能否激活。 在框架本身按下鼠标主键会激活该框架。

在 4.99 版中，WinTerminateSystem 直接返回成功，WinProfControl 返回时不处理参数。

WinInitializeSystem 在每个图形会话中启动 PM 一次。WinScreenSwitch 通过 /dev/hgcctl 切换文本与图形输出并保留窗口。WinLockStartInput 暂停硬件输入，调用进程或指定进程可解除启动锁。WinQueryHungProcess 返回最早未被读取且已等待至少 100 毫秒的硬件输入对应的 PID 和 TID。LoadModuleHandle 保留现有共享对象的句柄引用，直到对应的 dlclose。

AbnormalProcessExit 属于原始 16 位进程的退出路径。来宾进程退出或执行 exec 时，POSIX 服务通知图形服务释放该进程的窗口、队列、锁和图形资源。

WinCatch、WinThrow、ValidateSelector、GetScreenSelector、IdentifyCodeSelector 和 _WinSetErrorInfo 是 16 位内部入口。它们保存或恢复 x86 执行状态、检查段选择子或记录分段堆栈。这些入口超出原生 DCPU-32 ABI 的范围。

图形服务通过 `/dev/pmqueue` 为对象窗口分配 HWND，并将其与 HMQ 关联。应用程序通过 WinRegisterClass 注册私有类，并通过 WinQueryClassInfo 读取其描述。WinCreateWindow 从已注册类创建对象窗口，并用 WM_CREATE 和 WM_ADJUSTWINDOWPOS 调用其窗口过程。WinQueryWindowPos 从图形服务读取窗口的快照，包括其他队列中的窗口。快照包含几何信息、可见性、框架状态和 Z 序中的前一个窗口。最上方的窗口返回 HWND_TOP。WinQueryWindowRect 返回其他队列中的窗口以及桌面的客户区边界。WinDispatchMsg 将 QMSG 中的消息传递给窗口过程并返回其结果。WinDestroyWindow 通过 WM_DESTROY 通知父窗口和子窗口。服务撤销子树的 HWND，并删除发往它的消息。

WinPostMsg 将消息定向到窗口的队列，HWND 为零时使用当前线程的队列。WinGetMsg 和 WinPeekMsg 选择指定窗口及其子窗口的消息。WinCreateWindow 支持无附加类数据的私有类、对象窗口、桌面窗口以及子窗口。同一图形会话中，可以在其他队列的父窗口下创建子窗口。子窗口的消息仍发送到创建它的队列。 插入位置可指定为同级窗口、HWND_TOP 或 HWND_BOTTOM。

如果窗口属于同一图形会话的另一个队列，WinSetWindowPos 会在拥有该队列的线程中执行。窗口过程通过常规消息调整位置变更。WinSetWindowPos 和 WinShowWindow 将几何形状、顺序和可见性存储在图形服务注册表中。WinIsWindowVisible 考虑祖先可见性。具有无效区域的可见窗口在已发布消息和定时器之后接收 WM_PAINT。WinInvalidateRect 将区域裁剪到窗口边界，WinQueryUpdateRect 返回其边界矩形。使用子窗口标志时，WinInvalidateRect 将区域转换为每个可见后代的坐标。WinValidateRect 支持验证整个窗口区域，并在使用相同标志时验证整个子树。

WinSetMultWindowPos 在图形服务的一次操作中更新具有相同父窗口的多个窗口。较大的数组通过 9P 分块传输。窗口过程可以在服务应用这批更新前调整位置，并在整批更新可见后收到通知。 SWP_ACTIVATE 和 SWP_DEACTIVATE 使用现有的标准框架焦点切换。所属框架保持在属主框架之上，显式 SWP_ZORDER 优先于默认的 Z 序变更。 同一批次可包含同一图形会话中的多个进程。图形服务验证发送方队列，并在应用批次前确认各窗口仍具有预期的父窗口。各窗口在自己的线程中调整位置，并通过 9P 返回位置数据。 调整未设置 CS_SIZEREDRAW 的窗口大小时，WM_CALCVALIDRECTS 可用对齐标志或两个矩形指定要保留的像素。图形服务复制有效像素，并将新露出的区域和移位后的无效区域标记为需要重绘。CVR_REDRAW 请求完整重绘。 对于设置了 WS_SYNCPAINT 的窗口，WinSetWindowPos 和 WinSetMultWindowPos 在位置通知之后发送待处理的绘制消息。WinInvalidateRect 在返回前向可绘制窗口发送同步绘制消息。

WinIsWindow 检查 HWND 的有效性，WinIsChild 检查子树成员资格，包括窗口本身。WinMapWindowPoints 从服务器树获取偏移量，并根据 OS/2 4.99 的有符号低字规则转换坐标。WinWindowFromPoint 考虑可见性和窗口顺序，在直接子窗口或所有后代中搜索，并可锁定找到的 HWND。这些查询在创建 HMQ 之前即可工作。搜索后代窗口时，WinWindowFromPoint 向 CS_HITTEST 类窗口发送 WM_HITTEST，返回 HT_TRANSPARENT 时继续搜索其下方。搜索直接子窗口时使用几何区域。

WinLockWindow 为 HWND 维护每进程的锁计数。WinQueryWindowLockCount 返回总计数。同一进程的另一个线程可以释放锁，进程终止会释放其锁。WinDestroyWindow 发送 WM_DESTROY，然后通过 POSIX poll 等待，直到图形服务能够删除该子树。在等待期间，对该子树的新锁会被拒绝。

WinQueryWindow 查找父窗口、最上和最下的直接子窗口，以及当前 Z 序中的相邻窗口。图形服务可以在同一请求中锁定找到的 HWND。WinCreateWindow 接受来自同一图形会话任一队列的属主。WinSetOwner 可清除关联或指定与窗口同队列的属主。QW_OWNER 返回存储的 HWND，包括属主已被销毁的情况。QW_FRAMEOWNER 在属主的存活祖先中搜索具有相同父窗口的窗口。QW_NEXTTOP 和 QW_PREVTOP 按 ALT+ESC 的枚举顺序循环查找可见且已启用的框架窗口。遍历按 Z 序访问同级窗口，并在归一化的属主之后立即访问其拥有的框架。从 HWND_DESKTOP 开始时，QW_NEXTTOP 返回第一个框架，QW_PREVTOP 返回 NULL。

WinSetParent 将窗口移到新父窗口的子窗口 Z 序顶部，并保留其局部坐标和属主。将父窗口设为当前父窗口时，Z 序保持不变。图形服务维护跨队列的窗口层级。应用程序销毁子树时，服务会将 WM_DESTROY 发送给各后代窗口的窗口过程。

WinQueryClassName 将类名复制到缓冲区并附加终止 NUL。对于零长度，调用者提供足以容纳完整名称的空间。WinQueryWindowProcess 获取拥有窗口当前队列的线程的 PID 和 TID。对于桌面和对象窗口，返回图形服务的 PID 及其主线程的 TID。

WinIsWindowEnabled 读取窗口自身的 WS_DISABLED 位。WinEnableWindow 更改此位，并同步向被更改的应用程序窗口发送 WM_ENABLE，包括同一会话中的另一个进程。桌面和对象窗口也允许更改状态。图形服务为进程中的子窗口保留其自身的位。使用相同值重复调用不会改变状态和消息队列。

WinEnableWindowUpdate 更改窗口及其子树的可见性，而不发送 WM_SHOW。恢复应用程序窗口的可见性时，图形服务使其整个客户区无效。桌面隐藏时，其表面不参与输出。

WinSetFocus 更改桌面内的焦点，并同步发送 WM_FOCUSCHANGE。焦点丢失时 WinQueryFocus 返回先前的 HWND，获得焦点时返回新的 HWND。销毁窗口会在 WM_DESTROY 之前移除焦点。WinQueryFocus 可锁定返回的 HWND。

WinFocusChange 使用同一个焦点事务，并将标志放在 WM_FOCUSCHANGE 第二个参数的高字中。各标志可独立抑制焦点、选择和激活通知，也可禁止把框架移到最前方。保留原活动框架时，焦点仍可转移到指定窗口。

WinSetActiveWindow 查找目标窗口所属的框架并恢复保存的焦点。首次激活时，FID_CLIENT 或框架本身获得焦点。WinQueryActiveWindow 可以锁定活动框架。标准框架和 WinDefWindowProc 处理 WM_FOCUSCHANGE 并发送 WM_ACTIVATE、WM_SETSELECTION 和 WM_SETFOCUS。WinDefWindowProc 还会验证 WM_PAINT 的更新区域。WinDefWindowProc 在 WM_CALCVALIDRECTS 时将保留的像素向左侧和底部对齐，在 WM_QUERYWINDOWPARAMS 时清零各长度，将系统命令和快捷键转换转发给父窗口，并在 WM_CLOSE 时投递 WM_QUIT。图形服务根据焦点、可见性、启用状态和模态窗口传递硬件按键。

活动框架属于使用自身 HAB 发起调用的线程时，WinIsThreadActive 返回真。状态通过图形 9P 服务查询，且不会锁定窗口。

WinFlashWindow 同步发送 WM_FLASHWINDOW，并返回窗口过程的结果。标准框架使用间隔为 500 毫秒的 PM 队列定时器反转标题栏，无标题栏时反转框架的可见区域。前五次闪烁请求桌面提示音。停止时取消定时器并恢复正常绘制。最小化框架会闪烁默认图标的标题。

WinGetMaxPosition 通过图形 9P 服务读取父窗口的当前大小，并在四周各扩展一个标准边框的宽度。调用向已有标志添加 SWP_MOVE 和 SWP_SIZE，填入位置和尺寸字段，保持窗口的实际几何位置和大小不变。

WinGetMinPosition 通过一次图形 9P 请求在同一父窗口的框架之间预留图标位置。可选的屏幕坐标用于选择桌面网格中的起始位置，已占用时继续寻找。所有位置均已占用时返回失败。成功时写入 QWS_XMINIMIZE 和 QWS_YMINIMIZE，设置最小化样式位，并将图标位置和尺寸写入 SWP。移动窗口和绘制最小化图标属于后续操作。

WinSetWindowPos 和 WinSetMultWindowPos 支持标准框架的 SWP_MAXIMIZE 和 SWP_RESTORE。最大化时将常规矩形保存到 QWS 恢复字段，并使用 WinGetMaxPosition 计算新位置。恢复时读取这些字段，包括应用程序所做的修改。显式指定 SWP_MOVE 或 SWP_SIZE 时，使用传入的位置或尺寸。WM_MINMAXFRAME 处理程序可以取消默认操作。图形 9P 服务在应用位置和框架状态前验证整批记录。

SWP_MINIMIZE 通过同一批处理应用图标位置，并沿用 WinGetMinPosition 的预留位置。最小化时，框架绘制指定图标或默认图标，并隐藏子窗口。WinIconTextWndProc（序号 196）在框架拥有的独立窗口中绘制标题。图标标题最多取标题的前 80 字节，在父窗口范围内居中置于图标下方。标题变化时，窗口会重新调整大小。最小化时，WinFlashWindow 会使图标标题闪烁。还原框架会隐藏标题，并恢复子窗口此前的可见状态。销毁框架也会销毁其标题窗口。 图形服务在绘制各个 PM 窗口时分配对应的像素存储。

WinCreatePointer 将单色 GPI 位图复制到进程拥有的 HPOINTER 句柄。位图下半部分是 AND 掩码，上半部分是 XOR 掩码。两个掩码缩放到系统指针或图标的尺寸。WinDrawPointer 在设备坐标中合成掩码，并遵守呈现空间的裁剪区域。标准框架通过 WM_SETICON 接收句柄，通过 WM_QUERYICON 返回句柄，并在更换图标时重绘已最小化的框架。向 WM_SETICON 传入零可恢复默认图标。WinDestroyPointer 释放进程的句柄。

WinSetPointerPos 和 WinQueryPointerPos 使用图形服务的指针位置。坐标从屏幕左下角测量。WinSetPointerPos 将它们钳制到屏幕边缘，并考虑当前的指针限制区域。

原生 WinLoadPointer 接收已打开的 OS/2 NE 资源模块的 POSIX 文件描述符和数字资源 ID。它加载带 IC 或 PT 头的单色 RT_POINTER 资源，保留热点，并将掩码缩放到系统图标或指针的尺寸。调用保持文件偏移不变，加载后调用方可以关闭描述符。WinQueryPointerInfo 将热点、尺寸类别和两个掩码复制到调用方拥有的 PointerImage 中。其 bitmap() 方法将掩码作为 GPI 位图提供。调用 WinDestroyPointer 后，仍可通过该副本使用位图。

WinQuerySysPointer 接受 PM Build 4.99 的 19 个 SPTR 标识符。当 fLoad 为 FALSE 时，它返回共享句柄。当 fLoad 为 TRUE 时，它返回进程拥有的副本。WinDestroyPointer 释放副本。两种句柄均可用于 WinQueryPointerInfo、WinDrawPointer 和 WM_SETICON。内置单色形状采用桌面的指针或图标尺寸。

WinShowPointer 通过图形 9P 服务更改桌面共享的指针可见级别。隐藏会增加级别，显示会降低级别。在级别为零时再次调用显示会返回 FALSE，级别仍为零。桌面上的各个进程通过 WinQuerySysValue 和 SV_POINTERLEVEL 读取同一数值。在 Hercules 上，首次成功更改级别或选择指针后，服务接管桌面指针。服务在级别为零时绘制选定的指针，并在处理输入、绘图或读取屏幕前恢复下方的像素。当客体负责指针且 SDL Hercules 监视器具有鼠标焦点时，监视器会隐藏宿主指针。

WinSetPointer 为桌面选择系统指针或应用程序指针。图形 9P 服务保存所选形状的掩码和热点，因此释放应用程序的句柄后，当前选择仍保留至下一次切换。即使指针已隐藏，WinQueryPointer 也会返回所选句柄。对于应用程序指针，原进程取得自己的句柄，其他进程取得当前选择有效的共享句柄。向 WinSetPointer 传入零会清除选择，且保持可见级别。

WinCreateAccelTable 创建进程拥有的 ACCELTABLE 副本，并保留代码页。WinLoadAccelTable 通过借用的 POSIX 文件描述符读取 OS/2 NE 文件中的 RT_ACCELTABLE 资源，并保持文件偏移量。向 WinCopyAccelTable 传入空输出指针时，它返回所需字节数，否则在缓冲区容量内复制。WinDestroyAccelTable 释放表句柄。

窗口句柄为零时，WinSetAccelTable 将表绑定到当前队列，否则向指定框架发送 WM_SETACCELTABLE。WinQueryAccelTable 读取该绑定。显式调用 WinTranslateAccel 会将匹配的 WM_CHAR 消息原地转换为 WM_COMMAND、WM_SYSCOMMAND 或 WM_HELP，并保留时间戳和坐标。

WinGetMsg 和 WinPeekMsg 在接收进程中通过 WM_TRANSLATEACCEL 转换硬件键盘输入。焦点窗口可以首先处理消息，随后使用活动框架和队列表。图形 9P 服务按 PMWIN 的请求提供输入来源。应用程序投递的 WM_CHAR 消息保留原始内容。查看而不移除消息时，原始事件仍留在队列中。

WinLoadString 和 WinLoadMessage 通过借用的 POSIX 文件描述符，从 OS/2 NE 文件读取 RT_STRING 和 RT_MESSAGE。函数从资源块的十六个条目中选择一个，为终止零字节保留一个字节，再复制条目数据。资源块缺失或缓冲区容量为零时，缓冲区保持原样。两个调用都保留文件偏移量。

WinSubstituteStrings 通过发送 WM_SUBSTITUTESTRING 展开 %0 到 %9，数字作为第一个参数。空指针保留占位符，空字符串删除占位符，%% 生成一个百分号。结果会截断并为终止空字节留出空间。跨消息队列时，图形 9P 服务从接收进程复制替换字节。

WinSetLastError 替换 PM 线程的 32 位错误 ID，并返回原值。WinGetLastError 返回保存的值并将其清除。即使 HAB 为零，两者也使用调用线程的状态。WinQueryWindowPos 在 HWND 无效时记录错误级别的 PMERR_INVALID_HWND。

WinGetErrorInfo 返回一个新分配的块，其中包含当前 PM 线程最近的详细诊断。原生头部字段为 32 位。消息表存放相对块起点的 16 位偏移。读取或替换数值错误代码会保留详细诊断。WinFreeErrorInfo 释放调用线程拥有的块。WinQueryWindowPos 记录 PMERR_INVALID_HWND 时提供三条消息。

WinWindowFromID 在直接子窗口中搜索，当 ID 匹配时，返回当前 Z 序中最顶层的窗口。WinBeginEnumWindows 保留子窗口的原始顺序。零 HWND 选择桌面窗口。WinGetNextWindow 跳过已销毁的 HWND，并锁定每个返回的窗口，直到以 FALSE 调用 WinLockWindow。在零结果之后，下一次调用重新开始遍历同一快照。图形服务每个会话最多存储 16 个快照。WinEndEnumWindows 释放快照。进程终止释放其快照和锁。

WinCalcFrameRect 向目标窗口过程发送 WM_CALCFRAMERECT，在框架矩形和客户区矩形之间转换。跨消息队列调用时，图形 9P 服务把矩形的副本传给接收方，即使窗口过程返回 FALSE，也会返回修改后的矩形。

内置类 WC_FRAME 接受类常量和名称 "#1"。其矩形计算使用系统设置中的边框、标题栏和对齐尺寸。

WinFormatFrame 按 FID 标识符在 9P 窗口树中查找已有的标准控件，计算其位置和大小，并返回不超过指定容量的 SWP 记录。即使容量为零，也会计算可选的客户区矩形。

WinCreateStdWindow 创建框架和可选的客户窗口。它为可调整大小的边框、标题栏、系统菜单、最小化与最大化按钮区和滚动条窗口分配标准的 FID 标识符，并在框架大小改变时应用布局。标题可通过窗口文本函数访问。

WinTitleBarWndProc 处理独立的 WC_TITLEBAR 窗口和标准框架的标题栏。TBM_QUERYHILITE 和 TBM_SETHILITE 用于读取和修改高亮状态。标准框架在激活状态变化时更新高亮。按下标题栏会请求跟踪框架移动，双击会向队列投递系统命令，将所有者窗口最大化或还原。

WinSizeWndProc 处理标准框架的尺寸调整边框。边框内部对指针命中测试透明。边和角决定调整方向及对应的指针形状。标准框架在移动或调整大小前通过 WM_QUERYTRACKINFO 请求 TRACKINFO，窗口过程可以修改限制或取消操作。

收到 WM_MOUSEMOVE 时，WinDefWindowProc 选择标准箭头。输入字段提供文本指针，尺寸调整边框提供调整指针。控件通过 WM_CONTROLPOINTER 发送控件 ID 和建议的句柄，所有者可返回不同的指针。默认处理会返回建议的句柄。

WinDesktopWndProc 和 WinDesktopWndProc2 共用桌面窗口过程。WM_PAINT 使用 SYSCLR_BACKGROUND 填充更新区域。当没有窗口接收输入时，将指针移动到裸露桌面会选择标准箭头。

WinFrameWndProc 提供 WC_FRAME 使用的同一个窗口过程。增删边框控件后，WM_UPDATEFRAME 重新计算现有控件和客户窗口的位置与大小，并处理待执行的重绘。WM_QUERYBORDERSIZE 将边框尺寸写入当前进程的 POINTL。

在原生边框布局中，WM_QUERYFRAMECTLCOUNT 返回标准控件所需的数组容量，WM_FORMATFRAME 写入实际的 SWP 记录，客户窗口排在最后。客户窗口过程可以提供自定义布局。调整窗口大小及处理 WM_UPDATEFRAME 时，返回的位置通过单个 9P 批次应用。输出数组和输入矩形只在本地窗口过程调用中传递。

WinCreateFrameControls 使用原生 FrameCreateData（FRAMECDATA），为当前线程中的窗口创建标准子窗口。子窗口的初始大小为零，重复调用会创建更多子窗口。创建 WC_FRAME 时，WinCreateWindow 接受相同的结构，控制数据指针为空时会创建标题栏、系统菜单、最小化与最大化按钮区以及可调整大小的边框。FCF_MENU 加载菜单资源。FCF_ICON 和 FCF_ACCELTABLE 使用同一 POSIX 描述符和资源标识符加载图标与快捷键表。框架窗口拥有它加载的图标和快捷键表。缺少这些可选资源时，框架仍可使用。

WinMultWindowFromIDs 为每个 ID 返回最底层的窗口，并统计所有匹配的直接子窗口，包括重复项。WinRegisterClass 允许指定每个窗口数据的大小。图形服务存储它直到 HWND 被销毁，并检查 USHORT、ULONG 和 WinSetWindowBits 掩码的字节偏移边界。QWS_ID 更改搜索树中的 ID。QWL_STYLE 与窗口可见性相关。QWL_HMQ 可读取和更改窗口的消息队列。WinSetWindowULong 和 WinSetWindowBits 接受同一 POSIX 进程中有效的目标 HMQ。新消息由新队列接收，窗口也随新队列销毁。已经投递的消息和尚在运行的计时器仍留在原队列，原队列可以分派这些消息并取消自己的计时器。未完成的同步调用或涉及该窗口的销毁操作可能使队列变更暂时返回忙碌。

移动、缩小、隐藏或销毁子窗口会使父窗口的暴露部分无效。在不调整大小的情况下移动时，子窗口先前被裁剪的部分如果落在可见区域内，也会变为无效。SWP_NOREDRAW 抑制由位置和可见性变化引起的无效化。

WinFillRect 用逻辑表中的颜色填充半开矩形。WinInvertRect 反转像素位。两个函数都在设备坐标中工作，遵守 HPS 裁剪并保留其属性。

WinDrawBorder 在设备坐标中绘制半开矩形的边框，并可填充内部。它支持图案复制、图案异或、目标像素反转和当前区域混合模式。DB_STANDARD 按桌面边框度量缩放边宽；DB_DLGBORDER 使用对话框度量以及活动或非活动标题颜色。绘制遵循 HPS 裁剪并保留其当前位置和绘制属性。

WinDrawText 使用当前 GPI 字体，在世界坐标矩形内排版一行文字。DT_QUERYEXTENT 返回对齐后的边界，不执行绘制。DT_WORDBREAK 返回消耗的源字节数，包括最后一个词之后的空格。助记键标记、半色调、下划线和删除线均遵循文本裁剪。绘制保留 HPS 的当前位置和字符属性。 窗口 HPS 默认使用随附的 Hercules 点阵字体。应用程序可通过 GPI 选择其他字体。

WinTrackRect 使用鼠标或方向键移动轮廓或调整其大小。TRACKINFO 指定边界、网格、边框宽度和键盘步长。Enter 确认矩形，Escape 取消操作。图形服务负责鼠标捕获，并在窗口像素之上合成 XOR 轮廓。WinShowTrackRect 维护嵌套隐藏计数，可通过 SV_TRACKRECTLEVEL 查询。传入窗口 HPS 时，还会应用其裁剪。

WinSetHook 和 WinReleaseHook 管理当前线程消息队列中的应用程序 HK_MSGFILTER。WinCallMsgFilter 优先调用最后注册的回调，遇到第一个非零返回值即停止。模态对话框和跟踪操作分别以 MSGF_DIALOGBOX 和 MSGF_TRACK 调用同一过滤链。销毁队列会清除其过滤器。系统级钩子、DLL 回调和其他钩子类型仍待实现。

WinSetHook 和 WinReleaseHook 还管理当前线程消息队列中的 HK_INPUT。WinGetMsg 和 WinPeekMsg 将选中的 QMSG 连同 PM_REMOVE 或 PM_NOREMOVE 传给钩子，优先调用最后注册的钩子。钩子可以修改交付给应用程序的消息。返回非零值时会停止调用链并重新选择消息。使用 PM_NOREMOVE 时，原始记录仍留在队列中，因此可能再次被选中。WinWaitMsg 只等待消息可用。

WinSetMsgInterest 调用当前队列的 HK_MSGCONTROL 钩子，传入 MCHK_MSGINTEREST、窗口、消息类别及请求的控制值。第一个处理调用的钩子应用策略并给出结果。没有处理程序时，WinSetMsgInterest 返回零。

HK_SENDMSG 在发送方线程中执行，早于 WinSendMsg 调用本地窗口过程或向其他线程发送请求。钩子收到可修改的 SMHSTRUCT，其中包含原生模型字段，另有一个跨线程发送标志。所有已注册的钩子按后注册者优先的顺序执行，接收方收到处理后的消息。

HK_DESTROYWINDOW 在窗口所属线程中调用，调用时 WM_DESTROY 窗口过程已经返回，HWND 仍然有效。属于其他线程的子窗口在其线程通过 9P 处理销毁通知时调用钩子。回调的保留参数为零。

WinMessageBox 创建标准模态消息框并返回选中按钮的 MBID。它使用 PM 控件、系统图标以及带有 MSGF_MESSAGEBOX 的模态消息循环。它支持标准按钮组合、键盘导航和指定默认按钮。如果有取消按钮，按 Escape 即可取消。应用程序模态模式在调用期间禁用所有者窗口。MB_SYSTEMMODAL 使用 9P 图形会话的输入限制，并在返回时恢复先前的系统模态窗口。 MB_ICONHAND 的硬系统模态和完整的系统菜单命令仍待实现。

WinMessageBoxWndProc 公开 WinMessageBox 安装的同一个原生窗口过程。 按钮命令由窗口过程返回零。WinMessageBox 返回所选的 MBID。

HK_HELP 按后注册者优先的顺序调用当前消息队列的帮助钩子，并在首次收到非零返回值时停止。钩子会收到帮助模式、主题、子主题以及使用桌面坐标的矩形。应用程序加速键表处理完毕后，默认的 F1 加速键可触发帮助。普通窗口、框架、菜单和消息框各自为 WM_HELP 提供上下文。 WinCallHelpHook 可直接调用同一队列的钩子链，并传入指定矩形或空指针。

标准按钮过程（WinButtonWndProc）处理 BM_CLICK、选中和高亮状态、默认按钮标志以及单选按钮组的选择。普通按钮将命令、系统命令或帮助消息投递给所有者。复选框和单选按钮同步发送 WM_CONTROL。消息框使用同一个过程。 用户定义按钮通过 BN_PAINT 将临时呈现空间及当前和上一次绘制标志传给本地所有者。 直接创建按钮或从对话框模板加载时，BTNCDATA 指定初始选中和高亮状态。选中的单选按钮参与 Tab 键导航。 普通按钮可显示来自原生 BTNCDATA 句柄或已加载对话框中 #id 资源的位图或图标。BS_TEXT 将文字放在图像下方。 BS_AUTOSIZE 自动设置创建时指定为 -1 的尺寸。BM_AUTOSIZE 根据当前内容调整笔记本按钮的尺寸。 按钮和静态标签根据文本响应 WM_MATCHMNEMONIC。默认对话框处理程序在匹配时移动焦点或激活已获得焦点的按钮，并处理 Tab、方向键、Enter 和 Escape。 Tab 和方向键跳过隐藏或禁用的控件。未设置 BS_NOCURSORSELECT 时，方向键会选中自动单选按钮。

WinStaticWndProc 绘制格式化文本、助记符、分组框、填充矩形、边框和半色调图形。几何控件在收到 WM_HITTEST 时返回 HT_TRANSPARENT。

WC_ENTRYFIELD 使用 WinEditWndProc 编辑单行文本。ENTRYFDATA 设置文本长度上限及初始选区。控件支持按字节偏移选择文本、查询修改状态、只读和插入模式、键盘和鼠标编辑，以及通过剪贴板传输 CF_TEXT。

有焦点的输入字段使用会话的闪烁插入光标。覆盖模式下光标会改变形状，选中文本时光标会隐藏。ES_AUTOTAB 会在追加到末尾的字符填满字段时，将焦点移到对话框中的下一个 Tab 停靠点。

输入字段共享会话的 SV_INSERTMODE 设置。EM_SETINSERTMODE 返回先前的模式，Insert 键用于切换模式。

WC_LISTBOX 使用 WinListBoxWndProc（序号 191）。LM 消息管理列表项的文本和句柄、单选、多选、搜索、行高及顶部项索引。文本指针只可用于同一线程内的同步调用。忽略大小写的搜索对 ASCII 字母进行大小写折叠。控件重用 PM 滚动条，并通过窗口的表示空间绘制。键盘和鼠标输入通过 WM_CONTROL 通知所有者。所有者绘制的列表使用 WM_MEASUREITEM 和 WM_DRAWITEM。

独立的水平、垂直滚动条以及标准框架中的滚动条均由 WC_SCROLLBAR 使用 WinScrollBarWndProc 处理。SBCDATA 提供初始参数，SBM 消息设置滚动范围和滑块位置，SBM_SETTHUMBSIZE 设置滑块的比例大小。控件通过窗口的表示空间绘制，并向 PM 队列投递 WM_HSCROLL 或 WM_VSCROLL。按住箭头或轨道时，重复滚动使用会话设置的延时。

WM_QUERYWINDOWPARAMS 通过 WNDPARAMS 读取 SBCDATA。WPM_CBCTLDATA 为普通滚动条返回 10 字节，为 SBS_THUMBSIZE 返回 14 字节。WPM_CTLDATA 按提供的缓冲区容量复制数据。WM_SETWINDOWPARAMS 更新范围和滑块位置，并接受 SBS_THUMBSIZE 的扩展大小字段。WinStaticWndProc2、WinButtonWndProc2 和 WinScrollBarWndProc2 与各自对应的导出函数调用相同的原生过程。

处理物理指针输入时，图形服务向带有 CS_HITTEST 的窗口发送 WM_HITTEST。收到 HT_TRANSPARENT 后，服务继续检查该窗口后方的窗口。指针捕获优先，投递的消息保留原始事件的坐标和时间。

静态图像控件显示 WinLoadDlg 从 NE 资源加载的位图和图标，也可以按资源编号显示系统图标。SM_SETHANDLE 和 SM_QUERYHANDLE 同步使用进程本地句柄。WM_ADJUSTWINDOWPOS 根据图像调整控件大小。

在对话框模板中，图像资源 ID 可以写成 `#` 加十进制数字，也可以编码成 `0xff` 加两个小端序 ID 字节。 WinCreateWindow 对系统图标接受这两种格式。SM_SETHANDLE 成功时返回传入的句柄。

WinDrawBitmap 以设备坐标在 HPS 裁剪区域内绘制借用的 GPI 位图或其子矩形。它支持缩放、反转、半色调，以及为单色源使用当前图像颜色。HPS 的属性和当前位置保持不变。 按原尺寸绘制时传入 POINTL，使用 DBM_STRETCH 时则传入 RECTL。

GpiLoadBitmap 从已打开的 OS/2 NE 资源模块读取 RT_BITMAP，并保留 POSIX 文件偏移量。GPI 位图使用 LoadBitmap 提供的像素和调色板缓冲区，关闭描述符后仍可使用。宽度或高度为零时保留该轴的原始尺寸。加载失败时保留调用方的缓冲区和输出槽。

WinGetSysBitmap 根据 OS/2 1.x 的二十个系统索引创建可独立修改的 GPI 位图。DCPU-32 为窗口控件、菜单和文件视图提供自己的单色图标。调用方通过 LoadBitmap 提供像素和调色板存储，并用 GpiDeleteBitmap 释放位图。

WinBeginPaint 接受一个 [Paint](win-user/src/pmwin/paint.rs)，其借用的 GPI 呈现空间大小与桌面窗口或其子窗口的客户区一致。对于内存上下文，应用程序首先选择位图，如[客户机示例](programs/src/bin/pmwin-probe.rs)中所示。通过 `/dev/pmqueue`，WinBeginPaint 获取更新区域并将绘制限制在该区域。WinEndPaint 恢复 GPI 状态，并通过 9P 和 Sysmem 以 MONO1 格式传输更改的区域。调用之间的新无效化会保留到下一次 WM_PAINT。如果传输失败，DLL 会再次使该区域无效。

对于栅格 HPS，可以使用 `Paint::new` 包装已有的 GPI 表示空间，也可以通过 `Paint::cached` 传入空的 `CachedWindowPs`，由 WinBeginPaint 打开临时窗口 HPS。如果 HPS 属于另一个窗口，WinBeginPaint 会将更新区域转换到该 HPS 的坐标系，并与当前裁剪区域求交。绘制通过窗口栅格流完成。WinEndPaint 恢复传入的 HPS，并释放临时 HPS。

桌面有独立的更新区域。矩形或区域失效会将其加入桌面更新区域，WinBeginPaint 在打开桌面 HPS 时取走该区域。对象窗口和未定位的隐藏窗口可以取得裁剪区域为空的临时 HPS。

WinInvalidateRegion 将 GPI 区域添加到窗口的待处理更新区域。空 HRGN 表示整个客户区。启用子窗口无效化时，图形服务为每个受影响的后代窗口裁剪并转换区域。服务收到完整的 9P 请求后一次性应用。调用线程中已就绪的 WS_SYNCPAINT 窗口在调用返回前收到 WM_PAINT。

WinValidateRect 从待处理的更新区域中减去指定矩形。传入空指针时，整个区域都标记为有效。启用子窗口验证后，图形服务会将矩形转换为每个后代窗口的客户区坐标，起始窗口为桌面时也适用。WinQueryUpdateRect 和 WinBeginPaint 返回外接矩形。呈现空间将绘制限制在各个需要重绘的矩形内，WinEndPaint 将这些矩形提交给合成器。

WinValidateRegion 从窗口的待处理更新区域中减去 GPI 区域。空 HRGN 将整个区域标记为有效。启用子窗口验证时，图形服务将区域转换为各后代窗口的客户区坐标。服务收到并验证所有矩形记录后才应用请求。

WinQueryUpdateRegion 将待处理更新区域的快照复制到调用方的 GPI 区域，保留彼此分离的矩形，并返回区域复杂度。更新区域仍可供 WinBeginPaint 使用。图形服务在同一请求的所有 9P 读取操作中使用同一份快照。

WinExcludeUpdateRegion 从呈现空间的裁剪区域中减去待处理更新区域，同时保留更新区域。窗口没有待更新区域时保留原裁剪区域。整个窗口都待更新时，裁剪区域为空。与原生 GPI 裁剪编辑函数一样，调用方提供用于保存新裁剪区域的 GPI 区域。

WinLockWindowUpdate 暂停目标窗口及其子窗口的绘制，同时保留其可见性。锁定期间，WinBeginPaint 消耗待处理更新并使用空裁剪区域。其他消息队列通过 `/dev/pmsend` 等待，仍可分派同步消息。传入空 HWND 会解除锁定并将处于显示状态且与屏幕相交的窗口标记为需要重绘。原生调用成功时返回 1。

WinLockVisRegions 为调用方的消息队列持有可嵌套的桌面锁。其他队列在移动、显示、隐藏、变更父窗口或销毁窗口前必须等待。绘制、查询位置和隐藏窗口的初始定位仍可继续。持有锁的队列每次解锁减少一级，队列关闭时释放整个锁。

图形服务通过 `/dev/pmwindowdc/<HWND>` 提供窗口设备上下文。打开的文件持有该窗口的一个上下文。读取该流会返回当前客户区尺寸、可见区域和不透明的 HDC。流命令读写合成器共享表面中的单色像素行片段。销毁 HWND 会撤销其上下文。

WinOpenWindowDC 将调用方提供的 `NativeDc` 与窗口关联，并返回不透明的 HDC。使用设备上下文期间须保留该存储。进程内任一线程均可通过 WinQueryWindowDC 和 WinWindowFromDC 查找同一个 HDC。GpiQueryDevice 返回与呈现空间关联的 HDC。租约有效期间重复打开会失败。销毁窗口会撤销 HDC，DevCloseDC 拒绝关闭窗口设备上下文。

图形服务通过 `/dev/pmwindowps/<HWND>` 为缓存呈现空间分配独立的临时光栅租约。这些租约使用窗口 HDC 的流格式，并可与显式打开的窗口 HDC 共存。关闭临时 fid 会释放相应租约。销毁窗口会撤销其所有租约。 对于设置了 WS_PARENTCLIP 的缓存窗口，流使用以子窗口本地坐标表示的父窗口可见区域。子窗口范围之外的像素可显示在屏幕上，父窗口保存的像素保持原样。

WinGetPS 使用临时租约在调用方提供且地址固定的 `CachedWindowPs` 存储中打开微型呈现空间。页面大小等于显示区域的大小，绘制仍按窗口可见区域在本地客户坐标中裁剪。同一窗口可以同时使用两个呈现空间。WinReleasePS 释放相应租约并清空存储。

WinGetClipPS 为临时 HPS 指定显式裁剪规则。与 4.99 版相同，Z 顺序以目标窗口为基准。PSF_CLIPSIBLINGS 和 PSF_CLIPUPWARDS 排除其上方的窗口，PSF_CLIPDOWNWARDS 排除其下方的窗口。PSF_CLIPCHILDREN 和 PSF_CLIPSIBLINGS 可以组合使用，优先于父窗口和方向裁剪标志。PSF_LOCKWINDOWUPDATE 允许在 WinLockWindowUpdate 锁定期间绘制。

WinGetScreenPS 使用调用方提供的 `CachedWindowPs` 打开覆盖整个显示区域的临时 HPS，接受 HWND_DESKTOP 或桌面窗口句柄。该 HPS 的绘制区域覆盖顶层窗口。锁定桌面更新会暂停绘制。WinReleasePS 释放租约。

WinCreateCursor、WinShowCursor、WinQueryCursorInfo 和 WinDestroyCursor 通过图形 9P 服务管理文本光标。光标初始隐藏。显示或隐藏操作会调整可见性计数，可通过 WinQuerySysValue 查询。光标支持实心、半色调、边框和闪烁样式。WinBeginPaint 暂时隐藏所属窗口的光标，WinEndPaint 恢复光标，计数保持原值。

原生 GPI 窗口光栅适配器将调用方持有的 HDC 与该流关联。适配器在绘制和查询可见性时刷新客户区裁剪，并将相邻写入合并为扫描线片段。客户区尺寸改变时，呈现空间保留其页面设置。

窗口 HDC 读取客户区裁剪范围内当前显示的像素。如果裁剪规则允许绘制覆盖子窗口或同级窗口，绘制结果会立即出现在屏幕上。下一次合成时会恢复被覆盖窗口保存的像素。

WinScrollWindow 在图形服务中移动已保留的像素，返回新露出的区域及其边界，并可将该区域加入待重绘范围。SW_SCROLLCHILDREN 还会移动属于调用队列的直接子窗口。偏移和矩形均使用 PM 客户区坐标。

WinUpdateWindow 为调用方队列中的窗口同步调用 WM_PAINT，前提是更新区域与屏幕以及祖先窗口的客户区相交。它先处理父窗口，再按 Z 序处理后代，并在每次调用前检查当前更新区域。父窗口没有 WS_CLIPCHILDREN 样式且仍需重绘时，后代窗口会等待。窗口过程通过常规绘制 API 将更新区域标记为有效。

图形服务检查 HWND 属主的 PID 和区域边界，在表面大小不变时保留相邻像素，并在 Hercules 上输出窗口。子窗口的表面遵循其祖先的几何形状和可见性，被裁剪到它们的客户区，并按其分支的顺序输出。关闭窗口或队列会删除表面。缓冲区使用四个共享合成器槽，每个槽最多 720 × 348 像素。调用方提供由 CachedWindowPs 支持的 Paint 时，WinBeginPaint 通过窗口的 9P 光栅端点打开临时 GPI 呈现空间。

WinSendMsg 对同一线程中的窗口直接调用窗口过程。对于远程 HWND，同步调用通过 `/dev/pmsend` 进行，并返回窗口过程的结果。发送方等待时，通过其 HMQ 处理传入的同步调用。此类调用绕过已投递消息过滤器，并在队列中保留已投递消息。在地址空间之间，协议将两个 32 位 MPARAM 作为值传输。

WinQueryQueueStatus 返回当前队列的新消息和待处理已投递消息、同步调用、定时器和重绘的掩码。该查询不移除消息，也不更改 WinWaitMsg 状态。硬件输入指示器将在其被投递到 PM 队列后出现。

WinInSendMsg 确定窗口过程是否正在执行来自另一线程的同步投递。该标志在嵌套调用中保留，并在窗口过程返回后恢复。HAB 值不影响结果。

WinQueryVersion 返回在 PMWIN OS/2 4.99 中观察到的值 0x00000A0A。该调用不需要初始化 PM 或创建队列。

WinQuerySysValue 通过图形服务读取桌面系统参数。大小取自设备，而双击时间、按钮交换和光标闪烁速率与 Win32 会话设置匹配。WinSetSysValue 仅更改可写参数。WinAlarm 使用这些设置中所选信号的持续时间和频率，并通过现有扬声器端口发送信号。

WinQuerySysColor 读取系统 RGB 颜色。WinSetSysColors 接受顺序 RGB 表或索引与 RGB 对。图形服务将表作为整体应用，向桌面的子窗口投递 WM_SYSCOLORCHANGE，并在投递后安排重绘。WinBeginPaint 为 GPI 获取当前调色板，WinFillRect 将其用于系统索引。与已验证的 OS/2 4.99 构建中一样，使用 LCOL_RESET 和空表调用会保留当前颜色。

WinSetSysModalWindow 在共享图形会话中设置系统模态窗口。模态期间的物理按键和鼠标按钮会进入模态窗口或其子窗口的 PM 队列。其他窗口的队列继续接收应用程序消息。WinQuerySysModalWindow 返回当前窗口，并根据请求保持它直到调用 WinLockWindow。

WinSetCapture 将指针固定到 PM 窗口或线程队列。WinQueryCapture 返回捕获窗口，并根据请求保持它直到调用 WinLockWindow。释放捕获时，图形服务根据当前指针位置重新确定 WM_MOUSEMOVE 的接收者。

WinGetPhysKeyState 通过图形服务按扫描码读取硬件状态。高位指示按键是否被按住，低位报告新的按下并在读取时清除。

WinGetKeyState 从队列表读取虚拟键。WinSetKeyboardStateTable 在应用程序和服务之间复制整个 256 字节表。接收硬件消息会更新逻辑键和按钮。硬件状态可通过 WinGetPhysKeyState 独立获取。

WinEnablePhysInput 设置桌面是否将硬件键盘和鼠标事件加入队列，并返回先前的状态。WinIsPhysInputEnabled 通过 9P 从图形服务读取该状态。禁用事件入队后，物理键状态和指针位置仍然更新。应用程序仍可投递消息和移动指针。

WinQueryProcessCP 返回来宾 PM 进程的默认代码页 IBM 437。WinSetCp 和 WinQueryCp 通过 9P 访问图形服务保存的队列状态。每个队列的初始代码页为 437，可以独立选择 437、850 或 1004。WinQueryCpList 还包含可用于转换的代码页。WinCpTranslateChar 和 WinCpTranslateString 保留目标代码页中可表示的字符，并将无法表示的字符替换为字节 `0xff`。

图形服务将硬件 WM_CHAR 消息中的字符字节转换为队列的代码页。WinCompareStrings 使用指定国家的排序规则，WinUpper 和 WinUpperChar 使用相应的大写映射。国家代码 0 选择美国规则。对于代码页 500 和 1004，与 CP850 共有的字符使用 CP850 排序权重。WinNextChar 和 WinPrevChar 在受支持的单字节字符串中移动，并分别遵守字符串结束和起始边界。

WinRegisterWindowDestroy 更改窗口的注册计数器。当计数器为正时，WinDestroyWindow 在 WM_DESTROY 之前同步向桌面窗口投递 WM_OTHERWINDOWDESTROYED。该消息携带正在销毁的窗口的 HWND。

WinBroadcastMsg 向选定窗口发送同步或延迟消息。图形服务在投递前固定接收者列表，BMSG_POSTQUEUE 模式向每个活动队列投递一条 HWND 为空的消息。

WinQueryWindowTextLength 通过带 WPM_CCHTEXT 标志的 WM_QUERYWINDOWPARAMS 向窗口过程请求长度。从另一线程或进程调用时，接收者在其自己的内存中创建 WNDPARAMS。仅数值结果通过 9P 返回。

WinSetWindowText 使用 WPM_TEXT 标志调用 WM_SETWINDOWPARAMS。跨进程调用通过 POSIX 和 9P 分块投递字符串。服务仅在完整传输后调用接收者，并且只有接收者的队列可以通过调用标识符读取缓冲区。

WinQueryWindowText 使用 WPM_TEXT 和 WPM_CCHTEXT 标志调用 WM_QUERYWINDOWPARAMS。在远程调用中，服务在请求的容量内收集文本，并在窗口过程响应后将其返回给调用者。

WinSubclassWindow 为单个 HWND 替换窗口过程并返回先前的窗口过程。当投递到同一进程的另一线程队列时，替换也适用。注册类会为新窗口保留原始过程。

WinSendDlgItemMsg 通过 WinWindowFromID 按 ID 查找子窗口，并通过 WinSendMsg 同步调用其窗口过程。WinSetDlgItemText 使用相同的窗口查找，并通过 WinSetWindowText 传递字符串。WinQueryDlgItemText 为找到的窗口调用 WinQueryWindowText。WinQueryDlgItemShort 将十进制文本转换为 16 位值，并在后缀无效时保留数字前缀。WinSetDlgItemShort 将有符号或无符号 16 位值转换为十进制 ASCII 字符串。

WinQueryWindowPtr 和 WinSetWindowPtr 在窗口的保留内存中读取和写入指针值。对于索引 QWP_PFNWP，窗口过程的地址存储在进程自己的注册表中。

WinMapDlgPoints 将对话框坐标转换为像素并转换回来。对于使用系统字体 8×8 的 PM 模式，水平单位等于字符单元宽度的四分之一，垂直单位等于其高度的八分之一。

WinCreateDlg 从原生字节缓冲区读取模板。WinLoadDlg 通过借用的 POSIX 文件描述符读取 OS/2 NE 资源并保持文件偏移。两者都通过图形 9P 服务创建窗口树，在 WM_INITDLG 之前展开替换标记，并在创建失败时回滚。此路径支持已注册的类以及内置的 WC_FRAME、WC_STATIC 和 WC_BUTTON。

WinProcessDlg 在模态循环中分发 PM 消息，并恢复由它禁用的所有者窗口。WinDismissDlg 隐藏对话框并保存结果，也可在 WM_INITDLG 中调用。WinDefDlgProc 收到 WM_COMMAND 时用命令标识结束对话框。WM_QUIT 以 DID_CANCEL 结束循环，并重新放入队列。WinDlgBox 从 NE 资源加载对话框，运行模态循环，并在退出时销毁窗口。

Rust PM 菜单解析器从字节序列或 RT_MENU 类型的 NE 资源读取版本 0 模板。它保留各子菜单的代码页，读取打包的菜单项标志和标签，并检查嵌套模板的长度和菜单项数量。

WinCreateMenu 根据指定长度的模板创建 PM 菜单。WinLoadMenu 通过 POSIX 描述符读取模板，并保留文件偏移量。父窗口拥有菜单，各子菜单是由包含它的菜单拥有的对象窗口。FCF_MENU 将资源附加为标准框架控件。本地同步消息可查询、插入和编辑菜单项。MM_REMOVEITEM 解除子菜单的关联并保留其窗口，MM_DELETEITEM 则销毁子菜单。GPI 绘制菜单标签、助记键和分隔线。框架较窄时，菜单栏会换行。键盘和指针操作使用菜单的可见布局。菜单暂时取得焦点和指针捕获，并在退出时恢复。所有者可以通过 WM_MENUSELECT 否决命令。对于 MIS_OWNERDRAW 项，所有者通过 WM_MEASUREITEM 指定尺寸，并通过 WM_DRAWITEM 在菜单项的裁剪区域内绘制。对于 MIS_BITMAP 项，WinLoadMenu 在同一 NE 模块中查找二进制或十进制资源 ID。GPI 绘制载入的位图，菜单布局计入位图尺寸。

MUWNDPROC 公开原生 WC_MENU 窗口过程。MM_ISITEMVALID 检查菜单项是否可以选择，并可搜索子菜单。禁用标题会阻止访问已关闭的子菜单，正在操作的子菜单仍可访问。4.99 实现中的第二个消息参数为保留参数。

对于本地 MIS_BITMAP 项，可将有效 GPI Bitmap 的地址作为原生句柄传入 MM_INSERTITEM、MM_SETITEM 或 MM_SETITEMHANDLE。菜单在同步调用期间复制像素和调色板，调用返回后即可释放原位图。句柄相同时，MM_SETITEM 保留原副本。MM_SETITEMHANDLE 更新副本，传入零句柄时清除图像。带指针的菜单消息仅用于本地同步调用。

Rust PM 对话框模板读取器校验 OS/2 NE 的 RT_DIALOG 资源，包括条目树和类名、文本及控件数据的偏移。读取器按模板顺序返回条目，并保留原始代码页中的文本字节。

WinEnumDlgItem 按 Z 序枚举对话框的直接子窗口。起始 HWND 可以属于嵌套窗口。图形服务在查找操作期间根据需要锁定选定的 HWND。

WinQueryQueueInfo 返回 PID、TID 和队列容量。HMQ_CURRENT 表示调用线程的队列。不完整的请求仅复制结构中请求的整数字。

WinOpenClipbrd 代表线程获取图形会话的共享剪贴板。等待繁忙的剪贴板通过 POSIX poll 进行，并允许传入的同步 PM 消息。WinCloseClipbrd 释放获取，WinEnumClipbrdFmts 独立于剪贴板获取从共享存储枚举格式。

WinQueryClipbrdFmtInfo 通过 Win32 应用程序使用的同一缓冲区报告格式属性。无需获取缓冲区即可进行查询。如果格式不存在，则保留输出值。PM 报告其对应的格式编号以及平坦地址空间中文本的 CFI_POINTER。

WinSetClipbrdData 从内存范围存储文本和任意数据，并接受位图和图元文件作为 GPI 对象。对象成功传输后，除非应用程序指定了 CFI_OWNERFREE，否则释放原始句柄。位图传输调色板、物理尺寸和图像行。WinQueryClipbrdData 将对象恢复到接收者的内存中或返回所需大小。标准 PM 图形格式使用它们自己的表示。文本和用户数据与 Win32 一起存储在共享缓冲区中。

9P 服务在完全接收写入后同时发布数据和标志。延迟格式会在属主处触发 WM_RENDERFMT。PMWIN 在通过 POSIX poll 等待时处理队列消息。

WinSetClipbrdOwner 独立于剪贴板获取分配属主。WinQueryClipbrdOwner 可以锁定返回的 HWND。WinEmptyClipbrd 向属主投递 WM_DESTROYCLIPBOARD 并清除数据。当属主窗口被销毁时，PMWIN 向其发送 WM_RENDERALLFMTS 并释放所有权。

WinSetClipbrdViewer 分配单个 PM 查看器并立即向其投递 WM_DRAWCLIPBOARD。WinQueryClipbrdViewer 可以锁定 HWND。WinCloseClipbrd 在缓冲区更改后投递通知。当窗口被销毁时，注册被移除。Win32 应用程序为共享缓冲区保留自己的查看器链。

WinCreateAtomTable 和 WinQuerySystemAtomTable 通过 POSIX 和 9P 向应用程序开放私有和共享原子表。名称区分大小写，数字原子不占用条目。WinAddAtom 和 WinDeleteAtom 更改引用计数。私有表在进程终止时释放。会话保留 32 个表（包括系统表）以及 256 个长度最多为 255 字节的名称。大小和桶计数参数保留在签名中。

WinGetCurrentTime 通过 POSIX 单调时钟返回自系统启动以来的毫秒数。与 OS/2 4.99 中一样，该调用不依赖于传入的 HAB，也不依赖于队列是否存在。

WinStartTimer 创建或更新窗口定时器。当 HWND 为空时，图形服务分配一个线程定时器 ID。WM_TIMER 通过队列过滤器传递，错过的间隔被合并为单个待处理消息。WinWaitMsg 在新的 WM_TIMER 上唤醒。在未移除的情况下窥视后，该实例不再唤醒 WinWaitMsg。WinStopTimer 删除定时器以及待处理通知。对于阻塞读取，DLL 通过 9P 获取最近合适的截止时间，并将剩余时间传递给 POSIX poll。

运行 `make -C os pmwin-check` 构建 DLL 和客户机镜像。[客户机程序](programs/src/bin/pmwin-probe.rs) 通过 POSIX 和 9P 从归档中加载 `/native/PMWIN.DLL`，按名称和序号匹配地址，并验证从另一个进程发送。 [图形服务器](user/src/ninep/pm_queue.rs) 按过滤器执行选择，并通过 POSIX poll 报告其就绪状态。单个会话最多持有 24 个队列，并保留最多 256 个条目。微内核提供隔离和 IPC。

[RECTL 操作](win-user/src/pmwin/rect.rs) 包括构造、复制、比较、偏移、膨胀、交集、并集和减法。该结构存储四个 LONG。与原始 4.99 中一样，WinCopyRect 复制所有位，几何操作使用低有符号字。左边缘和下边缘包含在矩形中。上边缘和右边缘被排除。WinMakeRect 和 WinMakePoints 就地将会坐标转换为有符号字。
