[English](pm-desktop.md) · [Русский](pm-desktop.ru.md) · 简体中文 · [日本語](pm-desktop.ja.md)

# 原生 PM 桌面

准备好[客户机工具链](../tools/rustc-dcpu32/README.md)和 SDL3 后，运行 `make -C os pm-desktop`。系统启动后显示桌面任务窗口。通过 **Starter** 打开其他程序。仅构建映像和归档时，运行 `make -C os pm-desktop-image`。 运行 `make -C os pm-desktop-check` 可执行无界面的客户机检查。

运行 `make -C os pm-desktop-gpu` 可在单个 VirtIO GPU 窗口中查看桌面。PM 将不透明控件绘制到本地缓冲区，再通过 Sysmem 和 9P 提交发生变化的矩形。图形服务将单色合成结果显示在 Hercules 上，并将发生变化的矩形以 XRGB8888 格式传输到可选的 GPU 输出。

如果 VirtIO-GPU 支持调整叠加平面的位置，图形服务可以将符合条件的最上层不透明图层放到硬件平面上。移动内容未变的图层时，只需更新平面坐标。运行上述任一桌面启动命令时，可添加 `PM_SYSTEM_FONT=/absolute/path/to/font.ttf` 来安装 OpenType 桌面字体。[PM 系统字体和区域设置](gdi.zh-Hans.md)

图形服务会在最多 1 毫秒内合并 PM 扫描输出更新，再提交给 VirtIO-GPU。硬件输入和文本光标闪烁引起的更新仍会立即提交。

| 程序 | 操作 |
| --- | --- |
| `pmexec [程序 [参数 ...]]` | 选择工具，或输入 POSIX 可执行文件路径及参数。引号将文本组合为一个参数，反斜杠转义下一个字符。纯程序名通过 `PATH` 查找。 |
| `pmfile [目录]` | 浏览目录、运行原生程序、建目录、复制或移动条目，以及删除文件和空目录。为 **Go to**、**New folder**、**Copy to** 或 **Move to** 输入目标路径。复制、移动和删除需要再次按下同一按钮确认。替换行为遵循已有的复制和重命名规则。 |
| `pmcpl` | 选择设置，输入新值并按 **Apply**。鼠标主键、双击间隔和光标闪烁设置在会话内共享。**Test bell** 使用客户机扬声器。 |
| `pmshell` | 列出有标题的应用窗口。**Switch** 激活所选窗口，**End task** 请求关闭，**Refresh** 刷新列表。 |
| `pmspool [队列目录]` | 输入 IBM_Q_STD 元文件的绝对路径并按 **Submit file**。**Print** 启动队列处理。**Cancel job** 在确认后移除等待中或失败的作业，**Retry job** 将失败的作业重新排队。默认私有队列目录为 `/tmp/pm-print-UID`。 |

按 Tab 或 Shift+Tab 移动焦点，在列表项上按 Enter 执行第一项操作。若要在重启后保留队列，请在可写存储上选择私有目录。

[程序入口](programs/src/bin/pmshell.rs)调用[共享应用逻辑与 POSIX 适配器](programs/src/pm_apps/mod.rs)。[窗口适配器](programs/src/pm_apps/view.rs)使用 PMWIN 控件和 PMGPI 绘图。图形会话及文件系统均通过[客户机 9P 命名空间](9p.zh-Hans.md)访问。[打印队列处理程序](programs/src/bin/gpi-spooler.rs)领取已就绪的文件，通过 `/dev/lpt1` 发送到打印机。
