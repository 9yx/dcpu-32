[English](README.md) · [Русский](README.ru.md) · 简体中文 · [日本語](README.ja.md)

<a id="интерфейс-гостевого-процесса"></a>

<a id="guest-process-interface"></a>

# 客户机进程接口

Rust 应用程序调用 `dcpu32_user::write(fd, bytes)` 和 `dcpu32_user::getpid()`。短写操作通过寄存器传递最多八个字节。对于更大的写入，控制台和常规文件通过 IPC 缓冲区每次调用最多接受 4096 个字节。如果部分数据已经传输，而下一个操作失败，客户端返回已传输的字节数。操作编号和字序在 [IPC 协议](src/protocol.rs) 中描述。

`getpid()` 直接从微内核获取进程 PID。用于 IPC 并用于验证互斥锁所有者的已调度任务 ID 由单独的调用 `CURRENT_TASK_ID` 返回。对于使用较旧内核的镜像，客户端通过 POSIX 服务器存储路径。[进程 ABI](../abi/src/process.rs)

服务器为每个启动客户端维护一个单独的 32 描述符表。槽位 0 为从 UART 读取而打开，槽位 1 和 2 指向同一个用于写入的已打开控制台。`dup` 返回最低的空闲编号，`dup2` 重新分配指定的槽位，`close` 释放一个引用。同一打开文件的副本共享位置，每个新的 `open` 从零开始。该表位于 [descriptors.rs](src/descriptors.rs)。

`posix_close(fd, 0)` 按照与 `close(fd)` 相同的规则释放描述符。两个调用都在向信号处理程序投递之前完成关闭，因此 `POSIX_CLOSE_RESTART` 等于 0。使用非零标志时，有效的描述符被关闭，之后调用返回 `EINVAL`。[C 头文件](include/unistd.h) · [POSIX close 和 posix_close](https://pubs.opengroup.org/onlinepubs/9799919799/functions/posix_close.html)

在 C 中，调用 `close` 和 `posix_close` 在发送描述符关闭请求之前检查是否有待处理的取消。当线程终止时，库在清理处理程序和线程数据析构函数之前禁用取消。即使终止在取消请求之后开始，这些函数也可能关闭描述符。[客户机检查](tests/pthread-cancel-close.c)

对于短读取，终端通过寄存器传递最多八个字节。较长的读取和 `readv` 使用 IPC 缓冲区。零请求不等待输入。对于无效的描述符或不正确的访问模式，返回 `EBADF`。当 UART 为空时，服务器启用设备中断并等待内核通知。[UART 驱动](src/bin/posix-server.rs) · [空闲与唤醒检查](../tests/console-read.py)

默认情况下，`read` 等待行结束。DEL 擦除最后一个字节，Ctrl-U 清除该行，Ctrl-D 终止当前行或在空行上返回零。Enter 从 CR 转换为 LF。每次调用 `read` 或 `readv` 最多返回一行。未能放入应用程序缓冲区的那部分行保留给下一次调用。一行最多容纳 255 字节数据加上终止字节。如果内核拒绝写入缓冲区，该行仍可供读取。[终端规范](src/terminal.rs) · [模拟器检查](../tests/terminal.py)

`tcgetattr` 和 `tcsetattr` 可通过 Rust 和 [termios.h](include/termios.h) 使用。在规范模式下，即使 `ECHO` 关闭，`ECHONL` 也会输出换行符，并且 `ECHO` 和 `ECHOK` 的组合会在用 `VKILL` 字符擦除行后添加换行符。要切换到无输入转换的逐字节模式，请将 `c_iflag` 和 `c_lflag` 清零。`TCSAFLUSH` 重置保存的行和 UART 接收队列。

`tcsendbreak(fd, duration)` 检查终端描述符并应用针对后台进程的 `SIGTTOU` 规则。标准控制台传输字节流，因此对于任何 `duration`，该调用完成而不发送 BREAK。[POSIX tcsendbreak](https://man7.org/linux/man-pages/man3/tcsendbreak.3p.html)

`cfsetispeed`、`cfsetospeed` 和 `cfsetspeed` 修改本地 `termios` 结构。成功的 `tcsetattr` 将其应用于共享虚拟控制台。例如，输出速度为 `B9600` 的 `cfsetispeed(&attrs, B0)` 将输入速度设置为 9600 波特。默认情况下，两个速度均为 38400 波特；可使用从 `termios.h` 到 230400 波特的值。虚拟 UART 立即传输字节，并在输出 `B0` 时保留交换。新字段编码在现有 32 字节 ABI 的 `c_cflag` 中。来自旧应用程序的请求保留已设置的速度。[Rust API](src/termios/speeds.rs) · [UART DCPU-32](../../docs/platform.zh-Hans.md#консоль-uart) · [客户机检查](src/bin/termios-speed-probe.rs)

启用 `ICANON` 和 `IEXTEN` 后，`VWERASE` 字符（默认为 Ctrl+W）擦除尾随空格和制表符，然后擦除最后一个词。`c_cc[VWERASE]` 中的零禁用此命令。ERASE、KILL 或 EOF 之前的反斜杠允许将相应字节传递给应用程序。两个标志在启动时均启用。`stty -iexten` 和 `stty werase '^W'` 在 shell 中可用。[POSIX 通用终端接口](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html) · [终端规范](src/terminal.rs)

在同一模式下，`VLNEXT`（默认为 Ctrl+V）按字面输入下一个字节。这允许将 Ctrl+C、Ctrl+S、CR 或 LF 插入当前行。下一个字节通过 `ISTRIP`，并且对其跳过其余转换、信号、流控制和行结束识别。输入重置取消待处理的 `VLNEXT` 操作。它可以通过 `stty lnext '^V'` 重新分配或通过 `stty lnext undef` 禁用。[Linux N_TTY](https://raw.githubusercontent.com/torvalds/linux/v6.12/drivers/tty/n_tty.c) · [客户机测试](src/bin/terminal-timing-probe.rs)

启用 `ECHO` 和 `ECHOCTL` 后，作为数据接收的控制 ASCII 字节显示为 `^C`、`^[` 或 `^?`。制表符和普通换行符直接显示，而字面 LF 显示为 `^J`。`ECHOE` 擦除此类回显的两个字符。`ECHOCTL` 在启动时启用，`stty -echoctl` 恢复逐字节回显。该设置影响输入的显示。[终端规范](src/terminal.rs) · [客户机测试](src/bin/terminal-timing-probe.rs)

使用 `ISIG` 时，`VQUIT` 字符向控制终端的前台进程组全体发送 `SIGQUIT`。默认情况下，这是 Ctrl+\ （字节 `0x1c`）。程序可以通过将 0 写入 `c_cc[VQUIT]` 来更改该字符或禁用它。与 `VINTR` 和 `VSUSP` 一样，`NOFLSH` 标志在信号投递时保留累积的输入。[客户机作业控制测试](src/bin/foreground-probe.rs)

`isatty(fd)` 确定描述符是否与终端关联。在 Rust 中，打开的文件或管道给出 `Ok(false)`，关闭的描述符给出 `EBADF`。在 C 中，`isatty` 返回 0 并分别将 `errno` 设置为 `ENOTTY` 或 `EBADF`。`tcgetsid(fd)` 返回进程的控制终端所属会话的 SID。在 `setsid()` 之后，继承的控制台描述符仍然是终端，并且 `tcgetsid` 返回 `ENOTTY`。[POSIX isatty](https://pubs.opengroup.org/onlinepubs/9799919799/functions/isatty.html) · [POSIX tcgetsid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcgetsid.html)

`ctermid` 返回当前会话的控制终端路径，即使 stdin 被重定向。如果没有控制终端，Rust 返回 `Err(ENOTTY)`，C 接收空字符串。在 Rust 中，`ttyname(fd, &mut buffer)` 写入打开设备的路径，例如 `/dev/console` 或 `/dev/pts/1`。在 C 中，`ttyname_r` 用于调用者的缓冲区，并直接返回错误码。在 `setsid()` 之后，打开描述符的名称被保留，而重新打开 `/dev/tty` 取决于当前会话。`L_ctermid` 和 `TTY_NAME_MAX` 的大小包括终止 NUL。[POSIX ctermid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ctermid.html) · [POSIX ttyname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ttyname.html)

`getlogin()` 和 `getlogin_r()` 通过控制终端返回登录名。对于初始控制台（SID 1），客户机库通过文件服务读取文件 `/etc/console-login`。该文件的所有者为 UID 0，对组和其他用户关闭写入，并包含一个由 ASCII 字母、数字、点、连字符或下划线组成的名称。对于 PTY，库打开 `/dev/tty`，并将从设备名和 SID 与 `utmpx` 数据库中的记录 `USER_PROCESS` 进行匹配。具有有效 UID 0 的登录程序将 SID 写入 `ut_pid`，将设备名 `pts/N` 写入 `ut_line`。读取时，也接受 `/dev/pts/N`。查找不会移动 `getutxent()` 游标。更改 UID 并重定向标准描述符会保留会话名。没有控制终端时，调用返回 `ENXIO`；没有登录记录时，返回 `ENOENT`。在 C 中，`getlogin_r` 直接返回错误码，并需要为 NUL 留出空间。此大小可通过 `sysconf(_SC_LOGIN_NAME_MAX)` 获得。在 Rust 中，使用 `dcpu32_user::login::getlogin(&mut buffer)`。[实现](src/login.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getlogin.html)

`open()` 和 `openat()` 接受 `O_NOCTTY`。会话首进程可以在没有此标志的情况下打开一个空闲的 PTY 从设备并获得控制终端。此会话中后续打开 `/dev/tty` 通过 9P 访问同一从设备流。使用 `O_NOCTTY` 时，打开操作保留当前绑定。没有控制终端时，`open("/dev/tty", …)` 返回 `ENXIO`。对于常规文件，该标志被忽略。[客户机 PTY 检查](tests/pty.c) · [POSIX open](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open.html)

对于控制 PTY，后台读取检查 `SIGTTIN`，后台写入使用 `TOSTOP`，设置控制检查 `SIGTTOU`。当延迟的读取、写入或设置控制恢复时，微内核重新检查进程组状态。[规则与 9P 路由](../9p.zh-Hans.md#экспорт-псевдотерминалов)

在 PTY 从设备上，`tcdrain`、`TCSADRAIN` 和 `TCSAFLUSH` 等待挂起的回显传输到主设备侧。已可供读取的字节被视为已投递。等待绑定到原始打开的 PTY。在 `TCSAFLUSH` 模式下，未读输入在回显传输之后、属性更改之前被丢弃。[客户机检查](tests/pthread-pty-drain.c)

`tcgetwinsize` 和 `tcsetwinsize` 读取和设置逻辑控制台大小（以行和列计）。初始值对应于 24 行、80 列的 VT510 屏幕。更改会立即通过此控制台的其他描述符可见，并向后台进程组发送 `SIGWINCH`。再次设置相同大小不会发送信号。来自后台进程组的更改受 `SIGTTOU` 规则约束。逻辑大小存储在客户机操作系统中。物理窗口大小由模拟器前端单独控制。[POSIX tcgetwinsize](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcgetwinsize.html) · [POSIX tcsetwinsize](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcsetwinsize.html)

在 C 中，`posix_devctl(fd, command, data, size, NULL)` 通过相同的 POSIX 服务操作控制终端。命令 `DCPU32_DCMD_TCGETATTR` 和 `DCPU32_DCMD_TCSETATTR` 使用 `struct termios`，而 `DCPU32_DCMD_TCGETWINSIZE` 和 `DCPU32_DCMD_TCSETWINSIZE` 使用 `struct winsize`。设置属性立即生效（`TCSANOW`）。传入的大小不得小于结构体大小。该函数直接返回错误码并保留 `errno`。输出参数 `device_info` 不用于这些命令。[头文件](include/devctl.h) · [客户机检查](tests/devctl.c) 可通过 `sysconf(_SC_DEVICE_CONTROL)` 检查支持情况。

在输入时，`ISTRIP` 清除最高有效位。`IGNCR` 丢弃 CR 并优先于 `ICRNL`，后者将 CR 转换为 LF。`INLCR` 将接收到的 LF 转换为 CR。已处理的字节进入读取队列。属性更改影响后续接收。

使用 `OPOST` 时，`ONLCR` 标志输出 CR LF 而不是 LF，`OCRNL` 输出 LF 而不是 CR，`ONOCR` 在零列跳过 CR，`ONLRET` 在 LF 时重置列。每个替换只应用一次。终端 `write`、`writev` 以及键入字符的回显使用这些规则。默认情况下，`OPOST` 关闭。这些转换应用于客户机 UART 的输出。当连接到真实 TTY 时，`--console` 保留主机自身的输出设置。[终端规范](src/terminal.rs) · [POSIX 通用终端接口](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html)

在非规范模式下，`VMIN` 设置字节阈值，`VTIME` 设置以十分之一秒为单位的间隔。当两者均为零时，读取立即返回可用数据。当 `VMIN` 为零时，定时器在读取开始时启动，当间隔到期且没有输入时，返回 0。当 `VMIN` 为正时，读取等待达到阈值，受用户缓冲区大小限制。如果 `VTIME` 也为正，第一个字节启动定时器，后续字节重新启动它。当间隔到期时，返回累积的字节。`O_NONBLOCK` 优先，并且当队列为空时返回 `EAGAIN`。

`tcflush(fd, TCIFLUSH)` 丢弃未读输入，包括该行的剩余部分和 UART 队列。`TCOFLUSH` 丢弃待处理的输出，`TCIOFLUSH` 清除两个队列。虚拟 UART 在写入寄存器时完成传输。`tcdrain(fd)`、`TCSADRAIN` 和 `TCSAFLUSH` 等待接收到的输出已被传输或丢弃。`tcdrain` 支持延迟取消。已经在等待系统控制台输出的调用在传输完成后完成，即使另一个线程关闭并复用了描述符编号。来自同一进程线程的调用独立等待，因此取消一个线程不会释放其他等待。从控制台读取时，等待的线程持有打开的打开描述，直到调用完成，即使另一个线程关闭或复用了其编号。[从工作线程读取](tests/pthread-cancel-console-read.c) 当输出停止时，工作线程使用保存的部分字节和原始打开描述进行等待。取消会释放其等待而不写入该部分。[从工作线程写入](tests/pthread-cancel-console-write.c) [客户机检查](tests/pthread-cancel-terminal.c) 来自后台进程组的队列管理在相同规则下使用 `SIGTTOU`，与 `tcsetattr` 相同。如果进程组在等待系统控制台输出时进入后台，微内核在完成 `tcdrain`、更改属性和写入之前重复检查。对于写入，使用 `TOSTOP` 的当前值。[客户机检查](tests/console-job.c) 工作线程可以读取和更改属性、更改窗口大小并调用 `tcflow`、`tcflush` 和 `tcsendbreak`。在 `TCSADRAIN` 和 `TCSAFLUSH` 模式下，服务在调用时保存已检查的属性，并在输出后将其应用到原始终端，即使另一个线程复用了描述符编号。`TCSAFLUSH` 在应用之前清除未读输入。[延迟属性更改](tests/pthread-terminal-attrs.c) [从工作线程控制](tests/pthread-terminal-controls.c) [C 头文件](include/termios.h) · [POSIX tcflush](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcflush.html) · [POSIX tcdrain](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcdrain.html)

`tcflow(fd, TCOOFF)` 暂停输出，`TCOON` 恢复输出。启用 `IXON` 时，输入 `VSTOP` 和 `VSTART`（默认为 Ctrl+S 和 Ctrl+Q）停止和恢复输出。`IXANY` 允许普通输入字节释放来自 `VSTOP` 的暂停。应用程序的暂停由 `TCOON` 释放。`TCIOFF` 和 `TCION` 立即将配置的字节 `VSTOP` 和 `VSTART` 发送到 UART。在暂停期间，普通写入等待，`O_NONBLOCK` 返回 `EAGAIN`，`poll` 释放 `POLLOUT`。回显单独累积，最多 1024 字节。[POSIX tcflow](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcflow.html)

启用 `IXOFF` 时，当输入队列中累积 768 字节时终端自动发送 `VSTOP`，当其中剩余 256 字节或更少时发送 `VSTART`。即使在普通输出暂停期间，控制字节也直接通过 UART。在规范模式下，编辑器首先处理可用字符，以便未完成的行可以接收分隔符。禁用该模式时，如果终端之前停止了发送方，则发送保存的 `VSTART`。流控制假定发送方对传输的字节作出响应。[终端规程](src/terminal.rs) · [POSIX 通用终端接口](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html)

POSIX 服务在单个事件循环中接受 UART 和超时。属性缓冲区占用 29 字节。C 结构 `termios` 的大小（包括对齐）为 32 字节。构建 C 应用程序时，请使用相同版本的头文件和库。服务器接受先前的缓冲区长度和短请求，保留其中缺失的字段。在缓冲区请求中，设置头部第 31 位的客户端可使用 `ECHOCTL`。[协议](src/protocol.rs) · [终端处理程序](src/server/terminal_io.rs)

<a id="файлы-на-диске"></a>

<a id="files-on-disk"></a>

## 磁盘上的文件

从包含常规文件的目录构建卷，并将其附加到应用程序的启动镜像。

```sh
tar --format=ustar -C root-files -cf target/os/files.ustar .
target/release/dcpu32 run target/os/system.bin 500000 --ram-mib 16 --disk-ro target/os/files.ustar
```

应用程序通过 `open(path, O_RDONLY)` 打开文件，并调用 `read` 或 `lseek`。绝对路径从卷的根目录开始，相对路径从进程的工作目录开始。要遍历归档中的嵌套目录，需要这些目录的条目。文件位置为 64 位。在 EOF 处，读取返回零。根卷 `ustar` 可用于读取。[卷格式](src/archive.rs)

读取 9 字节或更大的常规文件时，库以最大 4096 字节的块传输数据。客户端仅允许内核在请求期间将响应写入所选缓冲区。内核检查地址、权限和页边界，服务器按成功写入的字节数推进文件位置。短读取使用寄存器响应。[读取客户端](src/client.rs) · [端到端缓冲区测试](../tests/file-io.py)

<a id="запись-в-tmp"></a>

<a id="writing-to-tmp"></a>

## 写入 /tmp

`/tmp` 是一个即使没有附加磁盘也可用的 RAM 卷。它占用路径 `/tmp`，即使归档包含该名称的条目也是如此。在 Rust 中，通过 `open_mode(b"/tmp/note", O_CREAT | O_RDWR, 0o640)` 打开文件，然后调用 `write(fd, b"hello")`、`lseek(fd, 0, SEEK_SET)` 和 `read`。在 C 中，创建模式作为第三个参数传递给来自 `<fcntl.h>` 的 `open`。

来自 `<fcntl.h>` 的 `creat(path, mode)` 打开文件仅供写入，在 `umask` 约束下创建它，或将现有文件截断为零。符号链接通过普通路径查找解析。在 Rust 中，通过 `open_mode(path, O_WRONLY | O_CREAT | O_TRUNC, mode)` 执行相同操作。[客户机检查](src/bin/tmpfs-probe.rs) · [POSIX creat](https://pubs.opengroup.org/onlinepubs/9799919799/functions/creat.html)

带 `O_CREAT` 的 `O_EXCL` 在创建时检查是否存在，`O_TRUNC` 在打开以供写入时将长度设为零，`O_APPEND` 在每次写入时选择文件末尾。`O_APPEND` 标志存储在打开描述中，并通过 `fcntl` 更改。写入超过文件末尾会用零填充间隙。

对常规文件的单次写入最多传输 4096 字节。如果缓冲区更大，请从返回计数之后的字节继续。内核从被阻塞客户机的地址空间读取数据，且仅对一次请求具有权限，服务器在成功复制后更改数据。

`ftruncate(fd, length)` 更改以写入方式打开的文件的尺寸，并保留其位置。当尺寸增加时，新字节读取为零。`unlink(path)` 移除文件名。已打开的文件描述符保留对数据的访问。在最后一个名称被移除后，`fstat` 返回 `st_nlink = 0`。如果卷上有空间，可以再次创建该名称。没有名称的文件槽在最后一批文件描述符关闭且对 `execve` 处文件的读取完成后变为可用。在 Rust 中，这些函数由 `dcpu32_user` 提供，在 C 中，它们在 `<unistd.h>` 中声明。

`fsync(fd)` 和 `fdatasync(fd)` 将请求传递给文件服务器。对于 exFAT，`Tfsync` 将缓冲的扇区刷新到介质。该操作作用于两种数据，因为写入簇及其元数据形成单一的持久化序列。[exFAT 客户机检查](../9p.zh-Hans.md#корень-exfat)

`link(old, new)` 向现有文件添加名称。其名称共享一个公共 `st_ino`，`st_nlink` 显示它们的数量。`unlink` 递减此计数器。重命名时，`rename(old, new)` 原子地替换现有目标名称。如果两个名称已指向同一文件，则它们被保留。被替换文件的已打开描述符继续读取其数据。在 `/tmp` 与根卷之间对常规文件的操作返回 `EXDEV`。在 C 中，`link` 在 `<unistd.h>` 中声明，`rename` 在 `<stdio.h>` 中声明。

`mkdir(path, mode)` 创建空目录。`rmdir(path)` 移除空目录。移除后，带有 `st_nlink = 0` 的元数据可供已打开的描述符使用，枚举立即返回目录末尾。`rename` 可以移动子树并替换空目录。尝试将目录移入自身、替换非空目录或使后代路径超过限制，会在更改任何名称之前失败。在 C 中，`mkdir` 在 `<sys/stat.h>` 中声明，`rmdir` 在 `<unistd.h>` 中声明。

该卷可容纳 64 个名称和根目录 `/tmp` 以外的 16 个目录。每个文件最多可有 32 个硬链接。常规文件和符号链接共享 16 个槽位，每个大小为 64 KiB。无名称对象在被描述符、工作目录或 `execve` 的准备使用期间计入限制。数据在重启后消失。[客户机示例](src/bin/tmpfs-probe.rs) · [内部卷](src/tmpfs.rs)

对已打开文件或目录的 `statvfs("/tmp")` 和 `fstatvfs` 显示共享 tmpfs 池的状态，包括导出 `shm` 和 `sem`。一个块对应 64 KiB 中的一个槽。目录消耗一个 inode，文件消耗一个 inode 和一个块。在 9P 配置文件中，POSIX 服务通过 `Tstatfs` 从池所有者请求这些计数器。

对于 `/dev`，其设备和标准终端描述符 `statvfs` 和 `fstatvfs` 从设备导出请求 `Tstatfs`。`f_files` 字段包括根和已发布的设备。导出报告零存储容量和 `ST_RDONLY | ST_NOSUID` 标志。对字符设备的访问仍由每个设备的权限决定。

对于 ustar，`statvfs` 和 `fstatvfs` 以 512 字节的扇区显示块设备容量、零空闲块和 `ST_RDONLY` 标志。文件计数为零，因为统计不扫描归档。两个启动配置文件使用相同的计算，9P 配置文件通过 `Tstatfs` 接收响应。

如果 exFAT 挂载在 `/storage/data`，虚拟目录 `/` 和 `/storage` 报告零容量和 `ST_RDONLY`。它们的 `f_files` 仅统计命名空间本身的目录。对 `/storage/data` 或其内容的请求返回 exFAT 卷的统计信息。

为了确定已挂载卷根目录的写入模式，POSIX 服务仅通过 `Tgetattr` 请求 Qid、访问模式、UID 和 GID。即使 9P 响应中的长度不适合 `off_t`，也可以读取权限和标识符。普通的 `stat()` 检查长度和其他请求字段的可表示性。[属性解码](src/ninep/attributes.rs)

来自 `<sys/ipc.h>` 的 `ftok(path, id)` 从设备标识符、inode 和 `id` 的低字节构建键。指向同一文件的符号链接和硬链接产生相同的键。不同文件的键可能重合。如果 `id` 的低字节为零，DCPU-32 返回 `EINVAL`。通过 9P，该调用使用选择性属性，因此大文件大小本身不会妨碍获取键。在 Rust 中，该调用可作为 `dcpu32_user::stat::ftok` 使用。[POSIX ftok](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ftok.html)

Rust 函数 `mount_points` 返回启动命名空间的绝对挂载点列表。每个路径以 NUL 结尾。对于完整列表的缓冲区，使用 `statvfs::MOUNT_POINTS_MAX`。如果缓冲区短于列表，该调用返回 `ERANGE`。对于启动文件服务器，POSIX 服务通过本地 9P 扩展请求卷路径和 `/proc` 的存在。请求 `Tbootmount`（218）接受根 `fid[4]`，响应 `Rbootmount`（219）返回 `proc[1]` 标志和相对于根的路径作为 9P 字符串。空字符串表示位于 `/` 的卷。

归档任务完成后，`mount_points` 返回 POSIX 服务已知的挂载点。实用程序 `df` 可以显示正在运行的 `/dev`，并报告对不可用卷的请求错误。

<a id="перечисление-каталога"></a>

<a id="directory-enumeration"></a>

## 目录枚举

通过 `open(path, O_RDONLY | O_DIRECTORY)` 打开目录。在 Rust 中，将条目切片传递给 `read_dir(fd, &mut entries, 0)`。该函数返回已填充条目的数量。在 C 中，来自 `<dirent.h>` 的函数 `posix_getdents` 返回字节数。一个条目占用 784 字节，`d_reclen` 字段包含其大小，`d_name` 包含以零结尾的名称。缓冲区必须至少容纳一个条目。零表示目录结束。

在 `.` 和 `..` 之后是直接子文件和目录。归档条目按 `ustar` 头部的顺序出现。卷必须包含唯一路径。在根目录中，归档条目之后会输出挂载点 `tmp`。`d_ino` 和 `d_type` 字段对应这些条目的元数据，包括带有 `DT_FORCE_TYPE` 标志的情况。同一进程的线程共享已打开目录的位置，包括通过重复的描述符。该位置在 `fork` 之后也会保留。调用 `lseek(fd, 0, SEEK_CUR)` 返回位置，`lseek(fd, pos, SEEK_SET)` 接受零或同一已打开目录的保存位置。通过 `read` 对目录的普通读取返回 `EISDIR`。[Rust 示例](src/bin/file-probe.rs) · [C 头文件](include/dirent.h)

<a id="метаданные-файлов"></a>

<a id="file-metadata"></a>

## 文件元数据

Rust 中的 `stat(path)` 和 C 中的 `stat(path, &info)` 返回常规文件和目录的元数据，而无需打开新描述符。`fstat` 接受已打开的描述符，也适用于控制台和管道。对于归档文件，`st_ino` 由头部在卷上的位置确定，`st_mode`、所有者、组和修改时间从 `ustar` 读取。访问和状态更改时间用归档中文件修改时间替代，精度为一秒。根、控制台和匿名管道获得合成标识符和元数据。

可以为 `/tmp` 创建硬链接。在不可变卷中，指向先前写入的常规文件或符号链接的 `ustar` 硬链接条目使用相同的 inode、属性和数据。`st_nlink` 包括归档中对象的所有有效名称。在 9P 配置文件中，这些名称具有单个 Qid，`LINK_MAX` 根据卷的扇区数报告上限。[POSIX ustar 格式](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pax.html) · [客户机检查](../tests/file-io.py)

结果通过内核检查的缓冲区传递。结构体 `stat` 占用 104 字节，并使用 64 位的大小、文件编号和秒数。模拟器上的检查比较 `stat` 和 `fstat` 的结果，并在描述符表耗尽时重复 `stat`。[Rust 结构体](src/stat.rs) · [C 头文件](include/sys/stat.h) · [调用示例](src/bin/file-probe.rs)

<a id="временные-метки-файлов"></a>

<a id="file-timestamps"></a>

## 文件时间戳

`utimes(path, times)` 在 C 中接受来自 `<sys/time.h>` 的 `struct timeval[2]`，或在 Rust 中接受 `Option<[Timeval; 2]>`。该调用跟随符号链接，并为现有操作 `utimensat` 将微秒转换为纳秒。`tv_usec` 的值超出范围 0–999999 时产生 `EINVAL`，而不更改时间戳。`NULL` 或 `None` 在写入权限检查下将两个时间戳设置为当前时间。[客户端实现](src/client.rs) · [POSIX utimes](https://pubs.opengroup.org/onlinepubs/9799919799/functions/utimes.html)

`lseek(fd, offset, SEEK_DATA)` 定位最近的数据位置，`SEEK_HOLE` 定位最近的可读为零的区域。在 C 中，这些常量在 `<unistd.h>` 中声明。偏移量从文件开头指定。从文件末尾或之后发出的请求返回 `ENXIO`。如果对于 `SEEK_DATA` 在指定位置之后没有数据，则返回相同代码。错误会保留打开描述符的先前位置。在 tmpfs 和归档中，虚拟空洞从文件末尾开始。在 exFAT 上，服务器还识别未初始化的尾部。[POSIX lseek](https://pubs.opengroup.org/onlinepubs/9799919799/functions/lseek.html) · [9P 协议](../9p.zh-Hans.md)

`futimens(fd, times)` 更新打开文件的访问时间和修改时间。`utimensat(dirfd, path, times, flags)` 相对于目录 `dirfd` 解析路径。使用 `AT_SYMLINK_NOFOLLOW` 标志时，该调用会更改符号链接本身的时间戳。在 Rust 中传入 `Some([atime, mtime])`，在 C 中传入来自 `<sys/stat.h>` 的两个 `struct timespec` 组成的数组。显式时间戳支持有符号 64 位秒和纳秒。工作线程 pthread 可以使用其进程的描述符和权限调用这两个函数。

Rust 中的 `None` 和 C 中的 `NULL` 将两个时间戳都设置为当前时间。对于单个时间戳，请在 `tv_nsec` 中使用 `UTIME_NOW` 或 `UTIME_OMIT`。所有者和特权进程可以设置任意值。写权限足以将两个时间戳都设置为当前时间。如果两个时间戳都标记为 `UTIME_OMIT`，则在解析路径或描述符后跳过更改。

在 `/tmp` 上，成功更改会根据 `CLOCK_REALTIME` 更新 `st_ctim`。在 9P 配置文件中，tmpfs 服务器根据 `Tsetattr` 执行更新，并通过 `Tgetattr` 返回标签。归档根是只读的。tmpfs 在创建文件、目录或链接时公开三个标签。读取会更新访问时间。写入和截断会更新修改时间和状态更改时间。更改权限、所有者和链接计数会更新状态更改时间，名称更改也会标记在父目录上。[9P 架构](../9p.zh-Hans.md) · [客户机示例](src/bin/tmpfs-probe.rs)

<a id="рабочий-каталог"></a>

<a id="working-directory"></a>

## 工作目录

POSIX 服务按 PID 存储目录和描述符。`stat` 和 `chdir` 的路径部分通过槽生成绑定到任务标识符。这允许交错对共享命名空间的请求，并将结果返回到特定任务的缓冲区。[POSIX 服务调度器](src/server.rs)

阻塞式 FIFO 打开代表调用任务等待另一端。服务在打开完成时将描述符添加到共享表。如果此时表已满，打开返回 `EMFILE`。取消会释放等待的 FIFO 端。[描述符表](src/descriptors.rs)

管道的延迟读取和写入（包括通过多个 IPC 消息写入）持有对原始打开描述的引用。在另一任务中关闭或重用描述符号不会重定向已开始的操作。[流 I/O 处理](src/server/pipe_io.rs)

在 `/tmp` 中，工作目录由对象标识符确定。目录移动后，`getcwd` 返回新路径。工作目录删除后，`getcwd` 和相对路径查找返回 `ENOENT`。绝对 `chdir` 和 `cd` 允许逃离已删除的目录。

启动时，进程工作目录为`/`。在 Rust 中，调用`chdir(b"/bin")`按路径更改目录，或调用`fchdir(fd)`按已打开的目录描述符更改目录。`getcwd(&mut [0; CWD_MAX])`返回绝对路径的字节。路径之后在缓冲区中写入一个零字节。在 C 中，相同的函数声明在`<unistd.h>`中，`getcwd(buf, size)`成功时返回`buf`。零大小产生`EINVAL`，空间不足且包含终止符时产生`ERANGE`。

`fork`将目录的副本传递给子进程，`execve`保留它。相对路径的`open`、`stat`和`execve`使用单个[解析器](src/pathname.rs)。它在处理`..`之前检查中间组件。目录更改错误会保留先前的值。输入`PATH_MAX`和缓冲区`CWD_MAX`共同构成1024字节，包括前导的`/`和终止符。[客户机示例](src/bin/file-probe.rs) · [C ABI](include/unistd.h)

<a id="пути-относительно-дескриптора"></a>

<a id="paths-relative-to-a-descriptor"></a>

## 相对于描述符的路径

在 Rust 和 C 中，`openat`、`fstatat`、`mkdirat`、`unlinkat`、`renameat`和`linkat`均可用。对于相对路径，传入已打开目录的描述符或`AT_FDCWD`以从工作目录开始查找。对于绝对路径，描述符被忽略。在`renameat`和`linkat`中，此规则分别应用于每个路径。

```rust
let dir = open(b"/tmp", O_RDONLY | O_DIRECTORY)?;
let fd = openat(dir, b"report", O_CREAT | O_RDWR, 0o640)?;
let info = fstatat(dir, b"report", 0)?;
close(fd)?;
close(dir)?;
```

重命名会保留已打开描述符与目录的绑定。目录被删除后，相对于其描述符的查找返回`ENOENT`，包括在创建同名新目录之后。`unlinkat`配合`AT_REMOVEDIR`删除空目录。

在 C 中，`openat`声明在[fcntl.h](include/fcntl.h)中，并在`O_CREAT`处接受创建模式。`mkdirat`和`fstatat`声明在[sys/stat.h](include/sys/stat.h)中，`renameat`在[stdio.h](include/stdio.h)中，`linkat`和`unlinkat`在[unistd.h](include/unistd.h)中。包含两个目录的完整场景见[tmpfs-probe.rs](src/bin/tmpfs-probe.rs)。

<a id="символьные-ссылки"></a>

<a id="symbolic-links"></a>

## 符号链接

工作线程 pthread 可以创建目录、重命名和删除条目、创建硬链接和符号链接，以及读取符号链接的目标。`*at`变体接受来自进程共享表的描述符。删除最后一个名称后，通过已打开的描述符仍可访问内容。[客户机检查](src/bin/semaphore-probe.rs)

Rust 中的`symlink(b"report", b"/tmp/latest")`在`/tmp`中创建链接。在 C 中，相同的调用形如`symlink("report", "/tmp/latest")`。相对目标从链接所在目录解析，因此`open(b"/tmp/latest", O_RDONLY)`将打开`/tmp/report`。`symlinkat(target, dirfd, path)`按描述符选择创建目录。来自`ustar`磁盘的符号链接在查找期间也会被解析，并可供读取。

`readlink`和`readlinkat`写入目标的字节并返回其计数。缓冲区较短时，返回目标的初始部分。不添加零终止符。使用零长度缓冲区调用返回0，并在可写文件系统上更新链接本身的访问时间。`lstat`和`fstatat`配合`AT_SYMLINK_NOFOLLOW`返回类型`S_IFLNK`和目标长度。在目录列表中，链接的类型为`DT_LNK`。

带 `O_NOFOLLOW` 的 `open` 在最后一个组件命名链接时返回 `ELOOP`。`O_CREAT | O_EXCL` 即使对于指向缺失文件的链接也返回 `EEXIST`。不带 `AT_SYMLINK_FOLLOW` 的 `rename`、`unlink` 和 `linkat` 作用于链接本身。对于中间组件，查找始终跟随链接。限制为每次查找 40 次遍历，在 `/tmp` 中每个目标 257 字节。空目标存储为字符串，并在遍历时产生 `ENOENT`。[路径查找](src/pathname.rs) · [客户机测试](src/bin/tmpfs-probe.rs)

`mkfifo(path, mode)`和`mkfifoat(dirfd, path, mode)`在 Rust 中以及通过`<sys/stat.h>`在 C 中可用。它们在 tmpfs 和 exFAT 上创建 FIFO，并考虑`umask`和父目录的权限。`stat`显示类型`S_IFIFO`，而`read_dir`和`posix_getdents`——`DT_FIFO`。

XSI 调用`mknod(path, S_IFIFO | mode, 0)`和`mknodat(dirfd, path, S_IFIFO | mode, 0)`使用相同的创建路径。对于相对路径，`mknodat`从`dirfd`解析名称。实现接受 FIFO 的可移植形式，并应用访问权限掩码`0777`。在`/tmp`中以及可写 exFAT 上，特权进程还可以创建`S_IFCHR`或`S_IFBLK`。`st_rdev`字段将主设备号存储在高16位，次设备号存储在低16位。`/tmp`中或 exFAT 上类型为`S_IFCHR`且编号为`/dev/null`、`/dev/urandom`或`/dev/tty`的节点通过 9P 访问相应设备。编号为`/dev/tty`的节点打开当前会话的控制终端，如果会话没有终端则返回`ENXIO`。`fstat`和`fchmod`访问节点在其文件系统中的 inode。对于其他编号和块节点，打开返回`ENXIO`。对于`S_IFDIR`和`S_IFREG`，返回`EPERM`。[POSIX mknod 和 mknodat](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mknod.html)

`open`和`openat`等待对端打开。使用`O_NONBLOCK`时，读取端立即打开，而如果没有读取端，写入端收到`ENXIO`。FIFO 的`O_RDWR`返回`EINVAL`。`O_NONBLOCK`状态属于打开文件描述，并在`dup`和`fork`之间保留。FIFO 支持`read`、`write`、`readv`、`writev`、`poll`和`select`。`lseek`返回`ESPIPE`。端到端测试通过`make -C os check`运行，直接访问和 9P 访问`/tmp`。[客户机客户端](src/client.rs) · [FIFO 测试](src/bin/fifo-probe.rs) · [9P 配置](../9p.zh-Hans.md#загрузочное-пространство-имён)

<a id="учётные-данные-и-права-файлов"></a>

<a id="credentials-and-file-permissions"></a>

## 凭据和文件权限

`setreuid`和`setregid`更改真实和有效 ID，接受`-1`以跳过某个字段。如果显式传入真实 ID，或显式设置的有效 ID 与原始真实 ID 不同，则保存的 ID 变为新的有效 ID。因此，仅将有效 ID 切换为真实 ID 可保留返回保存 ID 的能力。显式将两个 ID 都设置为等于真实 ID 会移除该能力。非特权进程可以将真实 UID 更改为当前有效 UID，并将真实 GID 更改为当前保存的 GID。补充组被保留。[权限模型](src/credentials.rs) · [POSIX setreuid](https://man7.org/linux/man-pages/man3/setreuid.3p.html) · [POSIX setregid](https://man7.org/linux/man-pages/man3/setregid.3p.html)

`getresuid`和`getresgid`在单个 IPC 请求中返回真实、有效和保存的 ID。`setresuid`和`setresgid`在更改凭据之前检查所有三个值。值`(uid_t)-1`或`(gid_t)-1`保留相应字段。非特权进程只能使用其原始三元组中的值，而`EPERM`错误使其完全不变。通过 POSIX 服务检查权限和创建文件时使用有效 ID，包括在 9P 配置中。C 接口声明在`<unistd.h>`中，Rust getter 返回`[u32; 3]`。[权限模型](src/credentials.rs) · [客户机检查](src/bin/tmpfs-probe.rs) · [XSI UID/GID 调用](https://man.openbsd.org/setresuid.2)

工作线程可以读取其进程的真实、有效和保存的 UID 和 GID，以及通过`getgroups`读取其补充组。对于来自工作线程的`chmod`、`chown`及其基于描述符和相对于目录的变体，POSIX 服务检查同一进程的有效权限。文件或父目录描述符取自进程共享描述符表。

启动应用程序以 UID 和 GID 0 以及创建掩码0000开始。`getuid`和`getgid`返回真实标识符，`geteuid`和`getegid`——有效标识符。特权进程中的`setuid`和`setgid`更改真实、有效和保存的标识符。`seteuid`和`setegid`更改有效标识符。当有效 UID 与0不同时，只能选择真实或保存的标识符。`fork`继承凭据和掩码。成功的`execve`后，有效标识符被复制到保存的标识符。

目录搜索、读、写和执行权限根据有效标识符检查。组权限检查考虑有效 GID 和补充组。新文件获得进程有效 UID 和 GID，以及考虑`umask`的模式。在具有`S_ISGID`的目录中，新条目继承目录 GID，子目录还继承`S_ISGID`位。添加、删除和重命名名称需要对父目录的写权限。在具有`S_ISVTX`的目录中，条目所有者、目录所有者和特权进程可以删除和替换条目。

在`/tmp`中，所有者和特权进程可以通过`chmod`、`fchmod`和`fchmodat`更改模式。已打开的文件在`chmod`和标识符更改后保留打开时允许的访问模式。`O_SEARCH`描述符允许从已打开目录进行`*at`操作，以及在其权限更改后进行`fchdir`。通过此类描述符列出目录产生`EBADF`。

特权进程通过`setgroups`设置最多八个补充组。`getgroups`返回此列表，`getegid`单独报告有效 GID。在 Rust 中，`getgroups(&mut [])`返回所需数组大小。在 C 中，相同的请求形如`getgroups(0, NULL)`。`fork`和`execve`保留组列表。

在`/tmp`中，文件的 UID 由特权进程更改。文件所有者可以将其组更改为其有效 GID 或某个补充组。`chown`跟随符号链接，`lchown`更改链接本身的所有者。`fchown`接受已打开的描述符，`fchownat`从目录描述符解析路径并支持`AT_SYMLINK_NOFOLLOW`。Rust 中的值`u32::MAX`或 C 中的`(uid_t)-1`和`(gid_t)-1`保留相应标识符。

`access(path, R_OK | W_OK)`在调用时检查权限。要检查存在性，传入`F_OK`。不带标志的`access`和`faccessat`对整个路径使用真实 UID 和 GID。`faccessat`配合`AT_EACCESS`使用有效标识符。从工作线程 pthread 调用时适用相同规则。

在 Rust 中，函数由`dcpu32_user`导出。在 C 中，处理标识符和`access`声明在[unistd.h](include/unistd.h)中，`setgroups`在[grp.h](include/grp.h)中，文件模式和`umask`在[sys/stat.h](include/sys/stat.h)中，`O_SEARCH`和`AT_EACCESS`在[fcntl.h](include/fcntl.h)中。`fchmodat(dirfd, path, mode, AT_SYMLINK_NOFOLLOW)`在 tmpfs 和可写 exFAT 上更改符号链接本身的模式和`ctime`。权限根据链接所有者检查，目标元数据被保留。链接模式通过`lstat()`可见，且不影响向目标的遍历。[访问规则](src/credentials.rs) · [客户机检查](src/bin/tmpfs-probe.rs)

<a id="денежное-форматирование"></a>

<a id="monetary-formatting"></a>

### 货币格式化

包含`<monetary.h>`并调用`strfmon(buffer, sizeof buffer, "%(n", amount)`。在 C/POSIX 区域设置中，两种形式`%n`和`%i`输出数字时不带货币符号且不带组分隔符。默认输出小数点后两位数字。在`ru_RU.UTF-8`中，`%n`输出带`₽`符号的金额，`%i`使用`RUB`代码。货币分隔符为逗号，三位数字组由 U+00A0 空格分隔。`^`标志禁用分组，`!`移除货币符号。`strfmon_l`接受区域设置描述符，例如来自`newlocale(LC_MONETARY_MASK, "ru_RU.UTF-8", NULL)`。如果缓冲区不足，函数返回`-1`并带有`E2BIG`。[头文件](include/monetary.h) · [客户机检查](tests/monetary.c)

<a id="расширение-слов-оболочки"></a>

<a id="shell-word-expansion"></a>

### Shell 单词展开

来自 [<wordexp.h>](include/wordexp.h) 的 `wordexp()` 解析单词列表，应用引用、变量替换和算术规则，并从当前目录展开文件模式。在解析之前，如果必须禁用命令替换，请设置 `WRDE_NOCMD`。`WRDE_DOOFFS` 在结果开头保留空指针，`WRDE_APPEND` 添加单词，`wordfree()` 释放整个结果。

延迟取消在读取输出和等待 shell 时生效。如果在等待其状态时信号被传递，库关闭其管道端、释放临时缓冲区并终止其自身的 shell。`WRDE_REUSE`处上一次调用的结果在新展开完成之前保持可用。[客户机检查](tests/pthread-cancel-wordexp.c)

客户机`/bin/sh`必须安装在镜像中。libc 将源文本作为单独参数传递。shell 在执行替换之前检查整个列表，然后使用与`for`循环相同的单词解析。shell 限制适用：128个单词和4096字节的结果文本，以及`ARG_MAX`。[libc 适配器](src/ffi/wordexp.rs) · [客户机检查](tests/wordexp.c) · [POSIX wordexp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wordexp.html)

<a id="базы-ключзначение-ndbm"></a>

<a id="ndbm-keyvalue-databases"></a>

### ndbm 键值数据库

在 C 中，包含`<ndbm.h>`，通过`dbm_open(path, O_CREAT | O_RDWR, 0600)`创建数据库，并将键和值作为指针和长度对`datum`传递。`dbm_store`插入或替换条目，`dbm_fetch`返回值，`dbm_firstkey`和`dbm_nextkey`遍历键。键和值可以包含零字节。结果指针被借用，直到对此描述符产生结果的下一次操作。键和值的最大合计大小为4096字节。

数据库以其自身的 DCPU-32 格式存储在单个 `path.db` 文件中。新条目追加到末尾。重新打开时，不完整的最后一条记录会被忽略，以写入方式打开会移除其尾部。文件大小在更新和删除时增长。对于多个进程的共享写入，应用程序必须同步打开和更新数据库。该文件由进程命名空间中的普通 POSIX 调用打开。[libc 适配器](src/ffi/ndbm.rs) · [记录格式](src/ndbm.rs) · [客户机检查](tests/ndbm.c) · [POSIX ndbm](https://pubs.opengroup.org/onlinepubs/9799919799/functions/dbm_open.html)

<a id="учёт-сеансов-utmpx"></a>

<a id="utmpx-session-accounting"></a>

### utmpx 会话记账

有效 UID 0 可以通过来自 [<utmpx.h>](include/utmpx.h) 的 `pututxline()` 发布事件。`getutxent()` 按顺序读取记录，`getutxid()` 从当前位置按事件类型或进程标识符搜索，`getutxline()` 按终端名称搜索 `LOGIN_PROCESS` 和 `USER_PROCESS` 的记录。要搜索整个数据库，请先调用 `setutxent()`。记录由已注册事件的程序发布。返回的指针在下一次结果之前有效。

当前数据库位于`/tmp/.dcpu32-accounting/utmpx`中。首次写入时，目录由 root 创建，访问模式考虑`umask`。目录和文件按所有者、类型和权限检查；打开时禁止符号链接。POSIX 锁协调进程。更新现有记录时，新版本单独写入，并在成功写入后可见。[数据库访问](src/utmpx/database.rs) · [libc 适配器](src/ffi/utmpx.rs) · [记录格式](src/utmpx.rs) · [客户机检查](tests/utmpx.c) · [POSIX utmpx](https://pubs.opengroup.org/onlinepubs/9799919799/functions/pututxline.html)

<a id="каталоги-сообщений"></a>

<a id="message-catalogs"></a>

### 消息目录

在客户机中使用命令`gencat /tmp/app.cat /app.msg`构建目录并连接`<nl_types.h>`。也支持 GNU gencat 目录。通过`catopen("/tmp/app.cat", NL_CAT_LOCALE)`打开文件，通过`catgets(catalog, NL_SETD, id, "default")`获取字符串，通过`catclose`关闭。目录通过常规文件服务读取。字符串在目录关闭之前保持可用。[命令和源格式](../programs/README.zh-Hans.md) · [从生成到读取的客户机检查](../tests/gencat.py)

带有`/`的名称作为路径打开。对于简单名称，搜索考虑`NLSPATH`，然后检查`/usr/share/locale/<locale>/LC_MESSAGES`并回退到`C`。标志`NL_CAT_LOCALE`选择当前类别`LC_MESSAGES`，标志`0`——`LANG`。[头文件](include/nl_types.h) · [客户机检查](tests/catgets.c)

<a id="системный-журнал"></a>

<a id="system-log"></a>

### 系统日志

在 C 中，包含 `<syslog.h>` 并调用 `syslog(LOG_NOTICE, "задача %d завершилась", number)`。系统日志通过 POSIX 服务和 9P 设备导出使用控制台。一条记录包含优先级、UTC 时间、标签，以及在使用 `LOG_PID` 时的进程号。`%m` 在调用时将消息替换为 `errno`。`setlogmask` 为整个进程过滤消息。发送使用 POSIX 服务连接，因此 `openlog` 和 `closelog` 可与这些设置配合工作，且不分配应用程序描述符。

一行最多包含 1024 字节，包括结尾的换行符。可打印 ASCII 之外的字节以 `\xNN` 形式传输。记录输出到控制台，不进行持久化存储。[头文件](include/syslog.h) · [客户机检查](tests/syslog.c)

<a id="случайные-байты"></a>

<a id="random-bytes"></a>

### 随机字节

对于加密初始状态，请从 `<unistd.h>` 调用 `getentropy(buffer, length)`。单个请求的限制由来自 `<limits.h>` 的 `GETENTROPY_MAX` 设置，等于 256 字节。POSIX 服务读取受信任的 9P 设备导出，并且仅在完整读取后将结果复制到缓冲区。同一源可通过 `/dev/urandom` 读取。如果源失败，`getentropy` 返回带有 `ENOSYS` 的 `-1`。[客户机检查](tests/getentropy.c)

<a id="поиск-учётной-записи"></a>

<a id="account-lookup"></a>

### 账户查找

`getpwnam` 和 `getpwuid` 通过进程命名空间读取客户机 `/etc/passwd`。一条记录包含名称、密码字段、UID、GID、GECOS、主目录和 shell。返回第一条具有有效标识符的匹配记录。文件或记录缺失时产生空结果。访问和读取错误返回给调用者。实用程序和 shell 使用相同的流式解析器。shell 的标准磁盘包含用户和组记录 `root`。[源文件](../rootfs/etc) · [Rust 解析器](src/accounts.rs) · [POSIX getpwnam](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getpwnam.html)

在 Rust 中，来自 `dcpu32_user::accounts` 的函数返回一条记录，其字符串来自调用者的缓冲区。在 C 中，变体 `getpwnam_r` 和 `getpwuid_r` 填充调用者的结构和缓冲区，并直接返回错误码。如果没有记录，它们返回 0 并将 `NULL` 写入 `result`。在 `ERANGE` 上，增大缓冲区并重复调用。不带 `_r` 的变体返回指向库内存的指针，下一次查找可能会替换该内存。[C 头文件](include/pwd.h) · [客户机 ABI 检查](tests/passwd.s)

C 函数 `getpwent` 和 `getgrent` 通过进程命名空间顺序读取相同的数据库。`setpwent` 和 `setgrent` 重新开始迭代，`endpwent` 和 `endgrent` 关闭相应的描述符。在数据库末尾，返回 NULL，同时保留 `errno`。结果使用与按名称或 ID 查找相同的库内存。[数据库游标](src/accounts/database.rs) · [C ABI 检查](tests/check-c-abi.sh) · [POSIX getpwent](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getpwent.html) · [POSIX getgrent](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getgrent.html)

`getgrnam` 和 `getgrgid` 按名称或 GID 在客户机 `/etc/group` 中查找组。Rust 方法 `Group::members()` 遍历来自调用者缓冲区的名称。在 C 中，变体 `getgrnam_r` 和 `getgrgid_r` 也在那里存储一个对齐数组 `gr_mem`，并以 `NULL` 终止，包括空列表的情况。错误、记录缺失和内存生命周期与用户查找中的处理方式相同。[C 头文件](include/grp.h) · [客户机 ABI 检查](tests/group.s) · [POSIX getgrnam](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getgrnam.html)

<a id="форматированные-диагностики"></a>

<a id="formatted-diagnostics"></a>

## 格式化诊断

来自 `<fmtmsg.h>` 的 `fmtmsg` 使用标准严重级别输出诊断信息。`MM_PRINT` 写入流 `stderr` 并通过 `MSGVERB` 选择其组件。`MM_CONSOLE` 通过文件服务将完整消息输出到 `/dev/console`。如果一条记录仅在两个目的地之一成功，该调用会报告哪个目的地不可用。[客户机检查](tests/fmtmsg.c)

<a id="именованные-очереди-posix"></a>

<a id="posix-named-queues"></a>

## POSIX 命名队列

[队列域](src/named_message_queue.rs) 服务打开描述、消息和通知。最高优先级的最旧消息最先投递。接收缓冲区必须容纳为该队列设置的最大消息大小。对 `O_NONBLOCK` 的更改通过继承的打开描述可见。名称移除后，队列一直存在，直到最后一个描述被关闭。

该域支持八个队列，每个队列最多 16 条消息，总共最多 32 条消息。创建时，为指定容量预留空间。优先级范围为 0 到 31。默认情况下，一个队列容纳四条消息，每条最多 1024 字节。通知是一次性的，并且如果新消息发现已有读取者在等待，则保留该通知。

[Rust API](src/mqueue.rs) 和 [`<mqueue.h>`](include/mqueue.h) 提供 `mq_open`、`mq_close`、`mq_unlink`、`mq_getattr`、`mq_setattr`、`mq_send` 和 `mq_receive`。使用名称 `/jobs` 和标志 `O_CREAT | O_RDWR` 创建队列。写入名称通过 [9P 导出 `mqueue`](../9p.zh-Hans.md#изменяемый-экспорт-в-ram) 进行，阻塞的发送者和读取者通过微内核等待。[客户机检查](src/bin/probes/named_queues.rs) 在直接配置文件和 9P 配置文件中运行。如果操作必须等待，`mq_timedsend` 和 `mq_timedreceive` 使用基于 `CLOCK_REALTIME` 的绝对截止时间。当截止时间到期时，调用返回 `ETIMEDOUT`。使用 `O_NONBLOCK` 时，不可用的操作立即返回 `EAGAIN`。`mq_notify` 支持 `SIGEV_SIGNAL`、`SIGEV_NONE` 和注销。每个队列只能有一个进程注册事件。在队列从空变为非空时，服务将消息投递给已在等待的读取者。如果读取者的请求被取消且消息仍留在队列中，服务投递一个通知，其代码为 `SI_MESGQ`、值为 `sigval`、PID 和发送者的真实 UID。信号空间在注册时预留；当限制耗尽时，调用返回 `EAGAIN`。[POSIX mq_receive](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mq_receive.html) · [POSIX mq_notify](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mq_notify.html)

`mq_notify(SIGEV_THREAD)` 在单独分离的线程中使用传入的 `sigev_value` 调用 `sigev_notify_function`。在 C 中，属性由 `sigev_notify_attributes` 设置。在 Rust 中，使用 `mqueue::mq_notify_thread`。该线程在注册时保留，并通过微内核 IPC 等待来自 POSIX 服务的一次性响应。传递使用队列从空到非空的相同转换。注销、关闭已注册的描述符、`exec` 和进程退出会释放等待。[客户机检查](tests/pthread-mq-notify.c)

<a id="очереди-сообщений-system-v"></a>

<a id="system-v-message-queues"></a>

## System V 消息队列

[Rust API](src/sysv_message.rs) 和 [`<sys/msg.h>`](include/sys/msg.h) 为客机程序提供 System V 队列。从 `msgget(IPC_PRIVATE, 0600)` 开始。`msgsnd` 发送具有正类型的正文，`msgrcv` 按类型选择消息，`msgctl` 读取信息（`IPC_STAT`）、更改所有者、模式和配额（`IPC_SET`）或移除队列（`IPC_RMID`）。对于共享键，使用 `ftok` 并指定 9P 命名空间中的路径。

用户 POSIX 服务存储八个队列，总共最多 16 条消息，包括空消息。一个正文最多容纳 4088 字节，初始队列配额为 16 KiB。阻塞操作通过微内核 IPC 等待。捕获的信号以 `EINTR` 中断等待，移除队列以 `EIDRM` 终止等待者。

调用路径经过 [IPC 适配器](src/server/message_queues.rs) 进入 [队列域](src/message_queue.rs)。对于负类型，`MessageQueues::receive` 取第一条具有最低匹配类型的消息。如果复制失败，消息保留在队列中。`make -C os check` 在两种配置文件中运行 [客户机检查](src/bin/probes/message_queues.rs)。[POSIX msgrcv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/msgrcv.html)

<a id="наборы-семафоров-system-v"></a>

<a id="system-v-semaphore-sets"></a>

## System V 信号量集

[Rust API](src/sysv_semaphore.rs) 和 [`<sys/sem.h>`](include/sys/sem.h) 提供 `semget`、`semop` 和操作 `semctl`。对于试运行，通过 `semget(IPC_PRIVATE, 1, 0600)` 创建一个集，并使用 `semop` 将第零个信号量增加一。对于共享键，使用 `ftok` 并指定 9P 命名空间中的路径。

在 C 程序中，声明 `union semun { int val; struct semid_ds *buf; unsigned short *array; };`。为 `SETVAL` 传入 `val`，为 `IPC_STAT` 传入 `buf`，为 `GETALL` 传入 `IPC_SET` 或 `array`，以及 `SETALL`。

[集域](src/semaphore_set.rs) 支持八个集，每个集最多 16 个信号量，数组中最多 32 个操作。操作按顺序执行并一起发布。阻塞时，保留对第一个不可执行操作的等待记录。`SEM_UNDO` 按 PID 存储调整，`SETVAL` 和 `SETALL` 清除相应的调整，进程退出在允许的计数器范围内应用剩余的调整。

[IPC 适配器](src/server/semaphore_sets.rs) 在等待期间保留操作数组。捕获的信号以 `EINTR` 终止 `semop`，或在 `SA_RESTART` 上重新启动它。移除集合会以 `EIDRM` 终止等待者。[客户机检查](src/bin/probes/semaphore_sets.rs) 在两种配置文件中都作为 `make -C os check` 的一部分运行。[POSIX semop](https://pubs.opengroup.org/onlinepubs/9799919799/functions/semop.html) · [POSIX semctl](https://pubs.opengroup.org/onlinepubs/9799919799/functions/semctl.html)

<a id="общая-память-system-v"></a>

<a id="system-v-shared-memory"></a>

## System V 共享内存

[Rust API](src/sysv_shared_memory.rs) 和 [`<sys/shm.h>`](include/sys/shm.h) 提供 `shmget`、`shmat`、`shmdt` 和 `shmctl`。对于首次运行，通过 `shmget(IPC_PRIVATE, 4096, 0600)` 创建一个段，并通过 `shmat(id, NULL, 0)` 附加它。对于共享键，使用 `ftok` 并指定 9P 命名空间中的路径。

[段域](src/shared_memory.rs) 按 PID 存储键、权限、时间戳和附加。`IPC_RMID` 立即释放键，而内存对先前的附加保持可访问，直到最后一次分离。具有相同键的新段获得新标识符。该配置文件支持八个段，每个最多 1 MiB，每个进程最多八个附加。

[IPC 适配器](src/server/shared_memory.rs) 让微内核映射共享页。`SHM_RND` 将地址向下舍入到 `SHMLBA`，`SHM_RDONLY` 禁止写入。如果范围已被占用，则拒绝附加。分离使用附加的初始地址和调用 `shmdt`。使用 `fork` 时，子进程继承附加。成功的 `exec` 和进程退出会移除它们，而 `exec` 失败时先前的附加保留。[客户机检查](src/bin/shm-probe.rs) 作为 `make -C os check` 的一部分在两种配置文件中运行。[POSIX shmat](https://pubs.opengroup.org/onlinepubs/9799919799/functions/shmat.html) · [POSIX shmctl](https://pubs.opengroup.org/onlinepubs/9799919799/functions/shmctl.html)

<a id="динамическая-загрузка"></a>

<a id="dynamic-loading"></a>

## 动态加载

客户机 Rust 通过 `dcpu32_user::dynamic::Library` 加载 DCPU-32 ELF32 库。`Library::open` 通过 POSIX 服务打开文件，并在标准配置文件中通过 9P 获取其数据。`Library::open_with` 还接受一个用于解析导入名称的函数。它必须为每个名称返回一致的地址，并且导入对象必须在库能够访问它们的期间一直存在。`Library::symbol` 返回导出符号的地址。该地址在库加载期间有效。要调用某个符号，Rust 代码需要其精确的签名和调用约定。

[ELF 和重定位检查](src/dynamic/elf.rs) 处理字节，不访问设备。[映射适配器](src/dynamic/mapping.rs) 将对象放入私有页，应用重定位，并通过微内核设置最终权限。加载失败会释放临时映射。Rust API 加载单个对象，并通过进程传递的搜索解析其导入。C API 通过 9P 加载整个图 `DT_NEEDED`。包含斜杠的依赖名称用作路径，而简单名称在 `/lib` 和 `/usr/lib` 中搜索。出错时，仅移除当前操作打开的映射。[库格式](../../docs/abi.zh-Hans.md#51-разделяемый-объект)

在 C 中，包含 `<dlfcn.h>` 并调用 `dlopen("/libexample.so", RTLD_NOW | RTLD_LOCAL)`。通过 `dlsym` 获取导出，通过 `dladdr` 获取地址信息，然后通过 `dlclose` 关闭描述符。`dlerror` 返回并重置当前线程的最后错误。两种模式 `RTLD_NOW` 和 `RTLD_LAZY` 都在加载时执行重定位。不带目录的名称相对于工作目录解析。重新打开相同的 inode 会重用映射。`RTLD_GLOBAL` 为后续加载发布导出。依赖项在可通过 `DT_NEEDED` 链接或已解析导入从打开描述符到达期间保持映射。当最后一个此类描述符消失时，循环被卸载。进程注册表同时持有 32 个库。

`dlopen(NULL, …)` 打开当前进程的共享查找作用域。首先搜索主程序的导出符号，然后搜索全局加载库的符号。相同的顺序适用于具有正常符号可见性的插件的重定位，即使该插件具有相同名称的定义。具有 `DT_SYMBOLIC` 的库和具有 `STV_PROTECTED` 的定义保留自己的绑定。要导出特定符号，将 `--export-dynamic-symbol=NAME` 传递给链接器，例如通过 Rust `-C link-arg=--export-dynamic-symbol=NAME`。`-E` 导出程序的所有合适的全局和弱定义。`dladdr` 描述已映射库的地址。[进程注册表](src/dynamic/registry.rs) · [POSIX dlopen](https://pubs.opengroup.org/onlinepubs/9799919799/functions/dlopen.html)

Rustc 从 sysroot 中选择 `dcpu32-ld`。如果 sysroot 是在 `--export-dynamic-symbol` 出现之前构建的，请从项目根目录更新已安装的链接器。

```sh
cargo build --locked --release -p dcpu32-rust --bin dcpu32-ld
host=$("$RUSTC" -vV | sed -n 's/^host: //p')
sysroot=$("$RUSTC" --print sysroot)
install -m 755 target/release/dcpu32-ld "$sysroot/lib/rustlib/$host/bin/dcpu32-ld"
```

运行 `make -C os dynamic-loader-check`。[客户机程序](src/bin/dynamic-loader-probe.rs) 从归档加载库，检查 BSS 和代码写保护，将导入解析为主程序的导出，并卸载对象。[通过 9P 的端到端运行](../tests/dynamic-loader.py)

<a id="создание-процесса-и-ожидание"></a>

<a id="process-creation-and-waiting"></a>

## 进程创建和等待

`fork()` 向父进程返回新进程的 PID，向子进程返回零。内核复制进程页，服务器创建单独的描述符表。对打开文件的继承引用共享其位置。在一个进程中关闭描述符会保留另一个进程的引用。子进程中未完成的文件名传输会重新开始。[Rust 示例](src/bin/fork-probe.rs)

来自 `<pthread.h>` 的 `pthread_atfork(prepare, parent, child)` 注册进程创建处理程序。C 和 Rust 中的 `fork()` 按注册的逆序调用 `prepare`。然后每个进程按正序调用自己的 `parent` 或 `child` 处理程序。创建出错时，父处理程序运行，C 调用在 `errno` 中返回原始错误。空指针会跳过相应的处理程序。

在 C 中，来自 `<signal.h>` 的函数 `pthread_sigmask()` 更改调用线程的掩码，或在 `set == NULL` 时读取它。错误码直接返回，值 `errno` 被保留。

在 C 中，函数 `pthread_self()` 返回当前线程的标识符，类型为 `pthread_t`。通过 `pthread_equal(a, b)` 比较同一进程的活动线程的标识符。在 Rust 中，使用 `pthread::thread_self()`。

在 C 中，调用 `pthread_create(&thread, NULL, start, arg)` 创建一个可连接线程，其栈为 64 KiB，并带有一个保护页。通过 `pthread_attr_setstacksize` 设置栈大小，通过 `pthread_attr_setguardsize` 设置保护区域大小。零禁用保护区域。Libc 将其向上舍入到整页，`pthread_attr_getguardsize` 返回原始值。最小栈大小为 16 KiB（`PTHREAD_STACK_MIN`）；libc 分配的整个范围必须适合 255 页，包括保护区域和启动数据。线程退出时，微内核释放此映射。

`pthread_attr_setstack` 获取可用于读写的应用程序范围的较低地址和大小。两个边界都必须对齐到 16 字节。`pthread_attr_getstack` 返回给定的范围。应用程序负责保护和释放此栈，并可在 `pthread_join` 之后重用它。使用 `pthread_attr_init` 初始化属性，使用 `pthread_attr_setdetachstate` 选择模式 `PTHREAD_CREATE_DETACHED`。具有 `pthread_attr_t` 的客户机 C 程序必须在结构更改后重新构建。[客户机检查](tests/pthread-stack.c)

`pthread_rwlock_t` 允许多个读者或单个写者。当锁被持有时，等待线程使用微内核等待队列。最后一个读者或写者在释放时唤醒等待者。写者等待期间，读者可以加入活跃读者。变体 `timed*` 使用 `CLOCK_REALTIME`；变体 `clock*` 还接受 `CLOCK_MONOTONIC`。对于 `PTHREAD_PROCESS_SHARED`，将对象放在共享内存中。[锁状态](src/pthread/rwlock.rs) · [客户机检查](tests/pthread-rwlock.c)

头文件 `<threads.h>` 提供 ISO C 线程、互斥锁、条件、一次性初始化和 `tss_*` 键。启动函数 `thrd_create` 返回有符号 `int`，由 `thrd_join` 接收。实现使用与 pthread 相同的微内核调度器和等待队列。`tss_*` 键存储每线程值，并在退出时调用注册的析构函数。`thread_local` 声明要求编译器和链接器支持 TLS 重定位，目前尚不可用。[C ABI](src/ffi/threads.rs) · [客户机检查](tests/pthread-c11.c)

`pthread_getcpuclockid` 返回当前进程的实时线程时钟。`CLOCK_THREAD_CPUTIME_ID` 选择调用线程。`clock_gettime` 和 `clock_getres` 使用一微秒分辨率。微内核计入线程执行以及服务器对其请求的工作。`_POSIX_THREAD_CPUTIME` 和 `sysconf(_SC_THREAD_CPUTIME)` 报告版本 `202405`。对当前线程的时钟调用 `clock_nanosleep` 对两种标识符都返回 `EINVAL`。线程终止后，其时钟标识符不再有效。`timer_create` 接受两种线程时钟标识符。定时器属于进程，当其所测量的时钟对应的线程退出时被解除。之后，定时器仍可用于查询状态和删除，尝试重新启动它返回 `EINVAL`。[客户机检查](tests/pthread-cpu-clock.c)

`<sched.h>` 和 pthread 支持系统竞争（`PTHREAD_SCOPE_SYSTEM`），普通策略 `SCHED_OTHER` 带优先级 0，以及实时策略 `SCHED_FIFO` 和 `SCHED_RR` 带优先级 1–32。分配实时策略需要有效 UID 0。使用 PID 的调用针对进程的初始线程；使用 TID 的调用针对特定线程。`nice` 控制 `SCHED_OTHER` 的时间片；对于 `SCHED_RR`，时间片为 10 毫秒。线程 `SCHED_FIFO` 在 `sched_yield` 上让出给同等优先级，或在阻塞时让出。同步 IPC 临时将 POSIX 服务以及为其服务的 9P 后端的优先级提升到等待客户端的优先级。该优先级也适用于处理延迟回复时，例如在超时 `poll` 时。头文件 `<unistd.h>` 和 `sysconf` 报告进程和线程调度的版本 `202405`。默认情况下，新线程继承该策略，而 `PTHREAD_EXPLICIT_SCHED` 从属性中选择它。对 `PTHREAD_SCOPE_PROCESS` 的支持尚不可用。[客户机检查](tests/pthread-scheduling.c)

`pthread_join(thread, &result)` 等待终止并写入线程函数返回的指针。传入 `NULL` 以跳过写入。`pthread_detach(thread)` 将线程标记为分离。对于工作线程，内核在终止时释放槽位，如果线程已终止则立即释放。初始线程的记录存储 PID 直到进程终止。结果指向的应用程序内存仍由应用程序处置。两个函数直接返回错误码并保留 `errno`。

`pthread_exit(value)` 终止调用线程。相邻线程可以通过 `value` 获得 `pthread_join`，包括在初始线程退出时。当最后一个线程终止时，库调用 `exit(0)`：`atexit` 处理程序运行，父进程通过 `waitpid` 收到零状态。

宏 `pthread_cleanup_push(routine, arg)` 和 `pthread_cleanup_pop(execute)` 在单个 C 词法作用域内成对出现。调用 `pop(0)` 移除顶部处理程序。非零参数还会调用它。在显式 `pthread_exit` 时，库从最后注册到最先注册调用当前线程的剩余处理程序。

`pthread_spin_lock` 通过原子操作获取空闲锁。当锁被持有时，线程在重试前将处理器让给调度器。`pthread_spin_trylock` 立即返回 `EBUSY`。要在 `fork` 之后使用它，将对象放在共享内存中并在初始化时传入 `PTHREAD_PROCESS_SHARED`。在 Rust 中，`pthread::SpinLock` 可用。

`pthread_barrier_init` 接受从 1 到 2147483647 的参与者数量。在每一轮中，`pthread_barrier_wait` 向一个参与者返回 `PTHREAD_BARRIER_SERIAL_THREAD`，向其他参与者返回 0。要同步进程，在属性中设置 `PTHREAD_PROCESS_SHARED` 并将屏障放在共享内存中。在 Rust 中，相同的契约由 `pthread::Barrier` 提供，其中 `Ok(true)` 由该轮的一个参与者接收。

`pthread_once(&control, initialize)` 执行一次初始化。声明 `static pthread_once_t control = PTHREAD_ONCE_INIT`。该对象的所有调用在结果发布后返回。如果初始化器调用了 `pthread_exit`，另一个线程可以重试。在 `fork` 之后的子进程中，已完成的初始化被保留，调用线程的初始化继续。

`pthread_key_create` 分配一个进程范围的键。每个线程为 `pthread_getspecific` 和 `pthread_setspecific` 存储自己的值。退出时，在清理处理程序之后，库在调用其析构函数之前将该值清零。析构函数可以再次设置该值。限制值以 `PTHREAD_KEYS_MAX` 和 `PTHREAD_DESTRUCTOR_ITERATIONS` 的形式在 `<limits.h>` 中提供，并通过 `sysconf` 提供。删除会释放槽位而不调用析构函数。同一槽位中的下一个键会获得不同的代。在 DCPU-32 中，访问已删除的键会从 `pthread_getspecific` 产生 `NULL`，或从 `pthread_setspecific` 和 `pthread_key_delete` 产生 `EINVAL`。[客户机检查](tests/pthread-keys.c)

`pthread_cancel` 请求对其自身进程中的线程进行延迟取消。它适用于 `pthread_testcancel`、`pthread_join`、对条件变量和信号量的等待、`wait`、`waitpid`、`waitid`、`sleep`、`nanosleep`、`clock_nanosleep`、`thrd_sleep`、`sigwait`、`sigwaitinfo`、`sigtimedwait`、`sigsuspend` 和 `pause`。已阻塞的调用也可以被取消。取消时，libc 按相反顺序调用清理处理程序，然后调用键析构函数。成功的 `pthread_join` 将 `PTHREAD_CANCELED` 写入输出参数。取消等待者会为目标线程的结果或子进程状态保留给下一次调用。[客户机睡眠和等待检查](tests/pthread-cancel-process.c)

新线程默认使用延迟取消。选择 `PTHREAD_CANCEL_ASYNCHRONOUS` 后，微内核恢复用户代码时会处理待取消请求，包括不执行系统调用的循环。文件操作阻塞时，线程会先与 POSIX 服务完成取消流程，再运行清理处理程序。取消被禁用时，请求保持待处理状态。[客户机检查](tests/pthread-cancel.c) · [微内核实现](../kernel/src/scheduler/cancellation.rs)

`pread`、`pwrite`、`preadv` 和 `pwritev` 在将请求转发给 POSIX 服务之前检查线程的待处理取消。如果取消已启用且已请求，函数在读取或写入之前以 `PTHREAD_CANCELED` 终止线程。[客户机检查](tests/pthread-cancel-positioned.c)

在 Rust 中，使用 `pthread::create`、`pthread::thread_join` 和 `pthread::thread_detach`。对于自定义栈，将其起始地址、长度、C 启动函数、参数和分离标志传给 `unsafe pthread::create_on_stack`。栈必须保持可用直到线程退出。底层 `pthread::start_on_stack` 接受一个自身调用 `pthread::exit_worker` 的入口点。

工作线程可以通过进程的另一个线程打开的文件描述符读写普通文件。在 `read` 和 `write` 之后，两个线程看到相同的位置。调用 `pread` 和 `pwrite` 保留它。

`pthread_mutex_*` 支持普通、错误检查和递归互斥锁。在 C 中，使用 `PTHREAD_MUTEX_INITIALIZER` 或 `pthread_mutex_init`。函数直接返回错误码并保留 `errno`。在 Rust 中，`pthread::Mutex` 和 `pthread::MutexAttr` 可用。对于 `PTHREAD_PROCESS_SHARED`，将对象放在可写的 `MAP_SHARED` 映射中。客户机测试通过 9P 导出在 POSIX 共享内存中创建它，并使用同一字的不同虚拟地址阻塞一个进程。

无竞争的普通互斥锁通过 CAS 获取和释放。在竞争下，微内核在阻塞前检查字的状态，并在释放时在单个陷阱中清除字并唤醒等待者。`pthread_mutex_timedlock` 接受每个 `CLOCK_REALTIME` 的绝对截止时间；`pthread_mutex_clocklock` 也接受 `CLOCK_MONOTONIC`。健壮互斥锁在持有锁的线程终止后向下一所有者返回 `EOWNERDEAD`。[Rust 互斥锁](src/pthread.rs) · [客户机测试](src/bin/probes/pthread_mutex.rs)

`PTHREAD_PRIO_NONE` 是默认互斥锁协议。使用 `PTHREAD_PRIO_INHERIT` 时，等待线程将其优先级传递给互斥锁所有者，包括沿等待链。微内核单独计入基础优先级。对于共享内存中的互斥锁，它在所有者处检查同一物理字的映射。该协议适用于普通和健壮互斥锁。`PTHREAD_PRIO_PROTECT` 将所有者的有效优先级提升到所持有互斥锁的最高上限。通过 `pthread_mutexattr_setprioceiling` 设置上限，或在持有锁时通过 `pthread_mutex_setprioceiling` 更改它。范围与 `SCHED_FIFO` 匹配；默认值为 1。提升到基础优先级以上需要有效 UID 0。在条件变量上等待时，上限随互斥锁释放一起移除，并在重新获取时应用。[客户机 C ABI 检查](tests/pthread-mutex-protocol.c)

条件变量在 C 中通过 `pthread_cond_*` 可用，在 Rust 中通过 `pthread::Condvar` 可用。应用程序在互斥锁下循环检查条件。等待在单个陷阱中释放互斥锁并注册。在唤醒、进程信号或超时后返回之前，库重新获取互斥锁。深度大于一的递归互斥锁保持持有。`signal` 唤醒一个等待者，`broadcast` 唤醒所有等待者。

`pthread_condattr_setclock` 为 `pthread_cond_timedwait` 选择 `CLOCK_REALTIME` 或 `CLOCK_MONOTONIC`。`pthread_cond_clockwait` 显式接收时钟。模式 `PTHREAD_PROCESS_SHARED` 在可写的 `MAP_SHARED` 中工作。当等待被取消时，libc 重新获取互斥锁，然后才运行清理处理程序。微内核将已取消的线程从队列中移除，以便下一个 `pthread_cond_signal` 可以唤醒另一个等待者。[Rust 条件变量](src/pthread/condition.rs) · [共享内存测试](src/bin/probes/pthread_condition.rs) · [取消测试](tests/pthread-cancel-waits.c)

`_POSIX_THREAD_PROCESS_SHARED` 和 `sysconf(_SC_THREAD_PROCESS_SHARED)` 返回 `202405`。两个进程可以打开同一个 `shm_open` 对象，将其映射到不同的虚拟地址，并通过放在其中的互斥锁和条件变量进行同步。在 9P 配置文件中，名称由文件服务解析，等待和唤醒由微内核绑定到共享页。[C ABI 检查](tests/sysconf-options.c)

来自 `<unistd.h>` 的 `_Fork()` 创建进程而不调用处理程序，并且可从信号处理程序中调用。在 Rust 中，这对应于 `fork_without_handlers()`。`posix_spawn()` 也使用此路径。该调用可从工作线程中调用。在子进程中，只运行调用线程的副本，打开的描述、命名队列和 System V 段从进程继承。[实现](src/atfork.rs) · [客户机检查](src/bin/fork-probe.rs) · [POSIX fork](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fork.html)

Rust 调用 `waitpid(pid, options)` 返回 PID 和编码状态的配对。正 PID 选择特定子进程，`-1` 选择任意子进程，0 选择调用进程组中的子进程，小于 `-1` 的值选择编号为 `-pid` 的组中的子进程。如果匹配的子进程仍在运行，`WNOHANG` 返回 `(0, 0)`。如果没有匹配的子进程，调用返回 `ECHILD`。在 C 中，使用 `waitpid(pid, &status, options)` 或 `wait(&status)` 以及来自 `<sys/wait.h>` 的宏。在结果为 0 时以及出错时，变量 `status` 保留其先前值。

在 Rust 中，调用 `waitid(idtype, id, options)` 返回 `Ok(Some(WaitInfo))`，包含 PID、真实 UID、事件码和状态。在 C 中，调用 `waitid(P_PID, child, &info, WEXITED | WNOWAIT)` 返回 0 并填充 `siginfo_t`。`P_PID` 选择子进程，`P_PGID` 选择组，`P_ALL` 选择所有子进程。至少指定 `WEXITED`、`WSTOPPED` 和 `WCONTINUED` 中的一个事件。对于 `CLD_EXITED`，`si_status` 字段包含完整的 32 位退出码。对于其他事件，它包含信号编号。使用 `WNOWAIT` 时，事件保留给下一次 `waitid` 或 `waitpid`。如果存在匹配的子进程但所需事件尚不可用，`WNOHANG` 在 Rust 中返回 `Ok(None)`，在 C 中将 `si_pid` 和 `si_signo` 清零。[POSIX waitid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/waitid.html) · [客户机检查](src/bin/fork-probe.rs)

<a id="группы-процессов-и-сеансы"></a>

<a id="process-groups-and-sessions"></a>

### 进程组和会话

启动应用程序在会话和组 1 中启动。`getppid` 返回父进程的 PID，对于没有父进程的进程返回 0。`getpgrp()` 返回当前进程的 PGID。`getpgid(pid)` 和 `getsid(pid)` 查询指定进程的组和会话。PID 为 0 选择当前进程。

`setpgid(pid, pgid)` 更改当前进程或同一会话中其子进程的组。例如，`setpgid(child, 0)` 创建以子进程 PID 命名的组。父进程只能在子进程成功 `execve` 或 `fexecve` 之前调用此函数。`setsid()` 创建以调用进程 PID 命名的会话和组，前提是其 PID 作为组号空闲。`fork` 继承组和会话，启动新映像会保留它们。控制终端和作业控制信号尚不可用。[调度器策略](../kernel/src/scheduler/process.rs) · [客户机示例](src/bin/fork-probe.rs) · [C ABI](include/unistd.h)

<a id="сетевой-порядок-байтов"></a>

<a id="network-byte-order"></a>

### 网络字节序

在 C 中，头文件 `<arpa/inet.h>` 提供 `htons` 和 `htonl` 用于以网络字节序写入 16 位和 32 位数字，以及 `ntohs` 和 `ntohl` 用于反向转换。函数 `inet_pton` 和 `inet_ntop` 在进程内存中在文本和网络字节之间转换 IPv4 和 IPv6 地址。对于旧版应用程序，`inet_addr` 接受一到四个十进制、八进制或十六进制表示法的组件：例如，`127.1` 表示 `127.0.0.1`。解析错误和广播地址产生相同的值。`inet_ntoa` 在共享缓冲区中返回十进制 IPv4 表示法，该缓冲区在下一次调用时被覆盖。对于带端口的地址，使用 `struct sockaddr_in` 或 `struct sockaddr_in6`；对于未知族的 `getsockname` 结果，使用 `struct sockaddr_storage`。客户机传输支持本地套接字 `AF_UNIX`。

在 `<netdb.h>` 中，可按名称、别名或编号查找协议，并可顺序迭代记录。例如，标准映像中的 `getprotobyname("tcp")->p_proto` 等于 6。在解引用结果之前，应用程序检查它是否为 NULL。记录从进程命名空间中的 `/etc/protocols` 读取。`setprotoent(1)` 回绕目录并在查找之间保持描述符打开；`endprotoent()` 关闭它。[目录格式](../rootfs/etc/protocols) · [客户机测试](tests/protocol-db.c)

同一头文件提供 `getservbyname`、`getservbyport`、`getservent`、`setservent` 和 `endservent`。它们通过客户机文件命名空间读取 `/etc/services`。例如，标准映像中的 `getservbyname("www", "tcp")` 返回 HTTP 记录，`ntohs(entry->s_port)` 给出 80。按端口搜索时，传入 `htons(port)`。空协议指针允许任何传输。这些函数对服务查找结果使用共享存储，而协议数据库有自己的游标和结果。[服务参考](../rootfs/etc/services) · [客户机测试](tests/protocol-db.c)

`gai_strerror(code)` 为来自 `<netdb.h>` 的每个代码 `EAI_*` 返回不可变的消息。对于 `EAI_SYSTEM`，可以从保存的 `errno` 中找到具体原因。对于未知代码，包括 0，该函数返回字符串 `Unknown address lookup error`。

`getnameinfo` 将 IPv4 或 IPv6 地址转换为主机名和服务名。主机名首先在 `/etc/hosts` 中查找。如果没有记录，解析器通过与 `getaddrinfo()` 相同的 DNS 服务器请求 PTR。对于 IPv4，使用 `in-addr.arpa`；对于 IPv6，使用 `ip6.arpa`；对于带有嵌入 IPv4 地址的 IPv6，使用嵌入地址区域。`NI_NUMERICHOST` 跳过主机名查找。服务名取自进程命名空间中的 `/etc/services`。对于 TCP 和 UDP，可以为同一端口分配不同的名称。如果没有记录，该函数返回数字地址或端口，并且在 `NI_NAMEREQD` 的情况下，对于未知主机返回 `EAI_NONAME`。临时 DNS 故障返回 `EAI_AGAIN`。对于已知的本地区域，`getnameinfo()` 返回 `%eth0`，并且在 `NI_NUMERICSCOPE` 的情况下返回 `%1`。`getaddrinfo()` 对链路本地地址接受两种变体。每次调用都独立读取目录并保存枚举位置 `getservent`。[客户机检查](tests/nameinfo.c)

`getaddrinfo` 通过相同的目录执行正向查找。例如，`getaddrinfo("localhost", "http", &hints, &list)` 与 `SOCK_STREAM` 一起给出端口 80 的地址。使用 `AF_INET6` 时，`AI_V4MAPPED` 选项允许返回 IPv4 地址，并且 `AI_ALL` 与其一起启用两个地址族。该列表属于调用代码：`freeaddrinfo` 释放它或分离的尾部。在 `/etc/hosts` 中查找后，解析器通过进程命名空间读取当前的 `/etc/resolv.conf`。它按声明顺序使用最多三条带有数字 IPv4 或 IPv6 地址的 `nameserver` 记录。例如，`nameserver fd77::1` 选择客户机以太网另一端的 IPv6 服务器。在标准配置文件中，`nameserver fe80::1%eth0` 从本地地址 `fe80::2` 联系同一通道上的 DNS 服务器。区域可以通过接口名或其索引指定，例如 `%1`。A、AAAA 和 PTR 查询遵循所选服务器的地址族。遇到临时错误时，解析器尝试下一个服务器。解析器为查询选择随机标识符和源 UDP 端口。对于被截断的 UDP 响应，解析器通过 TCP 向同一服务器重复查询。`AI_ADDRCONFIG` 考虑客户机网络服务中可用的地址族。TCP 响应限制为 4096 字节；每种记录类型最多存储 16 个地址。[客户机检查](tests/addrinfo.c)

`search` 指令最多设置六个后缀，而 `domain` 设置一个。这些指令中最后一条生效。默认情况下，带有一个或多个点的名称首先作为绝对名称检查。`options ndots:N` 将不同于 0 的阈值设置为 15。对于带尾点的名称，不添加后缀。如果当前名称没有地址，解析器检查下一个名称，而临时故障会停止搜索。

默认情况下，解析器给每次尝试 750 毫秒，整个搜索三秒。`options timeout:N` 以整秒设置每次尝试的时间。正值限制为 30 秒。所有名称变体和地址类型的总体限制是三秒与对已配置服务器进行两遍遍历的时间中的较大者。被截断的响应和 TCP 重试使用同一次尝试的截止时间。[客户机 DNS 检查](../tests/network-dns.py)

当网络服务启用时，来自 `<net/if.h>` 的 `if_nameindex()` 返回带有索引 1 的 `eth0` 以及一个终止记录。`if_nametoindex()` 和 `if_indextoname()` 使用相同的数据。通过 `if_freenameindex()` 释放列表。没有网络服务时，只有终止记录可用。查找未知接口会报告 `ENXIO`。在 Rust 中，同一接口返回 `socket::network_interface()`。[有网络时检查](../net/examples/network-dns-probe.rs) · [无网络时检查](tests/host-identity.c)

IPv4 网络目录可通过 `getnetent`、`getnetbyname` 和 `getnetbyaddr` 获得。在 `/etc/networks` 中，每条记录包含一个名称、一到四个十进制八位组以及可选别名。`n_net` 字段包含主机字节序的网络号；例如，`172.16` 给出 `0xac10`。应用程序在下一次访问目录之前复制所需字段，并同步来自多个线程的调用。`setnetent` 重新开始迭代，`endnetent` 释放资源。[客户机检查](tests/protocol-db.c)

`gethostent()` 依次返回 `/etc/hosts` 条记录，包括规范名称、别名以及网络字节序的地址。在文件末尾，该函数返回 NULL。`sethostent(1)` 倒回目录并用 `FD_CLOEXEC` 持有文件描述符。调用 `endhostent()` 会关闭它。对于来自多个线程的枚举，应用程序同步访问并在下一次调用之前复制所需字段。[客户机检查](tests/addrinfo.c)

当调用 `inet_ntoa` 时，原生 DCPU-32 ABI 传递 `struct in_addr` 副本的地址。对于项目使用 Clang 的中间 ARM 前端构建的 C 代码，头文件选择一个入口点，该入口点将相同的 IPv4 地址作为单个 32 位字传递。两个入口点使用相同的格式化器。[ABI 客户机测试](tests/network-order.c)

<a id="потоковые-сокеты-ipv6"></a>

<a id="ipv6-stream-sockets"></a>

### IPv6 流套接字

打开 `socket(AF_INET6, SOCK_STREAM, IPPROTO_TCP)` 会在 9P 网络服务的 `tcp6` 导出中分配一个会话。客户端对出站连接使用 `connect`，或对入站连接使用 `bind`、`listen` 和 `accept4`。在 Rust 中，`bind_ipv6`、`connect_ipv6` 和 `accept4_ipv6` 可用于这些地址。入站 EOF 和 `shutdown(SHUT_WR)` 仅关闭流的相应方向。[TCP IPv6 客户机检查](../tests/network-tcp6.py)

绑定到`::`会在`fd77::2`以及通道本地的`fe80::2`上接受TCP连接。对于已接受的连接，`getsockname`报告目标地址，而对于`fe80::/64`地址，本地和远程名称在`sin6_scope_id`中包含索引`eth0`。对于到邻居的出站连接，可以传递来自`getaddrinfo("fe80::1%eth0", …)`的地址。

对于 `AF_INET6` 流套接字，可以在绑定之前设置 `IPV6_V6ONLY=0`。在此模式下绑定到 `::` 会为两个地址族保留端口。单个 `accept4` 接受来自共享队列的连接，并且 IPv4 地址以 `::ffff:a.b.c.d` 返回。相同的地址可以传递给 `bind` 和 `connect`。默认情况下，`IPV6_V6ONLY` 等于 1。

要重启TCP监听器，请在旧套接字和新套接字上于`bind`之前，在`SOL_SOCKET`级别设置`SO_REUSEADDR`。已接受的连接会继承该选项。旧监听器关闭后，新监听器可以在先前连接仍打开或处于`TIME_WAIT`时接管端口。禁止同时存在两个在重叠地址和端口上的监听器。[重启客户机检查](../tests/network-accept.py)

使用 `bind` 和端口 0，以及使用未绑定 TCP 套接字的 `connect` 或 `listen` 时，网络服务从范围 49152–65535 中的随机位置开始搜索空闲端口。它跳过具有重叠地址的端口，包括文件描述符关闭后仍处于活动状态的 TCP 绑定。应用程序通过 `getsockname` 获得分配的端口。[出站 TCP 检查](../tests/network-connect.py)

对于短TCP写入，启用`<netinet/tcp.h>`并设置`setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &enabled, sizeof enabled)`。非零值禁用Nagle算法，零则恢复它。当前值由`getsockopt()`返回。该选项由描述符副本共享，已接受的连接会继承监听器的设置。在Rust中，使用`dcpu32_user::socket::{getsockopt, setsockopt, TCP_NODELAY}`。该服务通过9P在`tcp/N/nodelay`或`tcp6/N/nodelay`中读取和写入一个字节0或1。[以太网上的TCP检查](../tests/network-tcp6.py)

对于 TCP，空的 `send` 和 `sendmsg` 通过 9P 检查写入状态。在尚未建立连接的套接字上，它们返回 `ENOTCONN`；在写侧打开的连接上，返回零；在 `shutdown(SHUT_WR)` 或 `shutdown(SHUT_RDWR)` 之后，返回 `EPIPE`。`MSG_NOSIGNAL` 标志抑制 `SIGPIPE`。[客户机检查](../tests/network-connect.py)

在远程端发送 FIN 之后，`poll` 报告可读取剩余数据和 EOF。当本地写侧打开时，套接字仍可报告 `POLLOUT`。当两个方向都关闭时，即使本地 FIN 尚未确认，`POLLHUP` 也可用。在此状态下，`POLLIN` 允许将数据读取到末尾并获得 EOF。[客户机检查](../tests/network-tcp6.py)

已建立 TCP 连接的重置会创建待处理错误 `ECONNRESET`。在它被取出之前，`poll` 报告 `POLLERR` 以及 `POLLHUP`。先前接收的数据仍然可用。该错误由第一次写操作、数据耗尽后的读操作或 `getsockopt(SOL_SOCKET, SO_ERROR)` 取走。文件描述符副本共享此错误。POSIX 服务通过 `tcp/N/error` 或 `tcp6/N/error` 读取它。单个 9P 请求从偏移零读取四个字节并重置该值。`connect-result` 仍存储连接尝试的结果。[客户机检查](../tests/network-connect.py)

在C中，对`SOCK_STREAM`或`SOCK_SEQPACKET`调用`sendto`会向已连接的对端发送数据，无论传入的地址是什么。在`SOCK_STREAM`上，调用`recvfrom`会按照`recv`的规则读取流，并在成功时将地址长度设置为零。使用`NULL`时，这两个函数会立即调用`send`或`recv`，而不是使用地址。其他调用会先请求`SO_TYPE`。[客户机检查](../tests/network-connect.py)

<a id="датаграммы-ipv6"></a>

<a id="ipv6-datagrams"></a>

### IPv6 数据报

客户机应用程序打开 `socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP)` 并将 `struct sockaddr_in6` 传递给 `bind`、`connect`、`sendto` 和 `sendmsg`。`recvfrom` 和 `recvmsg` 返回发送方的地址。`getsockname` 和 `getpeername` 报告本地和远程地址。在 Rust 中，`bind_ipv6`、`connect_ipv6`、`sendto_ipv6`、`recvfrom_ipv6` 及其带 I/O 向量的变体可用。这些操作使用 [9P 网络服务的 `udp6` 导出](../README.zh-Hans.md#ipv6-в-сетевой-службе)。

默认情况下，`IPV6_V6ONLY` 等于 1。在此模式下，IPv4 和 IPv6 UDP 套接字可以使用相同的端口号，包括绑定到 `0.0.0.0` 和 `::` 时。对于 UDP 套接字 `AF_INET6`，可以在绑定之前设置 `IPV6_V6ONLY=0`。将此类套接字绑定到 `::` 会在两个地址族中保留端口。地址 `::ffff:0.0.0.0` 仅为 IPv4 保留端口，而特定地址将绑定限制在其地址族。IPv4 数据报对应用程序可见为 `::ffff:a.b.c.d`，并且最多可包含 1472 字节。

空的 `sin6_scope_id` 选择默认接口。索引 `eth0` 显式选择同一接口，未知索引返回 `ENODEV`。对于接收到的链路本地地址，libc 返回以太网接口索引。返回地址时，`sin6_flowinfo` 字段被清零。[C ABI 和 Rust API 的客户机检查](../tests/network-udp.py)

要向`255.255.255.255`或子网广播地址发送UDP，请在`SOL_SOCKET`级别启用`SO_BROADCAST`。网络服务在`connect`时以及每次发送时检查该选项。当该选项被禁用时，这些操作返回`EACCES`。该规则适用于IPv4映射地址。描述符副本使用单个选项值。[客户机检查](../tests/network-udp.py)

如果每个具有此类绑定的套接字都启用了该选项，`SO_REUSEADDR` 允许重叠的 UDP 绑定。单播数据报只有一个接收者。服务首先考虑与已连接对方地址的匹配，然后是精确的本地地址、套接字地址族与数据包地址族之间的匹配，以及成功 `bind` 的时间。当条件相等时，最后绑定的套接字接收它。广播数据报被投递到所有匹配的队列。[重新绑定客户机检查](../tests/network-udp.py)

使用 `bind` 和端口 0，或在未绑定的 UDP 互联网套接字上执行第一个操作 `connect` 或 `sendto` 时，网络服务在范围 49152–65535 中选择一个空闲端口。它从客户机熵设备获得的随机位置开始搜索，并跳过被重叠绑定占用的端口。分配的端口可通过 `getsockname` 获得，并且在 UDP 套接字与远程地址断开连接时保留。[临时端口选择](https://www.rfc-editor.org/rfc/rfc6056.html#section-3.3.1)

要接收IPv6多播，请将UDP套接字绑定到组地址或`::`上的端口。在C中，从`<netinet/in.h>`向`setsockopt`传递`struct ipv6_mreq`，级别为`IPPROTO_IPV6`，选项为`IPV6_JOIN_GROUP`或`IPV6_LEAVE_GROUP`。在Rust中，使用`join_ipv6_group`和`leave_ipv6_group`。索引0选择`eth0`。描述符副本共享成员资格，关闭套接字的最后一个引用会移除其订阅。通过`udp6/N/ctl`，POSIX服务将命令`join АДРЕС`和`leave АДРЕС`传递给9P服务器。服务器为每个套接字最多存储四个组，并订阅以太网接口，直到最后一个成员离开。[多播客户机检查](../tests/network-udp.py)

对于已连接的 UDP 套接字，`shutdown` 通过 `udp/N/ctl` 或 `udp6/N/ctl` 关闭读、写或两个方向。`SHUT_RD` 保留已接收数据报的队列并停止接收新数据报。队列耗尽后，`recv` 返回零，并且 C 调用 `recvfrom` 也将地址长度设置为零。返回强制发送方地址的 Rust 包装器在这种情况下返回 `ENOTCONN`。`SHUT_WR` 禁止进一步发送，并产生错误 `EPIPE`。两个方向都关闭后，`poll` 报告 `POLLHUP`。文件描述符副本共享状态。未分配对方的套接字对 `shutdown` 响应错误 `ENOTCONN`。[客户机检查](../tests/network-udp.py)

<a id="ipv4-multicast"></a>

### IPv4 组播

要接收IPv4多播，请将UDP套接字`AF_INET`绑定到组地址或`0.0.0.0`上的端口。在C中，从`<netinet/in.h>`向`setsockopt`传递`struct ip_mreq`，级别为`IPPROTO_IP`，选项为`IP_ADD_MEMBERSHIP`或`IP_DROP_MEMBERSHIP`。`imr_multiaddr`字段指定组，`imr_interface`指定`0.0.0.0`，以选择默认接口或客户机`eth0`的地址（`10.77.0.2`）。在Rust中，`join_ipv4_group`和`leave_ipv4_group`可用。

POSIX 服务通过 9P 将 `join группа интерфейс` 或 `leave группа интерфейс` 写入 `udp/N/ctl`。`dup` 之后的文件描述符使用单个套接字的成员资格。每个接收套接字单独加入组，关闭具有给定成员资格的最后一个套接字会移除接口订阅。[Rust API](src/socket.rs) · [客户机检查](../tests/network-udp.py)

<a id="локальные-потоковые-сокеты"></a>

<a id="local-stream-sockets"></a>

### 本地流套接字

`sockatmark(fd)` 对本地套接字返回 0，因为它们的队列缺少带外数据标记。该检查保留接收队列。对于其他类型的打开文件描述符，返回错误 `ENOTTY`；对于无效的文件描述符，返回 `EBADF`。

`socketpair(AF_UNIX, SOCK_STREAM, 0)` 创建两个已连接的描述符。两个方向都通过 `read` 和 `write` 传输字节，包括缓冲的 IPC 调用。`SOCK_NONBLOCK`、`SOCK_CLOEXEC` 和 `SOCK_CLOFORK` 在创建时设置。`dup` 和 `fork` 共享套接字端的状态。`shutdown(SHUT_WR)` 停止写入，另一端将队列读取到末尾并收到 EOF。`SHUT_RD` 停止读取并释放接收队列。就绪状态反映在 `poll` 和 `select` 中，`fstat` 报告套接字类型。Rust API 在 `dcpu32_user::socket` 中，C API 在 `<sys/socket.h>` 中。[客户机示例](src/bin/socketpair-probe.rs) · [POSIX socketpair](https://pubs.opengroup.org/onlinepubs/9799919799/functions/socketpair.html)

`send` 和 `recv` 使用相同的缓冲交换。`MSG_NOSIGNAL` 返回 `EPIPE` 而不发送信号。`MSG_PEEK` 复制可用字节，并将它们保留在队列中。`MSG_WAITALL` 跨 IPC 缓冲区边界继续读取，直到指定长度，并在 EOF、中断或非阻塞等待时返回已读取的部分。与 `MSG_PEEK | MSG_WAITALL` 组合时，返回可用字节。不支持的标志给出 `EOPNOTSUPP`。[POSIX send](https://pubs.opengroup.org/onlinepubs/9799919799/functions/send.html) · [POSIX recv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/recv.html)

`sendmsg` 和 `recvmsg` 通过 1–16 缓冲区列表在已连接的流套接字上传输数据。在 Rust 中，函数接受缓冲区切片；在 C 中，使用 `struct msghdr`。微内核验证该列表并按 `iovec` 的顺序传输数据。支持部分结果以及标志 `MSG_PEEK`、`MSG_WAITALL` 和 `MSG_NOSIGNAL`。[客户机检查](src/bin/socketpair-probe.rs) · [POSIX sendmsg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sendmsg.html) · [POSIX recvmsg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/recvmsg.html)

对于 `SCM_RIGHTS`，在 Rust 中使用 `sendmsg_with_rights` 和 `recvmsg_with_rights`，或在 C 中使用 `msg_control` 配合 `SOL_SOCKET` 和 `SCM_RIGHTS`。连同至少一个字节的数据，最多可发送 32 个文件描述符。接收方获得新的文件描述符编号，它们共享原始的打开描述，包括偏移量和状态标志。`MSG_CMSG_CLOEXEC` 和 `MSG_CMSG_CLOFORK` 在调用返回前设置新文件描述符的标志。如果空间不足或达到 `RLIMIT_NOFILE`，则返回 `MSG_CTRUNC`。`MSG_PEEK` 产生独立的文件描述符并将消息保留在队列中。如果没有控制数据缓冲区，普通读取会释放已传输的引用。带有 `SCM_RIGHTS` 的区段之后的数据可供下一次调用使用。[C ABI](include/sys/socket.h) · [客户机检查](src/bin/probes/socket_rights.rs)

超时 `SO_RCVTIMEO` 和 `SO_SNDTIMEO` 在 C 中通过 `setsockopt` 设置，在 Rust 中通过 `setsockopt_timeval` 设置。零值 `timeval` 移除限制，而非零值根据客户机的单调时钟设置一个间隔。在 `dup` 和 `fork` 之后，这些参数由同一套接字的文件描述符共享。通过 `accept` 获得的套接字初始超时为零。`SO_RCVTIMEO` 限制读取的等待时间，`accept`、`SO_SNDTIMEO` 限制写入和阻塞的 `connect`。当期限届满时，如果操作尚未传输任何内容，则返回 `EAGAIN`。`MSG_WAITALL` 使用单个截止时间并返回已读取的字节。如果尚未传输字节，被拦截的信号会以 `EINTR` 终止定时调用。`MSG_DONTWAIT` 使对 `send`、`recv`、`sendmsg` 或 `recvmsg` 的单次调用变为非阻塞，同时保留 `O_NONBLOCK` 的值。[客户机检查](src/bin/probes/socket_timeouts.rs)

<a id="локальные-датаграммы"></a>

<a id="local-datagrams"></a>

### 本地数据报

`AF_UNIX/SOCK_DGRAM` 支持 `socketpair` 和 `/tmp` 中的名称，包括 9P 配置文件。`sendto` 接受目标地址，如果发送时指定了发送方名称，`recvfrom` 返回该名称。`connect` 选择默认接收方并将接收限制为该发送方。`sendto` 可以指定不同的接收方。在 C 中使用 `connect` 配合 `AF_UNSPEC`，在 Rust 中使用 `disconnect_datagram` 来移除此绑定。[客户机示例](src/bin/probes/unix_datagram.rs)

单次读取操作接收一个数据报，包括零大小数据报。如果缓冲区较小且缺少 `MSG_PEEK`，则丢弃尾部。`recvmsg` 通过 `MSG_TRUNC` 报告截断，输入上的同一标志返回原始数据报长度。`MSG_WAITALL` 保留消息边界。该服务最多存储 16 条消息，每条最多 3968 字节，每个套接字最多八条。此池由数据报和 `SOCK_SEQPACKET` 共享。`poll`、超时和 `MSG_DONTWAIT` 使用 POSIX 服务的共享事件循环。[队列](src/descriptors/packet.rs)

在C中，目标或源地址可通过`sendmsg`和`recvmsg`中的`msg_name`获得。在Rust中，为此提供了`sendmsg_to`和`recvmsg_from`。每个数据报可通过`SCM_RIGHTS`传输最多32个描述符，包括数据缓冲区长度为零的消息。数据截断（`MSG_TRUNC`）和描述符截断（`MSG_CTRUNC`）会分别报告。在`MSG_PEEK`之后，消息仍留在队列中。关闭套接字、在接收者更改时清空队列以及普通接收会释放剩余引用。[客户机检查](src/bin/probes/unix_datagram_rights.rs) · [C ABI](include/sys/socket.h)

<a id="именованные-соединения"></a>

<a id="named-connections"></a>

### 命名连接

命名连接由调用 `socket(AF_UNIX, SOCK_STREAM, 0)`、`bind` 和 `listen` 创建。客户端调用 `socket` 和 `connect`；服务器通过 `accept` 获得文件描述符。在 Rust 中，路径由 `UnixAddress::new(b"/tmp/service.sock")` 指定。在 C 中，使用 `struct sockaddr_un` 并在 `sun_path` 中以 NUL 终止。`getsockname` 和 `getpeername` 返回地址，对于未命名端仅返回地址族。[客户机示例](src/bin/probes/unix_socket.rs) · [Rust API](src/socket.rs) · [sys/un.h](include/sys/un.h)

`accept4`在描述符发出之前，在已接受的套接字上设置`SOCK_NONBLOCK`、`SOCK_CLOEXEC`和`SOCK_CLOFORK`。是否等待连接由监听器模式决定。未知位会产生`EINVAL`，同时将连接保留在队列中。在Rust中，使用`dcpu32_user::socket::accept4(fd, flags)`；在C中，从`<sys/socket.h>`使用`accept4(fd, address, &length, flags)`。[POSIX accept](https://pubs.opengroup.org/onlinepubs/9799919799/functions/accept.html) · [客户机检查](src/bin/probes/unix_socket.rs)

在`SOL_SOCKET`级别的`getsockopt`会为`SO_TYPE`返回`SOCK_STREAM`，并为`SO_ACCEPTCONN`返回当前监听器状态。`SO_SNDBUF`和`SO_RCVBUF`报告每个方向的固定队列容量，即4096字节。这些选项可在Rust和C中读取。[POSIX getsockopt](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getsockopt.html)

`bind` 在 `/tmp` 中或可写的 exFAT 上创建 `S_IFSOCK` 节点，并考虑 `umask`。`connect` 通过命名空间解析路径，检查节点上的写权限，并通过卷号和 inode 对查找监听器。重命名会保留绑定，而 `unlink` 会释放该名称以供新套接字使用。名称移除后，已打开的连接继续工作。关闭最后一个监听器描述符会保留其节点，直到 `unlink`。在 9P 配置文件中，节点由文件服务创建。[9P 命名空间](../9p.zh-Hans.md#загрузочное-пространство-имён)

`accept`、`accept4` 和 `connect` 检查是否有待处理的线程取消。对于阻塞操作，POSIX 服务按线程的 IPC 地址存储等待。取消时，它移除等待，同时保留监听器和已发起的连接尝试，只要相应的套接字保持打开。`send`、`sendto`、`sendmsg`、`recv`、`recvfrom` 和 `recvmsg` 使用相同的机制。套接字上的普通 `read`、`readv`、`write` 和 `writev` 也支持来自工作线程的等待和取消。取消 `MSG_WAITALL` 时，已复制的字节保留在线程的缓冲区中，被取消的等待不再从套接字读取。

工作线程可以通过 `socketpair` 创建对，将套接字置于监听模式，并获取本地和远程地址。对于数据报套接字，可以通过 `connect(AF_UNSPEC)` 重置地址。在 `shutdown(SHUT_WR)` 之后，当数据队列变空时，另一端的待处理读取会收到 EOF。[客户机检查](tests/pthread-cancel-socket.c)

<a id="соединения-с-границами-сообщений"></a>

<a id="connections-with-message-boundaries"></a>

### 具有消息边界的连接

`AF_UNIX/SOCK_SEQPACKET` 通过 `socketpair` 支持未命名对，并通过 `bind`、`listen`、`connect` 和 `accept4` 支持命名连接。9P 配置文件中的名称与流套接字经过相同的命名空间。从 Rust API 中的 `socketpair(AF_UNIX, SOCK_SEQPACKET, 0)`、`send(a, b"hello", 0)`、`recv(b, &mut buffer, 0)` 场景开始。[客户机场景](src/bin/probes/unix_seqpacket.rs) · [连接队列](src/descriptors/connect.rs) · [I/O 适配器](src/server/pipe_io/packet.rs)

每次发送形成一条最多 3968 字节的消息。`recvmsg` 为完整消息设置 `MSG_EOR`，包括空消息，并在数据截断时设置 `MSG_TRUNC`。`MSG_WAITALL` 在单条消息内读取，`SCM_RIGHTS` 随消息一起传递最多 32 个打开描述。`sendto` 使用已建立的连接；`recvfrom` 返回发送方的名称（如果指定了名称）。接收 `recvmsg` 中的 POSIX 标志 `MSG_EOR` 允许将空消息与 EOF 区分开。[POSIX 套接字](https://pubs.opengroup.org/onlinepubs/9799919799/functions/socket.html) · [POSIX recvmsg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/recvmsg.html)

在 `shutdown(SHUT_WR)` 之后，接收方排空队列并收到 EOF。相反方向保持打开。在存在未读传入消息时关闭，以及关闭具有待处理 `accept` 连接的监听器，会给另一方一个 `ECONNRESET` 事件。它由 `SO_ERROR` 的第一次发送、接收或读取调用接收。[消息队列](src/descriptors/packet.rs)

空队列会阻塞 `accept`，或在 `O_NONBLOCK` 下产生 `EAGAIN`。当 `accept` 可以接受连接时，`poll` 和 `select` 报告监听器可读就绪。当有空闲流缓冲区可用时，该配置文件支持每个监听器最多八个待处理连接。当队列满时，`connect` 根据客户机的单调时钟最多等待五秒。在 `O_NONBLOCK` 模式下，它返回 `EINPROGRESS`，等待期间重复调用会产生 `EALREADY`。没有 `SA_RESTART` 的被拦截信号会以 `EINTR` 中断阻塞调用，同时保留连接尝试。在 `SA_RESTART` 下，该调用会在原始截止时间内继续等待同一次尝试。当截止时间到期时，该尝试会从 `ETIMEDOUT` 中移除。`poll` 和 `select` 通过写就绪来指示完成，而 `getsockopt(SOL_SOCKET, SO_ERROR)` 返回并清除延迟错误。[POSIX connect](https://pubs.opengroup.org/onlinepubs/9799919799/functions/connect.html) · [POSIX sigaction](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigaction.html) · [POSIX accept](https://pubs.opengroup.org/onlinepubs/9799919799/functions/accept.html)

<a id="блокировки-диапазонов"></a>

<a id="range-locks"></a>

### 范围锁

对于常规文件，`F_GETLK`、`F_SETLK`、`F_SETLKW` 以及命令 `F_OFD_*` 可通过 C 的 `fcntl(fd, command, &flock)` 或 Rust 的 `lock::fcntl_lock` 使用。`lockf` 使用相同的进程锁。支持相对于文件开头、当前位置和文件末尾的范围。零长度覆盖直到最大偏移量的所有字节，包括随后添加的字节。锁是建议性的，并在锁请求时应用。

当进程对同一文件的任何文件描述符被关闭以及进程退出后，进程锁被释放。在 `fork` 之后，如果文件描述符被继承，子进程会收到打开描述的引用。只要至少有一个文件描述符引用它，描述锁就保持有效。关闭 `FD_CLOEXEC` 遵循相同的规则。

非阻塞请求通过 `EAGAIN` 报告冲突。阻塞请求在等待前记住绝对范围。被拦截的信号会以 `EINTR` 终止它而不获取。检测到进程所有者之间的等待循环会产生 `EDEADLK`。服务限制为 64 个持有的范围。[C ABI](include/fcntl.h) · [客户机示例](src/bin/lock-probe.rs) · [POSIX fcntl](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fcntl.html)

<a id="синхронная-запись"></a>

<a id="синхронное-чтение-и-запись"></a>

<a id="synchronous-read-and-write"></a>

### 同步读写

工作线程 pthread 可以在另一个线程通过 `MAP_SHARED` 写入后调用 `fsync`、`fdatasync` 或 `sync`。在 exFAT 上，客户机测试会在以只读卷重启后验证保存的字节。[写入检查](src/bin/exfat-probe.rs) · [重启后检查](../tests/exfat.py)

`sync()` 将共享映射中的待处理写入刷新到其存储，并通过卷根 `fid` 上的 `Tfsync` 请求对持久卷进行完整刷新。这也适用于挂载在 `/storage/data` 下的卷。该系统调用不需要应用程序描述符。Rust API 返回操作结果，而 C `sync(void)` 没有返回值。[POSIX sync](https://man7.org/linux/man-pages/man3/sync.3p.html)

`fsync(fd)` 请求将文件数据与元数据一起保存。`fdatasync(fd)` 请求数据以及读取它所需的元数据。对于 9P，这些变体在打开的 `fid` 上作为 `Tfsync` 传递。导出到 RAM 会在内存中确认完成。

`fsync`、`fdatasync` 和 `msync` 在请求 POSIX 服务之前检查是否有待处理的线程取消。在取消被禁用时，执行同步，并且取消请求保留到状态恢复后的下一个取消点。[客户机检查](tests/pthread-cancel-sync.c)

`sysconf(_SC_FSYNC)`、`<unistd.h>` 中的宏 `_POSIX_FSYNC` 以及命令 `getconf _POSIX_FSYNC` 报告文件同步选项的值 `202405`。[POSIX sysconf](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/unistd.h.html)

应用程序可以在 `#if` 中检查 `_POSIX_MONOTONIC_CLOCK`、`_POSIX_SHARED_MEMORY_OBJECTS`、`_POSIX_JOB_CONTROL` 和 `_POSIX_SAVED_IDS`。相应的请求 `sysconf()` 和 `getconf` 给出相同的值。[从客户机 C 应用程序检查](tests/sysconf-options.c)

标志 `O_SYNC` 和 `O_DSYNC` 适用于 `write`、`pwrite` 和 `writev`。该标志存储在打开描述中，并在 `dup` 或 `fork` 后可通过 `F_GETFL` 看到。如果两者都设置，则应用 `O_SYNC`。多块 `writev` 会在接受数据后发送单个 `Tfsync`。发生刷新错误时，该调用返回错误并保留先前的偏移量。存储可能已经接受了数据。[客户机示例](src/bin/sync-probe.rs) · [POSIX write](https://pubs.opengroup.org/onlinepubs/9799919799/functions/write.html)

`O_RSYNC` 可用于常规文件。在 `read`、`pread`、`readv` 和 `preadv` 之前，文件服务完成待处理的写入，包括通过共享映射的写入。默认情况下以及使用 `O_DSYNC` 时，数据与读取所需的元数据同步。使用 `O_SYNC` 时，服务在返回字节之前还会保存读取时更新的元数据。在 9P 配置文件中，为此使用 `Tfsync`。`F_SETFL` 设置共享打开文件描述上的同步标志。[客户机检查](src/bin/sync-probe.rs) · [POSIX open](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open.html)

对于支持同步 I/O 的文件，`pathconf(path, _PC_SYNC_IO)` 和 `fpathconf(fd, _PC_SYNC_IO)` 返回 `1`。对于目录、管道和其他不支持的对象，Rust 返回 `None`，C 返回 `-1` 并保留 `errno`，而 `getconf _POSIX_SYNC_IO путь` 输出 `undefined`。路径解析和文件描述符错误按通常方式返回。[POSIX pathconf](https://man7.org/linux/man-pages/man3/fpathconf.3p.html)

通过 9P 的 exFAT 检查写入 `MAP_SHARED`，使用 `O_RSYNC` 执行读取，并使用同一磁盘重启客户机。在两种同步模式下，重启后读取时保存的数据必须可读。[exFAT 客户机检查](../tests/exfat.py)

<a id="резервирование-места"></a>

<a id="space-reservation"></a>

### 空间预留

`_POSIX_ADVISORY_INFO`、`sysconf(_SC_ADVISORY_INFO)` 和 `getconf _POSIX_ADVISORY_INFO` 报告 `202405` 修订版。在常规 tmpfs 文件上，预留、I/O 提示和缓冲区大小建议可用。可以通过 `_PC_FALLOC` 检查特定卷上的预留支持。

工作 pthread 可以通过 `truncate`、`ftruncate` 更改文件大小，并通过 `posix_fallocate` 预留空间。其他线程通过它们对同一文件的文件描述符看到新大小。打开文件的共享位置保持不变。[客户机检查](src/bin/semaphore-probe.rs)

`posix_fadvise(fd, offset, len, advice)` 接受关于访问字节范围的提示 `POSIX_FADV_*`。零长度指定从偏移量到最大文件位置的范围。C 直接返回错误码并保留 `errno`。POSIX 服务验证文件描述符，对于管道和 FIFO 返回 `ESPIPE`，对于负长度或未知提示返回 `EINVAL`。允许负偏移量。在当前配置文件中，提示不改变缓存设置，因此 POSIX 服务的本地状态足以处理它们。位置和文件大小保持不变。工作 pthread 可以为打开的文件传递提示，或通过 `mkfifoat` 创建 FIFO。对于打开的 FIFO，`posix_fadvise` 返回 `ESPIPE` 并保留交换数据的能力。[C 头文件](include/fcntl.h) · [客户机检查](src/bin/file-probe.rs) · [POSIX posix_fadvise](https://pubs.opengroup.org/onlinepubs/9799919799/functions/posix_fadvise.html)

`posix_fallocate(fd, offset, len)` 在 Rust 中可用，在 C 中可通过 [fcntl.h](include/fcntl.h) 使用。对于可写的常规文件，它预留空间直到 `offset + len`，并在必要时增加大小。现有字节和打开描述的位置保持不变。新区域读取为零。C 直接返回错误码并保留 `errno`。`RLIMIT_FSIZE` 限制请求范围的末尾，即使其字节已在文件大小内。如果超出限制，调用返回 `EFBIG` 并发送 `SIGXFSZ`。[POSIX posix_fallocate](https://man7.org/linux/man-pages/man3/posix_fallocate.3p.html)

tmpfs 使用已分配给该文件的内存。常规 exFAT 在分配表中预留簇。TexFAT 返回 `EOPNOTSUPP`，因为写时复制即使在现有文件内也可能需要新簇。用户 POSIX 服务按小端序发送 9P 扩展 `Tallocate`（216），其中包含一个 32 位打开 `fid` 和两个 64 位字段 `offset` 与 `len`。空的 `Rallocate`（217）确认预留。[9P 处理程序](src/ninep/server.rs) · [客户机检查](src/bin/probes/file_allocation.rs)

如果卷支持为常规文件预留，`pathconf(path, _PC_FALLOC)` 和 `fpathconf(fd, _PC_FALLOC)` 返回 `1`。该请求也适用于用于读取的文件描述符。对于 TexFAT、USTAR 和不支持的对象类型，C 返回 `-1` 并保留 `errno`，Rust 返回 `None`。`getconf _POSIX_FALLOC путь` 输出 `1` 或 `undefined`。[POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fpathconf.html)

<a id="векторный-ввод-и-вывод"></a>

<a id="vector-input-and-output"></a>

### 向量输入和输出

`readv` 和 `writev` 按列表顺序在最多 16 个缓冲区的列表之间传输字节。在 Rust 中，传递缓冲区切片，例如 `writev(fd, &[header, body])`。在 C 中，传递 `<sys/uio.h>` 的数组 `struct iovec`。零长度元素会被跳过。总长度超过 `SSIZE_MAX` 会在任何数据传输之前产生 `EINVAL`。

常规文件在 `dup` 和 `fork` 之后保留共享偏移量。POSIX 服务在单个请求中处理整个列表，包括 9P 分多个块传输数据的情况。在管道上，总长度不超过 `PIPE_BUF` 的写入是原子的。对管道进行长时间阻塞写入可能与其他写入交错。终端保留短读的边界。[Rust API](src/uio.rs) · [C ABI](include/sys/uio.h) · [客户机示例](src/bin/uio-probe.rs)

`preadv(fd, buffers, offset)` 和 `pwritev(fd, buffers, offset)` 使用相同的列表，并带有显式的 64 位偏移量，且保留打开描述的位置。`pwritev` 使用提供的偏移量，并且当设置了 `O_APPEND` 时，行为类似于 `pwrite`。对管道、套接字或终端进行定位调用时，对于合适的访问方向返回 `ESPIPE`。在列表的一部分已成功传输后，后续的缓冲区错误返回已传输的字节数。在 C 中，两个函数都声明在 `<sys/uio.h>` 中。[Rust API](src/uio.rs) · [客户机示例](src/bin/uio-probe.rs) · [preadv 和 pwritev](https://man.freebsd.org/cgi/man.cgi?query=preadv&sektion=2)

<a id="готовность-ввода-и-вывода"></a>

<a id="input-and-output-readiness"></a>

### 输入和输出就绪

`poll` 最多接受 32 个文件描述符。以毫秒为单位的超时由单调时间测量。零立即检查，负值等待事件。管道、控制台和常规文件可用，包括通过 9P 打开的文件。无论请求的掩码如何，都会返回关闭、错误和无效文件描述符事件。规范控制台在输入一行或 EOF 后报告就绪。信号处理程序以 `EINTR` 中断等待。Rust API 在 `dcpu32_user::poll` 中，C API 在 `<poll.h>` 中。[客户机示例](src/bin/poll-probe.rs)

`ppoll` 使用相同的文件描述符集合，并接受相对 `timespec`。正的微秒小数部分向上取整。超时指针为空表示无限期等待。如果传入了信号掩码，内核会在检查文件描述符之前安装它，并在退出时恢复原始掩码。如果在临时掩码下就绪与信号传递同时发生，该调用返回 `EINTR`，包括在 `SA_RESTART` 下。[POSIX ppoll](https://pubs.opengroup.org/onlinepubs/9799919799/functions/poll.html)

`select` 和 `pselect` 接受用于读取、写入和异常条件的独立集合。考虑从 0 到 `nfds - 1` 的文件描述符，集合的容量为 32。结果是所有三个集合中置位的位数。出错时，包括 `EBADF` 和 `EINTR`，输入集合保持不变。当超时到期时，它们被清除。常规文件，包括通过 9P 打开的文件，在所有请求的集合中都就绪。管道 EOF 被视为可读就绪。对于管道和控制台，此配置中没有异常条件。`select` 接受以秒和微秒为单位的 `timeval` 并保留其值。`pselect` 接受 `timespec` 和根据 `ppoll` 规则的临时掩码。Rust API 位于 `dcpu32_user::select`，C API 位于 `<sys/select.h>`。[POSIX pselect](https://pubs.opengroup.org/onlinepubs/9799919799/functions/pselect.html)

<a id="сигналы-внутри-процесса"></a>

<a id="signals-within-a-process"></a>

### 进程内信号

`SA_SIGINFO` 标志向处理程序提供信号编号、指向 `siginfo_t` 的指针以及指向 `ucontext_t` 的指针。在 C 中，将该函数赋给 `sigaction` 结构的 `sa_sigaction` 字段。在 Rust 中，通过 `SigAction::with_info` 创建动作。两个对象在处理程序期间均有效。`kill` 和 `raise` 报告 `SI_USER`、PID 以及发送方的真实 UID。`SIGCHLD` 使用与 `waitid` 相同的代码 `CLD_*` 报告 PID、真实 UID 和子进程状态。来自内核的信号（例如来自 `alarm`）报告 `SI_KERNEL`。

上下文包含被中断执行的寄存器、PC 和掩码。从处理程序返回会恢复内核单独保存的副本。[客户机测试](src/bin/signal-wait-probe.rs) · [POSIX sigaction](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigaction.html)

C 语言中的客户机应用程序从 `<setjmp.h>` 获取 `setjmp`、`longjmp`、`_setjmp`、`_longjmp`、`sigsetjmp` 和 `siglongjmp`。在一个保持活动直到跳转的函数中，通过 `if (sigsetjmp(env, 1) == 0)` 验证保留情况。第一次调用返回零，跳转后返回传入的值，如果传入的是零则返回一。`sigsetjmp(env, 1)` 保存信号掩码，以便通过 `siglongjmp` 恢复。`setjmp` 与 `longjmp`、`_setjmp` 与 `_longjmp`，以及 `sigsetjmp(env, 0)` 与 `siglongjmp` 这些对在跳转前后保持掩码不变。[POSIX setjmp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/setjmp.html) · [POSIX sigsetjmp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigsetjmp.html)

在跳转期间，内核释放被放弃的处理程序帧，恢复备用栈状态，并安装保存的继续地址。客户机测试在两种 OS 配置文件中检查嵌套处理程序以及掩码恢复后待处理信号的传递。[客户机测试](tests/jump.s)

硬件异常在引发它的任务中调用处理程序。对于 `SIGILL`，`si_addr` 字段指向指令，`si_code` 报告 `ILL_ILLOPC` 或 `ILL_PRVOPC`。对于 `SIGSEGV` 和 `SIGBUS`，`si_addr` 字段包含访问的虚拟地址。`SEGV_MAPERR` 表示无映射，`SEGV_ACCERR` 表示保护违规，`BUS_ADRALN` 表示未对齐违规，`BUS_ADRERR` 表示物理访问故障。

默认动作、阻塞或忽略同步信号会以该信号终止任务。客户机测试通过 `dcpu32_user::exit` 从处理程序终止进程，对应于 C 函数 `_exit`。POSIX 规定从此类处理程序正常返回是未定义的。[客户机测试](src/bin/vm-probe.rs) · [POSIX 信号规则](https://pubs.opengroup.org/onlinepubs/9799919799/functions/V2_chap02.html#tag_16_04_03)

<a id="резервный-стек-обработчика"></a>

<a id="handler-alternate-stack"></a>

#### 处理程序备用栈

在 C 中，向 `sigaltstack()` 传入一个 `stack_t` 结构，其中包含可写区域的地址、其大小和 `ss_flags = 0`。在 Rust 中，使用 `signal::sigaltstack(Some(SignalStack { … }))`。至少分配 `MINSIGSTKSZ` 字节（2048）；`SIGSTKSZ` 的典型大小为 8192。该区域需要保持到栈被禁用或替换。在信号动作上设置 `SA_ONSTACK`，以便即使主栈不可用处理程序也能运行。

状态查询在备用栈上的处理程序内返回 `SS_ONSTACK`。嵌套处理程序从当前 SP 继续。在 `ucontext_t.uc_stack` 中，该标志描述进入处理程序之前的状态。尝试更改活动栈返回 `EPERM`。要在返回后禁用栈，传入 `SS_DISABLE`。子进程在 `fork()` 时继承该设置。成功的 `exec()` 会重置它。[客户机测试](src/bin/vm-probe.rs) · [POSIX sigaltstack](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigaltstack.html)

`alarm(seconds)` 为每个进程的 `SIGALRM` 设置单个传递超时。倒计时使用单调时间。新调用替换超时，零取消它。返回之前的剩余时间，向上取整到秒。已生成的信号保持排队。`fork` 之后的子进程启动时没有定时器，而 `exec` 保留超时。Rust 调用在 `dcpu32_user::time` 中，C 声明在 `<unistd.h>` 中。[客户机检查](src/bin/clock-probe.rs)

`sigwait` 从先前阻塞的集合中接受一个待处理信号。如果有多个匹配，内核选择编号最低的。被接受信号的掩码和动作保持不变。显式忽略的信号在生成时被丢弃。被阻塞的 `SIGCHLD` 可以以默认动作被接受，然后可以通过 `waitpid` 收集子进程状态。外部处理程序可能在等待期间运行，之后库继续等待。C 调用直接返回错误号，仅在成功时写入信号编号。[POSIX sigwait](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigwait.html)

`sigwaitinfo()` 和 `sigtimedwait()` 从同一阻塞集合中接受信号，并返回原因和发送者信息。对于 `SIGCHLD`，完整的子进程退出代码可用。在 Rust 中，两个调用都返回 `SigInfo`。在 C 中，结果是信号编号，数据通过可选指针写入，错误通过 `errno` 返回。

对 `sigwait`、`sigwaitinfo` 或 `sigtimedwait` 的延迟取消会停止等待，但不会从队列中移除信号。取消 `sigsuspend` 时，微内核在调用清理处理程序之前恢复先前的掩码。[客户机检查](tests/pthread-cancel-signals.c)

`sigtimedwait()` 按单调时钟计算相对超时，向上取整到微秒。零超时轮询已待处理的信号。`EAGAIN` 表示超时到期，`EINTR` 表示被外部处理程序中断，包括用 `SA_RESTART` 安装的处理程序。在 C 中，超时指针为空表示无限期等待。[客户机测试](src/bin/signal-wait-probe.rs) · [POSIX sigtimedwait](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigtimedwait.html)

`sig2str()` 将不带 `SIG` 前缀的信号名称写入大小为 `SIG2STR_MAX` 的缓冲区。`str2sig()` 接受名称、十进制数字以及 `RTMIN+1` 和 `RTMAX-1` 形式的条目。出错时，结果和 `errno` 保持不变。Rust 提供 `signal::signal_name()` 和 `signal::signal_number()`。[C 头文件](include/signal.h) · [POSIX sig2str 和 str2sig](https://pubs.opengroup.org/onlinepubs/9799919799/functions/str2sig.html)

来自 `<signal.h>` 的 `psignal()` 和 `psiginfo()` 将信号描述写入 `stderr`。非空前缀与描述之间用冒号和空格分隔。这些函数和 `perror()` 使用普通流缓冲，保持其方向。输出成功时保留 `errno`，写入出错时设置 `errno` 和流错误指示器。[POSIX psiginfo](https://pubs.opengroup.org/onlinepubs/9799919799/functions/psiginfo.html) · [POSIX perror](https://pubs.opengroup.org/onlinepubs/9799919799/functions/perror.html)

`sigqueue()` 向一个进程发送信号。在 C 中传入 `union sigval`；在 Rust 中传入原始的 32 位值。接收方从 `sigwaitinfo()`、`sigtimedwait()` 或带有 `SA_SIGINFO` 的处理程序在 `SI_QUEUE` 上读取 `si_value`。对于单个编号，发送顺序保持不变。在待处理的实时信号中，选择编号最小的。范围 `SIGRTMIN…SIGRTMAX` 包含从 25 到 32 的八个编号。

每个发送者在所有接收者中最多可以有 32 个待处理条目。每个接收者的队列也容纳 32 个条目。填满它会产生 `EAGAIN`。接收或重置信号会释放一个条目。普通的 `kill()` 和 `raise()` 会合并相同编号的重复。子进程启动时没有待处理信号，已传递到另一个进程队列的条目在发送者退出后保留。[客户机测试](src/bin/signal-wait-probe.rs) · [POSIX sigqueue](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigqueue.html)

`sigsuspend` 原子地替换掩码并等待信号传递。处理程序使用临时掩码和 `sigaction` 的规则运行。从处理程序返回时，内核恢复先前的掩码，调用以 `EINTR` 完成，即使在 `SA_RESTART` 下也是如此。`pause` 使用当前掩码等待。停止进程和具有忽略动作的信号会保持等待。Rust 调用在 `dcpu32_user::signal` 中，C 头文件是 `<signal.h>` 和 `<unistd.h>`。[客户机示例](src/bin/signal-wait-probe.rs)


支持 `raise`、`sigaction`、`sigprocmask` 和 `sigpending`。在 Rust 中它们位于 `dcpu32_user::signal` 中，C 接口还包括 `signal` 和信号集操作。`raise` 在返回前传递未阻塞的信号。同一信号的多个阻塞实例被合并。`sigprocmask` 在返回用户代码时传递未阻塞的信号。

处理程序接收信号编号。正常返回时，内核恢复被中断的寄存器和掩码。`fork` 继承模式和掩码，子进程的待处理信号列表初始为空。在 `execve` 和 `fexecve` 上，处理程序被重置，而忽略、掩码和待处理信号保持不变。`SIGKILL` 和 `SIGSTOP` 不能被阻塞或捕获。当前配置文件支持编号 1–21 以及最多八个嵌套处理程序。捕获硬件异常尚不可用。[客户机示例](src/bin/fork-probe.rs) · [传递策略](../kernel/src/scheduler/signal.rs) · [C 头文件](include/signal.h)

`kill(pid, sig)` 可从 Rust 和 C 使用。正 PID 选择进程，零选择调用者的组，小于 −1 的负 PID 选择编号为该值模的组，−1 选择所有用户进程。信号 0 检查存在性和权限。当有效 UID 为 0 或发送者的真实或有效 UID 与接收者的真实或保存 UID 匹配时，内核允许发送。POSIX 服务在 `setuid`、`seteuid` 和映像更改的确认中传递这些 UID。如果至少有一个目标可访问，组调用成功。

来自 `<signal.h>` 的 `killpg(pgid, sig)` 按照与 `kill(-pgid, sig)` 相同的规则向编号大于 1 的组发送信号。对于 1 及以下的编号，DCPU-32 返回 `EINVAL`。在 Rust 中使用 `dcpu32_user::signal::killpg`。[POSIX killpg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/killpg.html)

具有用户处理程序的未阻塞信号会将进程从 `waitpid`、管道的延迟读取或写入以及终端输入等待中唤醒。POSIX 服务在进程仍在等待时确认取消。处理程序之后，未传输任何数据的调用以 `EINTR` 完成，或在 `SA_RESTART` 下重试。如果部分数据已传输，调用返回其计数。当终端等待输入时，服务继续处理来自其他进程的请求。读取被取消时，规范行中已键入的部分被保留。[终端测试](src/bin/terminal-probe.rs) · [管道测试](src/bin/pipe-probe.rs)

`SIGSTOP` 以及 `SIGTSTP` 的默认动作会挂起进程，同时保留待处理的 IPC。进程可以阻塞、忽略或捕获 `SIGTSTP`。`SIGTSTP`、`SIGTTIN` 和 `SIGTTOU` 的默认动作是停止。在孤儿组中，默认动作会丢弃此类信号。即使信号被掩码或忽略，`SIGCONT` 也会恢复它。同一会话的成员可以发送 `SIGCONT`，无论 UID 如何。生成停止信号会清除待处理的 `SIGCONT`，生成 `SIGCONT` 会清除待处理的停止信号。带有 `WUNTRACED` 的 `waitpid` 报告停止，带有 `WCONTINUED` 的报告继续。每个状态只发出一次。在 C 中，它们由 `WIFSTOPPED`、`WSTOPSIG` 和 `WIFCONTINUED` 解析。在 Rust 中，停止状态的低字节为 `0x7f`，信号编号在高字节，继续状态等于 `0xffff`。`tcgetpgrp` 和 `tcsetpgrp` 适用于控制台描述符及其启动会话中的组。使用 `ISIG` 时，字符 `VINTR`（默认为 Ctrl+C）向整个前台组发送 `SIGINT`，包括没有待处理读取的进程。字符 `VSUSP`（默认为 Ctrl+Z）向同一组发送 `SIGTSTP`。零会禁用相应的控制字符。在发送信号之前，如果 `NOFLSH` 关闭，终端会丢弃累积的输入。按下 Ctrl+C 时，交互式 `sh` 清除当前命令并再次显示提示符。在 Unix 上，使用 `--console` 启动会将控制字节传递给客户机。对于真实 TTY，它使用 `stty` 并在正常退出或出错时恢复设置。交互式 shell 将前台组分配给整个管道，并在停止或终止后归还终端。已停止组的待处理读取在 `fg` 之后恢复。[Shell pipeline](../programs/README.zh-Hans.md#как-проследить-конвейер)

从控制台进行的后台读取会向该组发送 `SIGTTIN`，包括在非阻塞模式下。如果调用进程忽略或阻塞 `SIGTTIN`，或者其组是孤儿组，则读取返回 `EIO`。在 `SIGCONT` 之后，延迟读取会再次检查前台组，即使 UART 静默也是如此。

带标志 `TOSTOP` 的后台记录以及调用 `tcsetattr` 和 `tcsetpgrp` 会在终端被更改之前发送到组 `SIGTTOU`。忽略或阻塞 `SIGTTOU` 允许该操作。对于没有此例外的孤儿组，适用 `EIO`。默认情况下 `TOSTOP` 关闭。对于带有处理程序 `SA_RESTART` 的信号，如果内核尚未传输数据或更改终端，则会重复该操作。[客户机检查](src/bin/foreground-probe.rs)

当进程退出时，内核会检查该组是否已失去与同一会话中另一组的父进程的最后连接。如果此类组中仍有已停止的进程，则每个活动成员会先收到 `SIGHUP`，然后收到 `SIGCONT`。通过 PID 1 进行的系统收养保留了通过 `waitpid` 获取状态的能力，但不会为作业控制创建新连接。由 PID 1 自身启动的普通子进程保留此连接。`setpgid` 和 `setsid` 会更改当前成员关系，孤儿通知会在退出时生成。[POSIX 规则](https://pubs.opengroup.org/onlinepubs/9799919799/functions/_Exit.html)

`SIGCHLD` 会通知父进程子进程停止、继续和终止。默认情况下该通知被忽略，状态可通过 `waitpid` 获取。`SA_NOCLDSTOP` 会抑制停止和继续通知，同时保留状态。使用显式的 `SIG_IGN` 或 `SA_NOCLDWAIT` 时，已终止的子进程会立即被释放，没有状态或终止通知。当没有更多匹配的子进程时，等待中的 `waitpid` 返回 `ECHILD`。多个等待中的 `SIGCHLD` 会被合并。如果信号被阻塞，读取最后一个可用状态会清除待处理的通知。

<a id="календарное-время-utc"></a>

<a id="utc-calendar-time"></a>

## UTC 日历时间

在 C 中，包含 `<time.h>` 并调用 `gmtime_r(&seconds, &result)`，其中 `seconds` 是自 Unix 纪元以来的秒数，类型为 `time_t`。`gmtime` 使用一个缓冲区，该缓冲区会在下一次成功调用时被覆盖。结果包含零 UTC 偏移、`tm_isdst == 0` 以及静态字符串 `UTC`。如果年份无法放入 `tm_year`，这些函数返回 `NULL` 并将 `errno` 设置为 `EOVERFLOW`。

在 Rust 中，使用 `dcpu32_user::calendar::CivilTime::from_epoch(seconds)`。它返回从 1 到 12 的绝对年份和月份，适用于任何 `i64`。`date` 在应用所选时区的偏移后使用相同的计算。[实现](src/calendar.rs) · [客户机检查](src/bin/clock-probe.rs) · [POSIX gmtime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/gmtime.html)

<a id="локальное-календарное-время"></a>

<a id="local-calendar-time"></a>

## 本地日历时间

`localtime` 和 `localtime_r` 使用应用程序环境中的 `TZ`。`tzset()` 更新 `tzname[0]` 和 `tzname[1]`、标志 `daylight` 以及以 UTC 以西秒数表示的 `timezone`。两个转换函数也会更新这些变量。`tm_gmtoff` 以 UTC 以东秒数表示，`tm_zone` 指向所选季节的缩写。更改 `TZ` 后，获取新结果。`localtime` 和 `gmtime` 使用共享的静态 `struct tm`。

支持带 POSIX 规则的字符串，例如 `EST5EDT,M3.2.0,M11.1.0`，也支持内置名称 `UTC`、`GMT`、`Etc/UTC`、`:UTC`。`TZ` 为空、缺失或不支持的值表示 UTC。Libc 通过客户机命名空间从 `/usr/share/zoneinfo` 加载 `Europe/London` 等 IANA 时区。在 `os` 中运行 `make shell-image TZDATA_DIR=/path/to/zoneinfo` 可重建归档并更新数据库。构建默认使用主机上的 `/usr/share/zoneinfo`。`dcpu32_user::calendar::TimeZone` 模块使用显式传递的时区执行计算，包括客户机实用程序使用的转换规则。[POSIX localtime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/localtime.html) · [POSIX tzset](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tzset.html)

`mktime(&tm)` 执行反向转换。它规范化带符号的日历字段，并在成功时以与 `localtime` 相同的方式填充 `struct tm`。零 `tm_isdst` 选择标准偏移，正值选择夏令时偏移（如果已定义）。对于负的 `tm_isdst`，重复的小时按较早的时刻解决，跳过的小时按标准偏移解决。值 `-1` 可能表示 UTC 中一年中 1969 的最后一秒。溢出时，函数设置 `EOVERFLOW` 并保留 `tm_wday`，因此可以预先将此成员设置为 `-1` 以检查结果。[POSIX mktime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mktime.html)

<a id="локали-и-кодировки"></a>

<a id="locales-and-encodings"></a>

## 区域设置和编码

`localedef` 安装编译后的 `LC_MESSAGES` 记录，表达式为 `yesexpr` 和 `noexpr`。例如，来自文件 `responses` 的定义可以用命令 `localedef -i responses /tmp/example` 安装，然后在新进程中通过 `LOCPATH=/tmp LC_MESSAGES=example locale -k LC_MESSAGES` 读取。如果操作数中没有路径，则使用 `/usr/lib/locale/<имя>`。libc 首先在目录 `LOCPATH` 中搜索记录，然后在 `/usr/lib/locale` 中搜索。对于 C 和 POSIX，使用内置表达式。编译后的数据通过 POSIX 文件读取，包括通过 9P。[编译器](../programs/src/bin/localedef.rs) · [记录格式](src/locale_data.rs) · [客户机检查](../tests/localedef.py)

对于 `LC_NUMERIC`，源指定 `decimal_point`、`thousands_sep` 和 `grouping`。例如，`grouping 3;2` 以分隔符 `.` 输出 `12.34.56.789`。最后一个值 `-1` 停止分组。使用命令 `localedef -i numbers /tmp/example` 安装该节，并通过 `LOCPATH=/tmp LC_NUMERIC=example` 选择它。小数点当前占用一个 ASCII 字节。组分隔符可能占用多个字节，但表示一个字符。安装单独的类别会保留同一目录中其他类别的文件。

`LC_MONETARY` 设置货币符号和代码、单独的货币分隔符、分组、精度、符号及其位置。用命令 `localedef -i money /tmp/example` 安装该节，然后通过 `LOCPATH=/tmp LC_MONETARY=example` 选择它。`locale -k LC_MONETARY`、`localeconv`、`strfmon` 和 `strfmon_l` 使用此记录。可以为国内和国际格式设置不同的规则。`LC_NUMERIC` 独立控制普通数字的格式。

`LC_TIME` 设置日期和时间模板、日和月名称以及 AM 和 PM 标记。用命令 `localedef -i calendar /tmp/example` 安装该节，然后运行 `LOCPATH=/tmp LC_TIME=example date '+%c'`。`strftime`、`wcsftime`、`strptime` 和 `nl_langinfo` 使用相同的数据。缺失字段使用 C 值。如果缺少单独的形式 `alt_mon` 和 `ab_alt_mon`，则使用 `mon` 和 `abmon` 中的名称。键 `alt_digits` 为从零开始的整数值指定最多 100 个标记。修饰符 `%O` 使用这些标记，`nl_langinfo(ALT_DIGITS)` 返回完整列表。键 `era`、`era_d_fmt`、`era_t_fmt` 和 `era_d_t_fmt` 为修饰符 `%E` 设置日历纪元及其格式。纪元由完整日期选择，因此转换可能落在一年中间。`nl_langinfo` 提供纪元的描述和模板。编译器以 Unicode 存储日历字符串，并验证它们能否用通过 `-f` 选择的内置编码表示。字节日历 API `date` 和 `locale` 使用此编码，`wcsftime` 返回宽字符。

在 `<locale.h>` 中，`setlocale`、`localeconv`、`newlocale`、`duplocale`、`freelocale`、`uselocale` 和 `getlocalename_l` 可用。内置名称 `"C"` 和 `"POSIX"` 表示规范名称为 `"C"` 的单个区域设置。空名称按 `LC_ALL`、类别变量和 `LANG` 的顺序选择区域设置。不支持的选择名称会导致错误。在 C 区域设置中，`localeconv` 报告小数点和空分组。在 `ru_RU.UTF-8` 中，类别 `LC_NUMERIC` 设置三位数字组之间的逗号和不间断空格。小数分隔符用于 `printf`、`scanf` 和 `strtod` 及其宽字符变体。`printf` 中的标志 `'` 启用分组。`strftime_l` 接受显式区域设置的句柄。[C header](include/locale.h) · [POSIX locale.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/locale.h.html)

`getlocalename_l(category, LC_GLOBAL_LOCALE)` 返回调用线程中的名称快照。该字符串在此线程再次查询全局区域设置或退出之前有效。 [POSIX](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getlocalename_l.html)

`uselocale(locale)` 更改调用线程的选择并返回其先前的句柄。`uselocale(NULL)` 查询当前选择。新的 pthread 以 `LC_GLOBAL_LOCALE` 开始。`fork()` 之后的子进程接收调用线程的选择。[客户机检查](tests/pthread-keys.c)

`setlocale(LC_CTYPE, "C.UTF-8")` 为多字节转换启用 UTF-8。该选择也可在显式的 `locale_t` 对象中使用。在混合区域设置中，`setlocale(LC_ALL, NULL)` 返回的字符串包含每个类别的选择，并且可以传回给 `setlocale()`。对于其余类别，内置的 `C.UTF-8` 使用 C 区域设置数据。

`LC_CTYPE=C.ASCII` 启用严格的七位编码。`nl_langinfo(CODESET)` 返回 `ASCII`。字节 `0x80` 和 ASCII 之外的宽字符在通过 `mbrtowc` 和 `wcrtomb` 转换时产生 `EILSEQ`。带有 `<code_set_name> US-ASCII` 的宽度记录使用相同的规则。

类别 `LC_CTYPE` 还接受 `ru_RU.CP1251`、`ru_RU.KOI8-R`、`ru_RU.CP866` 和 `ru_RU.ISO-8859-5`。这些名称选择单字节转换、字符类和大小写。例如，在 `ru_RU.CP1251` 中，字节 `0xA8` 被转换为 `Ё`，而 `tolower` 对 `ё` 返回 `0xB8`。在环境中使用 `LC_CTYPE=ru_RU.CP1251` 或 `newlocale(LC_CTYPE_MASK, "ru_RU.CP1251", NULL)`。`LC_NUMERIC` 也接受这四种名称，并使用逗号和以所选代码页编码的不间断空格。`LC_COLLATE` 也接受这些名称，按所选代码页解码后使用俄语排序规则。`LC_TIME` 也接受这些名称，并使用所选代码页编码日期和时间的字节字符串。 `LC_MONETARY` 使用 `руб.` 作为本地货币符号，国际格式保留 `RUB`。`LC_MESSAGES` 识别俄语的肯定和否定回答。可以通过 `LC_ALL` 同时选择全部六个类别。[编码](src/encoding.rs) · [客户机检查](tests/uchar.c)

`nl_langinfo(CODESET)` 从调用线程的 `LC_CTYPE` 获取编码。`nl_langinfo_l()` 使用传入的对象。C 的结果是 `ISO-8859-1`，对于 `C.UTF-8` 是 `UTF-8`。`RADIXCHAR` 返回小数点，`D_T_FMT` 返回日期和时间格式。未知选择器和缺失的可选数据会产生空字符串。[C 头文件](include/langinfo.h) · [POSIX nl_langinfo](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nl_langinfo.html)

由 `localedef` 从节 `LC_CTYPE` 编译的类用于 `isalpha`、`iswalpha` 以及其他标准分类器，包括带显式区域设置的变体。字节函数首先将字节转换为所选编码的字符。`iswctype` 使用相同的数据。编译记录中的规则 `toupper` 和 `tolower` 也应用于宽字符大小写转换以及 `strcasecmp` 和 `wcscasecmp`。没有大小写表的旧类记录使用其编码的内置规则。`charclass` 中的命名类在 `wctype` 和 `wctype_l` 中可用。`iswctype` 检查 Unicode 标量值，而 `regcomp` 使用所选的 `LC_CTYPE` 来匹配字符类。[记录格式](src/locale_data/classes.rs)

`wcwidth` 和 `wcswidth` 使用当前 `LC_CTYPE` 的列宽表。从 `WIDTH` 或 `WIDTH_DEFAULT` 编译的记录可以通过 `LOCPATH=/tmp LC_CTYPE=example` 或将其名称传递给 `newlocale` 来选择。空字符占用零列，控制字符和其他不可打印字符会产生 `-1`。[记录格式](src/locale_data/width.rs) · [客户机检查](../tests/localedef.py)

`iconv_open("UTF-8", "ISO-8859-1")` 打开从 POSIX 区域设置编码到 UTF-8 的转换。支持 UTF-8、UTF-16LE、UTF-16BE、ISO-8859-1、ASCII、Windows-1251、KOI8-R、CP866、ISO-8859-5、Windows-1252 和 ISO-8859-15 的所有组合。Windows-1251 中的字节 `0x98` 未定义，在普通转换期间产生 `EILSEQ`。对于 UTF-16，字节顺序由编码名称设置，U+FEFF 作为普通字符传递。使用 `E2BIG` 或 `EINVAL` 时，函数将输入游标保留在第一个未处理的字符处。应用程序可以提供下一个输出缓冲区或完成不完整的输入序列。使用空输入指针调用会重置转换器而不产生输出。空字符作为普通字符转换。

如果输出编码不包含某个字符，默认输出 `?`。后缀 `//TRANSLIT` 将常见拉丁字母和符号替换为近似 ASCII 表示，例如用 `EUR` 替换 `€`。后缀 `//NON_IDENTICAL_DISCARD` 和 `//IGNORE` 跳过无法表示的字符，`//IGNORE` 还会在下一个有效字符之前跳过无效字节。成功调用返回没有精确表示的输入字符数。句柄通过调用 `iconv_close()` 释放。[C 头文件](include/iconv.h) · [实现](src/ffi/iconv.rs) · [POSIX iconv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/iconv.html)

`<ctype.h>` 在 C 区域设置中提供字符类和大小写转换。`isspace` 包含垂直制表符，`isblank` 识别空格和水平制表符。分类函数接受 `unsigned char` 或 `EOF`。`*_l` 变体接受显式区域设置。这些相同的句柄可以传递给 `strcoll_l`、`strxfrm_l`、`strcasecmp_l`、`strncasecmp_l` 和 `strerror_l`。[C 头文件](include/ctype.h) · [POSIX ctype.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/ctype.h.html)

`<wctype.h>` 提供宽字符类 `isw*`、转换 `towlower` 和 `towupper`，以及带显式区域设置的变体。`wctype("alpha")` 和 `wctrans("toupper")` 返回 `iswctype` 和 `towctrans` 的句柄。未知名称会产生空句柄。在 C 区域设置中，宽字符函数应用 ASCII 规则。在 `C.UTF-8` 中，`LC_CTYPE` 使用 Unicode 字符类和简单大小写转换 17.0.0。`iswdigit` 和 `iswxdigit` 保留 ASCII 集，`WEOF` 在大小写转换期间保留。[C 头文件](include/wctype.h) · [POSIX wctype.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/wctype.h.html)

表包含在 libc 中。要重现，请解包 UCD 归档 17.0.0 并从项目根目录运行 `python3 scripts/generate-unicode-ctype.py /путь/к/ucd > os/user/src/encoding/case/unicode17.rs`。[Unicode 归档 17.0.0](https://www.unicode.org/Public/17.0.0/ucd/UCD.zip) · [Unicode 表生成器](../../scripts/generate-unicode-ctype.py) · [Unicode 数据许可证](src/encoding/case/UNICODE-LICENSE.txt)

`<wchar.h>` 提供字节与 `wchar_t` 之间的转换，包括 `mbrtowc`、`wcrtomb` 以及带可恢复位置的字符串变体。C 区域设置将 256 字节值映射到同名宽代码。在 `C.UTF-8` 中，这些函数每个字符使用一到四个字节。`MB_CUR_MAX` 反映所选的区域设置。不完整的输入字符存储在四字节的 `mbstate_t` 中。UTF-8 之外的字节组合会产生 `EILSEQ`。[C 头文件](include/wchar.h) · [POSIX 字符编码](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap06.html#tag_06_02)

通过 `<uchar.h>`，函数 `mbrtoc16` 和 `mbrtoc32` 将所选区域设置的字节转换为 UTF-16 和 UTF-32 代码单元。在 `C.UTF-8` 中，下一次调用 `mbrtoc16` 会以结果 `(size_t)-3` 发出存储的低代理项。在相反方向上，`c16rtomb` 将高代理项存储在 `mbstate_t` 中并返回 0。完整的代理项对在 `C.UTF-8` 中产生四个字节，在 C 中产生错误 `EILSEQ`。[客户机测试](tests/uchar.c)

对于宽字符串，复制与拼接、比较与搜索、带延续指针的 `wcstok`、`wcsdup` 以及 `wmem*` 操作均可用。缓冲区大小和限制以 `wchar_t` 元素为单位指定。在 C locale 中，`wcscoll` 比较宽代码值，`wcwidth` 对可打印字符返回一列。在 `C.UTF-8` 中，`wcwidth` 考虑组合字符和全角字符，`wcswidth` 对各个码点的宽度求和。客户机 `strings-probe` 检查包括在保护页边界处的操作。[POSIX.1-2024 wchar.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/wchar.h.html)

`fwide` 确定流的定向。对于普通的新流，它由第一个字节或宽 I/O 或对 `fwide` 的显式调用设定。宽流在定向时刻记住编码 `LC_CTYPE`。成功的 `freopen` 重置定向，而 `open_memstream` 立即创建字节流。`fgetwc`、`fgetws`、`fputwc`、`fputws` 和 `ungetwc` 使用共享缓冲和字节位置 `FILE`。在 UTF-8 中，`ungetwc` 将字符的所有字节作为一次操作返回，文件末尾处不完整的输入字符产生 `EILSEQ`。`fwprintf` 以流编码输出宽字符，`fwscanf` 通过同一解码器读取宽字符。[实现](src/ffi/stdio/wide.rs) · [客户机测试](tests/uchar.c)

`open_wmemstream` 打开一个写入增长数组 `wchar_t` 的宽写流。位置和大小以元素为单位度量。`fflush` 和 `fclose` 发布数组地址以及长度与位置中的较小者，并在数据末尾存储一个终止空元素。越过末尾定位不会扩展缓冲区，直到下一次写入，该写入用零填充间隙。`SEEK_END` 从完整长度计数，在成功的 `fclose` 之后，调用者通过 `free` 释放数组。[实现](src/ffi/stdio/memstream.rs) · [POSIX open_wmemstream](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open_memstream.html)

`wprintf`、`fwprintf`、`swprintf` 及其带 `va_list` 的变体使用带字节 `printf` 的公共格式解析器。宽字符族以 `wchar_t` 度量字段宽度、字符串精度、容量和结果。在 `C.UTF-8` 中，宽字符 `%s` 解码多字节参数，而字节 `%lc` 和 `%ls` 将宽参数编码为 UTF-8。字节 `%ls` 的精度限制字节数并保持多字节字符完整。参数转换使用当前 `LC_CTYPE`，写入宽流使用该流的编码。无效输入序列产生 `EILSEQ`。如果 `swprintf` 无法容纳结果及终止空字符，它返回负值并设置 `EOVERFLOW`。[实现](src/printf.rs) · [客户机测试](tests/uchar.c) · [POSIX fwprintf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fwprintf.html)

在 `C.UTF-8` 中，字节 `scanf` 和 `sscanf` 将 `%lc`、`%ls` 和 `%l[…]` 解码为 `wchar_t`。这些字段的宽度按字符计数，字节 `%n` 报告读取的字节数。宽字符系列 `wscanf` 在当前 `LC_CTYPE` 中不使用 `l` 编码 `%c`、`%s` 和 `%[…]` 的结果，并在 `%n` 中统计源宽字符。`m` 修饰符为转换结果分配内存。使用 `EAGAIN` 时，字节流为下一次读取保留不完整的字符前缀。[实现](src/scanf.rs) · [客户机测试](tests/uchar.c) · [POSIX fscanf](https://man7.org/linux/man-pages/man3/fscanf.3p.html) · [POSIX fwscanf](https://man7.org/linux/man-pages/man3/fwscanf.3p.html)

<a id="переводы-gettext"></a>

<a id="gettext-translations"></a>

### gettext 翻译

`<libintl.h>` 提供 `gettext()`、`ngettext()`、带域和类别的变体，以及针对显式传递的区域设置的 `_l` 形式。例如，`bindtextdomain("app", "/usr/share/locale")` 和 `setlocale(LC_MESSAGES, "fr")` 允许通过 `dgettext("app", "hello")` 读取 `/usr/share/locale/fr/LC_MESSAGES/app.mo`。

客户机 libc 以两种字节序读取 GNU MO 修订版 0。对于复数，它从目录头计算 `Plural-Forms` 规则。`bind_textdomain_codeset()` 通过现有转换器选择所输出翻译的编码。当消息不可用时，函数返回原始字符串并保留 `errno`。翻译目录名称通过 `LC_MESSAGES` 选择。[MO 解析](src/message_catalog/mo.rs) · [libc 适配器](src/ffi/gettext.rs) · [客户机检查](../tests/libintl.py)

<a id="сортировка-текста"></a>

<a id="text-sorting"></a>

## 文本排序

在客户机 C 程序中，调用 `setlocale(LC_COLLATE, "ru_RU.UTF-8")`。之后，`strcoll("ёж", "ж")` 返回负数。`strxfrm` 为 `strcmp` 生成具有相同顺序的键，而 `wcscoll` 和 `wcsxfrm` 使用 32 位 `wchar_t`。`_l` 变体接受来自 `newlocale` 的文件描述符。在 C/POSIX 中，按字节或按 `wchar_t` 值的比较得以保留。

`localedef -i order.src -f UTF-8 /tmp/example` 为 `sort`、`strcoll`、`strxfrm`、`wcscoll` 和 `wcsxfrm` 编译 `LC_COLLATE`。通过 `LOCPATH=/tmp LC_COLLATE=example` 选择记录或在 `newlocale` 中传递名称。`order_start` 和 `order_end` 内的字符串定义字符的相对顺序。权重可以通过字符引用或 `collating-symbol` 指定。对于每个级别，支持 `forward`、`backward` 和 `position`。`IGNORE` 在给定级别排除某个字符，字符串 `UNDEFINED` 中的权重 `...` 按编码值对其余字符排序。该格式最多支持八个级别。

`collating-element <ch> from "<c><h>"` 声明定义一个复合元素，可在表中为其分配权重。当多个元素匹配时，选择最长的。反向级别保留元素边界。具有单个字符的旧记录按先前格式读取。具有复合元素的记录还包含序列索引。

权重可以写为带引号的序列。`<U00DF> "<s><s>"` 规则将字符 ß 映射为两个权重 `s`。反向级别保留元素内权重的顺序。使用 `position` 时，序列作为一组进行比较，因此一个复合权重和两个单独权重可以产生不同的键。

`...` 字符串按编码顺序在相邻边界之间插入字符。在表的开头和结尾，边界为 NUL 和最大编码值。默认权重区分范围内的每个字符。在任何级别，都可以指定公共权重、`IGNORE` 或针对单个顺序的 `...`。权重可以引用由范围定义的字符。范围存储为区间，因此即使是宽 UTF-8 范围也只占用一条记录。

在 C API 中，`fnmatch` 和 `glob` 对括号表达式 `[[.ch.]]` 和 `[[=a=]]` 使用既定的 `LC_COLLATE`。第一个匹配已声明的复合元素，第二个包含具有相同主权重的元素。例如，如果 `a` 和 `ä` 共享一个主权重，`[[=a=]]` 接受两者。`glob` 按选定的区域设置对找到的路径排序。[记录格式](src/locale_data/collation.rs) · [模式匹配和检查](src/pattern/collating.rs)

已安装的 locale `LC_COLLATE` 也被 `regcomp()` 以及客户机 `grep` 在 BRE 和 ERE 模式下使用。例如，如果该序列被声明为排序元素，则 `grep -x '[[.ch.]]' words` 选择字符串 `ch`。`regexec()` 返回字节偏移，包括跨越复合元素的组的边界。在 UTF-8 locale 中，点、字面量和括号表达式消耗整个字符，因此 `^ä{2}$` 匹配字符串 `ää`。像 `[[:alpha:]]` 这样的类使用 `LC_CTYPE`。在 BRE 和 ERE 中，标志 `REG_ICASE` 和选项 `grep -i` 应用来自 `LC_CTYPE` 的逐字符大小写匹配，包括在括号和反向引用中。

以下 `order.src` 将 `b` 置于 `a` 之前，然后按编码对其余字符排序。

```text
LC_COLLATE
order_start
<b>
<a>
UNDEFINED ...
order_end
END LC_COLLATE
```

从 Rust 中，使用 `dcpu32_collation::Russian`。该模块使用应用程序分配器，并包含共享的 ICU4X 表以及俄语表。客户机 C 归档将此模块链接到 ABI 适配器，`sort` 从进程环境获取 locale。[比较模块](../collation/src/lib.rs) · [libc 适配器](examples/libc/collation.rs) · [客户机检查](tests/collation.c) · [Unicode 数据许可证](../collation/UNICODE-LICENSE.txt)

<a id="форматирование-календарного-времени"></a>

<a id="calendar-time-formatting"></a>

## 日历时间格式化

`ru_RU.UTF-8` 提供俄语星期和月份名称、日期格式 `%d.%m.%Y` 和 24 小时制时间。`%B` 输出日期的格式（“января”），而 `%OB` 输出独立格式（“январь”）。相同数据可通过 `nl_langinfo` 获得，并在 `strptime` 和 `getdate` 中解析日期时使用。该配置文件定义日历和数字数据，并使用 UTF‑8 编码。货币数据通过 `LC_MONETARY` 单独定义。[LC_TIME 表](src/calendar/locale.rs) · [Unicode CLDR 48](https://github.com/unicode-org/cldr/blob/release-48/common/main/ru.xml)

C 函数 `strftime()` 使用所选类别 `LC_TIME` 和带工具 `date` 的公共格式化器。它支持日历字段、ISO 周、时区和带宽度的年份格式。`%z` 和 `%Z` 从 `struct tm` 读取时区偏移和缩写，`%s` 在当前时区中将秒计算为 `mktime()`。成功时，结果以 NUL 终止；返回的长度不包括该字节。如果整个结果连同 NUL 无法容纳，函数返回 0 并设置 `ERANGE`。对于空结果，它也返回 0，写入 NUL 并保留 `errno`。[实现](src/calendar/format.rs) · [POSIX strftime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strftime.html)

来自 `<wchar.h>` 的 `wcsftime` 将相同的日历说明符应用于宽字符模板，并将其普通字符保留为 `wchar_t` 值。容量和结果以元素为单位测量，终止空元素不计入结果。[POSIX wcsftime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wcsftime.html)

`strptime(input, format, &tm)` 在 POSIX locale 中解析字符串的开头，并返回指向第一个未读字节的指针。不匹配时，函数返回 `NULL` 并保留 `tm`。它识别完整和缩写的月份和星期名称，支持年份宽度，并在给定完整日期时计算缺失的星期和一年中的日。在 `mktime()` 之前，如果字符串不包含时区且需要自动选择，则设置 `tm_isdst = -1`。`%z` 将数字偏移存储在 `tm_gmtoff` 中，`%Z` 识别当前 `TZ` 的缩写，`%s` 以 UTC 填充日历字段。周数说明符验证该数字。要计算完整日期，请传入月份和日或一年中的序数日。[实现](src/calendar/parse.rs) · [POSIX strptime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strptime.html)

`getdate(input)` 在来自 `DATEMSK` 的文本文件中搜索第一个匹配行。该文件通过普通客户机文件服务打开，包括 9P。名称和字面量以不区分大小写的方式匹配，并跳过额外空白。对于不完整的模板，日期和时间相对于客户机当前时钟计算。结果可通过指向静态 `struct tm` 的指针获得，出错时函数返回 `NULL` 并将 `getdate_err` 设置为 1 到 8 中的值。[POSIX getdate](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getdate.html)

`asctime(&tm)` 和 `ctime(&seconds)` 在带有终止 NUL 的常见 26 字节缓冲区中返回形式为 `Sun Mar 10 03:00:00 2024\n` 的字符串。`ctime` 首先将时间戳转换为本地时间，随后对这两个函数中任一函数的成功调用会覆盖该字符串。对于 `asctime`，支持规范化的日历字段和年份 1000–9999。`asctime_r(&tm, buf)` 和 `ctime_r(&seconds, buf)` 变体将字符串写入调用方提供的至少 26 字节的缓冲区并返回 `buf`。如果结果超出支持范围，函数返回 `NULL` 并带有 `EOVERFLOW`，并保留缓冲区内容。[POSIX asctime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/asctime.html) · [POSIX ctime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ctime.html)

<a id="получение-календарной-метки"></a>

<a id="obtaining-a-calendar-timestamp"></a>

## 获取日历时间戳

在 C 中，函数 `time()` 和 `difftime()` 声明于 `<time.h>`。`time(NULL)` 根据客户机时钟返回自 Unix 纪元以来的整数秒数。如果传入 `time_t` 的地址，函数还将返回值存储在那里。在 Rust 中，使用 `dcpu32_user::time::time()`，它返回 `Result<i64, u32>`。`difftime(end, start)` 先减去完整时间戳，然后将结果舍入到 `double`。因此，即使相邻时间戳在 `double` 中各自不再可区分，一秒的差异也会保留。板级时钟存储非负时间，先前记录的负时间戳可以传递给日历函数和 `difftime`。[POSIX time](https://pubs.opengroup.org/onlinepubs/9799919799/functions/time.html) · [POSIX difftime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/difftime.html)

`timespec_get(&ts, TIME_UTC)` 根据与 `clock_gettime(CLOCK_REALTIME, &ts)` 相同的时钟写入秒和纳秒并返回 `TIME_UTC`。对于不支持的时钟，它返回 0 并保留 `ts` 的内容。[POSIX timespec_get](https://pubs.opengroup.org/onlinepubs/9799919799/functions/timespec_get.html)

<a id="часы-posix-и-ожидание"></a>

<a id="posix-clocks-and-waiting"></a>

## POSIX 时钟与等待

在 Rust 中，使用 `dcpu32_user::time`；在 C 中，包含 `<time.h>`。`clock_gettime` 支持 `CLOCK_MONOTONIC`（自板级计数器启动以来的时间）和 `CLOCK_REALTIME`（自 Unix 纪元以来的时间）。对于两者，`clock_getres` 返回 1 µs。`nanosleep` 等待指定时长。`clock_nanosleep` 接受时长，或者在使用 `TIMER_ABSTIME` 时，接受根据所选时钟的瞬时。当截止时间已过，调用立即返回。等待请求向上舍入到整微秒。

```rust
use dcpu32_user::time::{nanosleep, Timespec};

nanosleep(Timespec::new(0, 10_000_000), None)?;
```

被拦截的信号会以`EINTR`终止等待，即使使用了`SA_RESTART`也是如此。相对调用在传入指针或`Some(&mut remaining)`时写入剩余部分。绝对调用保持此参数不变。在C中，`nanosleep`出错时返回`-1`并设置`errno`。`clock_nanosleep`直接返回错误码。

`sleep(seconds)` 从 `<unistd.h>` 等待整数秒，依据单调时钟。当截止时间到期时，它返回 0。在截获信号时，它返回向上取整到秒的剩余时间。该调用保留已建立的截止时间 `alarm()`。在 Rust 中，使用 `dcpu32_user::time::sleep`。[POSIX sleep](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sleep.html)

有效 UID 为 0 的进程可以调用 `clock_settime(CLOCK_REALTIME, …)`。内核将新值向下舍入到整微秒，并将其应用于已挂起的绝对日历截止时间。相对等待的时长和 `CLOCK_MONOTONIC` 得以保留。该更改在客户机终止前一直有效。

仿真器在 `--console` 模式、VT510 和交互式 HGC 中根据主机时间推进定时器。在这些模式下，初始日历时间戳取自主机时钟。为了可重现运行，可以设置以自 Unix 纪元以来的微秒为单位的 `--rtc-us` 并馈入 `tick` 事件。在没有显式参数的确定性模式下，初始时间戳为零。`make -C os check` 运行客户机示例。[Rust 测试](src/bin/clock-probe.rs) · [C 头文件](include/time.h)

<a id="таймеры-процесса"></a>

<a id="process-timers"></a>

### 进程定时器

`timer_create()`、`timer_settime()`、`timer_gettime()`、`timer_getoverrun()` 和 `timer_delete()` 可从 C 和 Rust 使用。定时器使用 `CLOCK_MONOTONIC` 或 `CLOCK_REALTIME`。`timer_settime()` 接受初始截止时间和重复间隔，初始截止时间为零会停止定时器。绝对定时器 `CLOCK_REALTIME` 对日历时钟调整作出反应。相对截止时间根据单调时钟计数。

`SIGEV_NONE` 禁用通知。`SIGEV_SIGNAL` 将带有指定 `si_value` 的 `SI_TIMER` 递送给处理程序或等待中的调用。定时器记录与 `sigqueue()` 分开保留。当通知待递送时，后续触发会递增 `timer_getoverrun()` 计数器并保留周期相位。默认情况下，`SIGALRM` 以等于定时器 ID 的值触发。

一个进程最多可创建 32 个定时器；共享池容纳 64 个。`fork()` 启动不带定时器的子进程，成功的 `exec()` 删除前一映像的定时器。`SIGEV_THREAD` 每个进程使用一个调度线程。该线程在微内核中等待任一定时器到期，并用保存的 `sigev_notify_attributes` 和 `sigev_value` 启动分离的回调线程。投递前累积的到期事件合并并计入超限次数。删除最后一个线程通知定时器后，调度线程退出。[回调客户机检查](tests/pthread-timer-thread.c)[客户机时钟检查](src/bin/clock-probe.rs) · [POSIX timer_create](https://pubs.opengroup.org/onlinepubs/9799919799/functions/timer_create.html)

<a id="процессорное-время"></a>

<a id="processor-time"></a>

### 处理器时间

`sysconf(_SC_CPUTIME)`、宏`_POSIX_CPUTIME`和`getconf _POSIX_CPUTIME`报告进程 CPU 时钟的`202405`版本。执行计数器为只读。对有效 CPU 时钟调用`clock_settime`返回`EPERM`，而`clock_nanosleep`返回`ENOTSUP`。[SDK 参数](src/config.rs) · [POSIX clock_nanosleep](https://man7.org/linux/man-pages/man3/clock_nanosleep.3p.html)

`clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &time)`读取当前进程的总 CPU 时间。`clock_getcpuclockid(pid, &id)`返回指定进程的时钟，PID0选择调用者。这些时钟的分辨率为一微秒。内核根据槽位生成号验证 PID，并允许超级用户或有效 UID 与目标进程的真实或有效 UID 匹配的进程读取。已终止进程的时钟在其状态被获取之前可用。获取状态后，按 PID 请求返回`ESRCH`，读取原时钟 ID 得到`EINVAL`。C 函数`clock_getcpuclockid`直接返回错误号。[客户机测试](src/bin/clock-probe.rs) · [POSIX clock_getcpuclockid](https://man7.org/linux/man-pages/man3/clock_getcpuclockid.3p.html)

`timer_create`接受`CLOCK_PROCESS_CPUTIME_ID`以及来自`clock_getcpuclockid`的自身时钟 ID。相对、绝对和周期性 CPU 定时器在执行边界计入时间后检查。睡眠不会推进其截止时间，代表进程进行的内核和文件服务工作也会被计入。对于另一进程的可用时钟，创建定时器返回`ENOTSUP`。[内核定时器](../kernel/src/scheduler/timers.rs) · [POSIX timer_create](https://man7.org/linux/man-pages/man3/timer_create.3p.html)

在 C 中，包含`<sys/times.h>`并调用`times(&usage)`，其中`usage`的类型为`struct tms`。在 Rust 中，`dcpu32_user::time::times()`返回自板卡启动以来的时间和四个 CPU 计数器组成的对。`sysconf(_SC_CLK_TCK)`报告每秒100个 tick 的频率。当32位有符号`clock_t`溢出时，调用返回`EOVERFLOW`。[C 头文件](include/sys/times.h) · [POSIX times](https://pubs.opengroup.org/onlinepubs/9799919799/functions/times.html)

`getrusage(RUSAGE_SELF, &usage)` 从 `<sys/resource.h>` 返回进程的用户时间和系统时间（以微秒为单位），通过 `ru_utime` 和 `ru_stime`。`RUSAGE_CHILDREN` 在获取子进程状态后包含子进程的时间，以及子进程所计入的后代时间。`waitid(..., WNOWAIT)` 保留状态以供后续检索。来自 `<time.h>` 的调用 `clock()` 返回其自身计数器的总和，频率为 `CLOCKS_PER_SEC = 1000000`。当有符号 `clock_t` 溢出时，它返回 `-1` 和 `EOVERFLOW`。两个接口均可在 `dcpu32_user::time` 中使用。[客户机测试](src/bin/clock-probe.rs) · [POSIX getrusage](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getrusage.html) · [POSIX clock](https://pubs.opengroup.org/onlinepubs/9799919799/functions/clock.html)

内核在任务切换边界测量时间。进程的系统时间包括内核处理其调用，以及 POSIX 服务和 9P 服务器在执行其同步请求时的工作。睡眠和等待输入不消耗处理器时间。在`fork`之后，子进程以清零的计数器启动，而`exec`保留它们。已终止子进程的时间以及子进程已收集的后代时间，在父进程通过`waitpid`或`waitid`（不带`WNOWAIT`）接收终止状态时计入父进程。[内核记账](../kernel/src/scheduler/accounting.rs) · [客户机测试](src/bin/clock-probe.rs)

<a id="замена-программы"></a>

<a id="program-replacement"></a>

## 程序替换

`execve(path, argv, envp)` 替换当前进程映像并保留 PID。在 Rust 中，路径以字节切片形式给出，参数和环境以字节字符串切片形式给出。在 C 中，每个字符串和指针数组均以零终止。成功时，新程序在寄存器 A 中接收 `StartBlock`，并带有 `argv` 和 `envp`。出错时，执行在旧程序中继续，使用先前的描述符。[DCPU-32 ABI](../../docs/abi.zh-Hans.md) · [调用示例](src/bin/exec-probe.rs) · [入口点示例](src/bin/exec-target.rs)

POSIX 服务接受静态 DCPU32-ELF1 映像，包括来自 9P 卷的文件。不超过 512 KiB 的文件使用服务的启动缓冲区。对于更大的文件，服务定位 ELF 元数据和可加载的文件范围。如果能减少暂存页数，服务会将这些范围紧凑地放入临时映像，同时保留原始段字节和对齐要求。如果映像超过启动缓冲区的容量，服务使用临时私有匿名映射。微内核验证映射并将可加载段复制到新页中。暂存的文件和新进程的段、栈及页表必须同时容纳在可用内存中。如果准备失败，服务释放临时映射，原进程可以继续执行。启动需要有效标识符具有执行权限。对于 UID 0，至少一个执行位即可（掩码 `0111`）。5128 字节中 `ARG_MAX` 的总限制包括零终止字符串以及两个由 32 位指针组成的向量（带终止空指针）。空字符串占用五个字节。IPC 格式传递计数器和字符串。使用 `fexecve` 时，大于一页的缓冲区通过向量 IPC 传递。

<a id="поиск-программы-и-запуск-сценария"></a>

<a id="program-lookup-and-script-launch"></a>

### 程序查找和脚本启动

在 C 中，`execv`、`execvp`、`execl`、`execlp`和`execle`可用。不带`envp`的变体从`environ`获取环境，[标准启动归档](#запуск-c-программы)在调用`main`之前初始化该环境。在列表`execl`、`execlp`和`execle`中，用`(char *)0`指针终止参数。对于`execle`，在其后传递指向环境向量的指针。

变体`execvp`和`execlp`沿`PATH`搜索不带斜杠的名称。空组件表示当前目录，如果该变量不存在，则使用`/bin:/usr/bin`。如果找到的可执行文件格式未知，这些变体加载`/bin/sh`，并在`argv[0]`之后附带文件路径和参数。对于脚本，将`sh`添加到根卷的`/bin`。不支持或损坏的 ELF 返回`EINVAL`，超过映像大小限制返回`ENOMEM`。调用`execve`和`posix_spawnp`保留其自身的加载规则。

```rust
use dcpu32_user::execvp;

execvp(b"check", Some(b"/scripts:/bin"), &[b"check", b"input.txt"], &[])?;
```

在 Rust 中，搜索路径和环境被显式传递。成功时控制权转移到新程序。`make -C os check`使用两个文件服务启动[客户机示例](src/bin/exec-search-probe.rs)。[C 头文件](include/unistd.h) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/exec.html)

<a id="запуск-дочернего-процесса"></a>

<a id="launching-a-child-process"></a>

### 启动子进程

`system(command)`使用当前 C 环境启动客户机`/bin/sh -c --`，并以`waitpid`格式返回状态。等待期间，进程忽略`SIGINT`和`SIGQUIT`，调用线程阻塞`SIGCHLD`。shell 收到原始掩码，对于`SIGINT`和`SIGQUIT`，它继承忽略或使用默认处理。等待后，库恢复调用者的状态。`system(NULL)`通过运行命令`exit 0`检查客户机 shell 是否可用。[实现](src/ffi/command.rs) · [POSIX system](https://man7.org/linux/man-pages/man3/system.3p.html)

在延迟取消的情况下，`system()`中断等待，向其 shell 发送`SIGKILL`，并在信号成功送达时收集其状态。库在运行清理处理程序之前恢复线程掩码。`SIGINT`和`SIGQUIT`的原始处置由同时进行的`system()`调用中的最后一个恢复。[客户机检查](tests/pthread-cancel-system.c)

`dcpu32_user::spawn`和[`<spawn.h>`](include/spawn.h)提供`posix_spawn`和`posix_spawnp`。库通过`fork`创建进程，应用属性和文件操作，然后通过 POSIX 服务调用`execve`。在 9P 配置文件中，服务通过 9P2000.L 服务器读取程序。

```rust
use dcpu32_user::{spawn::{posix_spawnp, FileActions}, waitpid, O_CREAT, O_TRUNC, O_WRONLY};

let mut actions = FileActions::new();
actions.add_chdir(b"/tmp")?;
actions.add_open(1, b"output.txt", O_WRONLY | O_CREAT | O_TRUNC, 0o644)?;
let child = posix_spawnp(b"cat", Some(b"/bin"), Some(&actions), None,
                         &[b"cat", b"/input.txt"], &[])?;
let (_, status) = waitpid(child, 0)?;
```

它们按添加顺序在 32 操作之前运行。`add_open` 和 `add_chdir` 将名称复制到 4096 字节的缓冲区中。`add_close`、`add_dup2` 和 `add_fchdir` 也可用。添加 `add_open` 和 `add_dup2` 时，数字会与来自 `RLIMIT_NOFILE` 的当前 `OPEN_MAX` 进行核对。操作 `add_close` 和 `add_fchdir` 接受非负数，并检查该操作在子进程中是否可行。关闭低于 `OPEN_MAX` 的已关闭编号会被跳过。使用 `add_dup2(fd, fd)` 时，`FD_CLOEXEC` 被移除。目录更改后的相对路径从子进程的新目录解析。搜索时，`posix_spawnp` 使用调用者的 `PATH`，并默认在 `/bin:/usr/bin` 中搜索。在 Rust 中，显式传递该值。在 C 中，`environ` 设置启动归档或程序自身的入口点。调用本身的 `envp` 参数设置新映像的环境。

支持重置有效 UID/GID、新组或会话、信号掩码以及强制重置单个信号。当会话与组一起选择时，返回`EINVAL`。`POSIX_SPAWN_SETSCHEDPARAM`更改继承策略的优先级。`POSIX_SPAWN_SETSCHEDULER`设置策略和优先级，无论第一个标志是否存在。微内核在重置有效标识符并执行文件操作之前检查这些设置。对于新的 libc，重新构建使用`posix_spawnattr_t`的 C 程序：结构从16字节增长到24字节。成功返回 PID，在`fork`之后设置或加载期间的失败以状态127终止子进程。在`fork`之前的错误在 C 中直接返回，在 Rust 中作为`Err(errno)`返回。[POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/posix_spawn.html)

运行`make -C os check`。在[客户机示例](src/bin/spawn-probe.rs)中，路径从[`posix_spawnp`](src/spawn.rs)调用经过子进程操作，直到从磁盘加载同一 ELF。测试使用常规服务和 9P 服务构建映像。

<a id="запуск-файла-по-дескриптору"></a>

<a id="launching-a-file-by-descriptor"></a>

### 按文件描述符启动文件

Rust 和 C 中的`fexecve(fd, argv, envp)`启动由打开的文件描述符引用的 ELF。文件在打开后可以重命名或删除其名称。加载从文件开头开始，无论文件描述符的当前位置如何。调用按有效标识符检查当前执行权限。

通过`open(path, O_EXEC | O_CLOEXEC)`打开文件，以便在没有读或写权限的情况下使用该文件描述符进行启动。如果进程对该文件具有执行权限，其他打开模式也适合执行。`O_CLOEXEC`在成功启动后关闭此文件描述符。参数和环境通过单个经过检查的 IPC 缓冲区传递。[客户机场景](src/bin/exec-target.rs) · [C 头文件](include/unistd.h)

<a id="запуск-с-set-id"></a>

<a id="launching-with-set-id"></a>

### 使用 set-ID 启动

在成功的`execve`或`fexecve`之后，`S_ISUID`位从 ELF 所有者设置有效 UID，`S_ISGID`从 ELF 组设置有效 GID。新值成为保存的标识符。真实标识符和补充组保持不变。这适用于`/tmp`和 root`ustar`。`ustar`元数据由启动卷的创建者设置。

在`/tmp`中，在写入 ELF 并分配所有者后，通过`chmod`设置 set-ID。成功写入非零长度、`ftruncate()`、`truncate()`以及更改常规文件的所有者会清除这两个位。使用`O_TRUNC`打开会将长度清零并保留模式和所有者。使用`chmod`时，无特权所有者只能为其有效组或补充组中的文件设置`S_ISGID`。准备映像时检查执行权限和文件模式。准备错误会使标识符保持不变。[客户机场景](../tests/exec.py) · [POSIX open](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open.html)

<a id="флаги-дескриптора-и-открытого-файла"></a>

<a id="descriptor-and-open-file-flags"></a>

## 文件描述符和打开文件标志

`FD_CLOEXEC`在成功的`execve`后关闭文件描述符。`FD_CLOFORK`在`fork`时将文件描述符从子进程的表中排除。对于`execve`之后保留的文件描述符，`FD_CLOFORK`标志被保留。`open`、`pipe2`和`dup3`可以通过`O_CLOEXEC`和`O_CLOFORK`在创建时立即设置这些标志。

Rust 中的`fcntl(fd, F_GETFD, 0)`读取文件描述符标志，`F_SETFD`更改它们。`F_GETFL`返回访问模式和`O_NONBLOCK`，`F_SETFL`更改此打开描述的所有引用的`O_NONBLOCK`。该更改在`dup`之后以及父进程和子进程之间可见。在 C 中，对于`F_GETFD`和`F_GETFL`，第三个参数不存在。

`F_DUPFD`、`F_DUPFD_CLOEXEC`和`F_DUPFD_CLOFORK`占用不低于给定数字的第一个空闲编号。`dup`和`dup2`到另一个编号会创建标志已清除的文件描述符，而`dup2(fd, fd)`保留它们。范围锁定命令尚不可用。[表实现](src/descriptors.rs) · [C 声明](include/fcntl.h)

<a id="каналы-между-процессами"></a>

<a id="pipes-between-processes"></a>

## 进程间的管道

在 Rust 中，`dcpu32_user::pipe()`返回一对`(read_fd, write_fd)`文件描述符。在 C 中，`pipe(fds)`以相同顺序填充数组。两端通过`fork`继承，通过`dup2`重定向，并通过`close`或进程终止时关闭。在两个进程中关闭未使用的副本，以便读取者在最后一部分数据之后看到 EOF。[stdout 重定向示例](src/bin/pipe-probe.rs)

管道按写入顺序传输字节。默认情况下，读取空管道会等待数据或最后一个写入者关闭，写入会等待空间。`pipe2(O_NONBLOCK)`在两端启用非阻塞模式。当管道为空且写入者打开时，读取返回`EAGAIN`。最多512字节（含）的写入要么完全放入，要么返回`EAGAIN`。更大的写入可能接受部分数据。最后一个写入者关闭后，读取已清空的管道返回 EOF，包括在非阻塞模式下。

当前配置文件为每个管道分配4096字节，并支持最多16个管道。向没有读取者的管道写入非零长度会向写入者发送`SIGPIPE`。默认情况下进程终止。当忽略、阻塞或从处理程序正常返回时，写入返回`EPIPE`。命名管道通过`mkfifo`或`mkfifoat`在 tmpfs 上创建，在 exFAT 上通过 9P 创建。队列内容位于 POSIX 服务的内存中。在控制台上，`O_NONBLOCK`允许轮询输入，同时保留未完成的行。对于常规文件，该标志存储在打开描述中，通过 PIO 读取是同步执行的。

<a id="сборка-c-библиотеки"></a>

<a id="building-the-c-library"></a>

## 构建 C 库

从仓库根目录运行

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
cargo build --manifest-path os/Cargo.toml --locked --release \
    --target dcpu32-unknown-none-elf --target-dir target/os \
    -p dcpu32-user --example dcpu32c
```

C 头文件位于`os/user/include`。归档`target/os/dcpu32-unknown-none-elf/release/examples/libdcpu32c.a`包含`open`、`read`、`write`、`pread`、`pwrite`、`lseek`、`stat`、`fstat`、`ftruncate`、`unlink`、`link`、`rename`、`posix_getdents`、`chdir`、`fchdir`、`getcwd`、`getpid`、`fork`、`exec`系列、`wait`、`waitpid`、`_exit`、`dup`、`dup2`、`dup3`、`fcntl`、`close`、`pipe`、`pipe2`、`tcgetattr`、`tcsetattr`以及`errno`宏。本机过程从 TP 寄存器获取单元地址，而不访问内核。来自 sysroot 的`dcpu32-ld`将此归档与程序链接。[线程块和初始栈](../../docs/abi.zh-Hans.md#6-начало-исполнения)

`pread(fd, buf, count, offset)`和`pwrite(fd, buf, count, offset)`使用显式的有符号字节偏移`off_t`。打开描述的位置保持不变，包括`dup`和`fork`之后的文件描述符副本。对于`pwrite`，即使设置了`O_APPEND`，也选择传入的偏移。管道和控制台在定位输入/输出时返回`ESPIPE`。服务在单个 IPC 请求中传输整个缓冲区，以4096字节为块进行处理。可能出现短结果，例如在读取时到达文件末尾，或在写入时达到其大小限制。[Rust 客户端](src/client.rs) · [C 接口](include/unistd.h) · [客户机检查](src/bin/uio-probe.rs)

对于常规文件的延迟工作，Rust 代码可以获取`file_io::FileIoPin::from_fd(fd)`。该引用属于 POSIX 服务，并在`close(fd)`和编号重用之后继续指向原始打开描述。方法`read_at`、`write_at`和`sync`使用常规文件路径，包括已挂载的 9P 服务器。写入会考虑`O_APPEND`；读取不会更改共享文件指针。每个进程有八个引用可用。引用在对象销毁时、在`exec`时或在进程退出时释放。`fork`之后的子进程收到自己的引用表。[Rust API](src/file_io.rs) · [客户机检查](src/bin/file-probe.rs)

客户机 Rust 模块 `aio` 在应用程序的后台线程中为常规文件执行读、写和同步请求。从应用程序的常规线程调用其函数。向 `submit` 传入一个非零的空闲键，通过 `wait` 等待结果或通过 `status` 检查结果，然后通过 `take` 收集结果。在请求完成之前，应用程序保持缓冲区已分配。读缓冲区仅工作线程可访问，写缓冲区的内容保持不变。队列容纳八个请求，包括已完成但结果尚未收集的请求。`cancel` 在 I/O 开始前取消请求。`wait` 超时由单调时钟测量。[队列与工作线程](src/aio.rs) · [客户机检查](src/bin/file-probe.rs)

在 `write(fd, buf, count)` 中，非零大小要求整个调用期间提供可读缓冲区。使用 `count == 0` 时允许空指针。库将字节复制到 IPC 寄存器中。服务器仅接收内容。出错时 `write` 返回 `-1` 并设置 `errno`。客户端访问任意不可访问页面会导致用户异常。

在 C 中，头文件 `<aio.h>` 为常规文件提供 `aio_read`、`aio_write`、`aio_fsync`、`aio_suspend`、`aio_error`、`aio_return`、`aio_cancel` 和 `lio_listio`。用优先级 `0` 和通知 `SIGEV_NONE` 或 `SIGEV_SIGNAL` 填充 `aiocb`。完成后，通过 `aio_error` 获取操作错误，然后通过 `aio_return` 收集一次结果。操作本身的错误直接从 `aio_error` 返回。`aio_cancel` 按地址 `aiocb` 或按描述符整体取消尚未开始的请求。描述符编号被重用后，请求仍继续引用其打开的文件描述。[头文件](include/aio.h) · [C 示例](tests/aio.c)

`sysconf(_SC_ASYNCHRONOUS_IO)` 返回 `202405`。队列和列表限制可通过 `_SC_AIO_MAX` 和 `_SC_AIO_LISTIO_MAX` 获取。`_SC_AIO_PRIO_DELTA_MAX` 等于零。对于支持 AIO 的常规文件，`pathconf` 和 `fpathconf` 配合 `_PC_ASYNC_IO` 返回 `1`。对于管道和设备，C 返回 `-1`，同时保留 `errno`。

`aio_suspend` 检查待处理的取消，并在微内核中使用可取消的等待。当等待线程被取消时，I/O 操作继续，其结果仍可通过 `aio_error` 和 `aio_return` 获取。应用程序保持缓冲区直到操作完成。[客户机检查](tests/pthread-cancel-aio.c)

`lio_listio` 最多接受八个元素。`LIO_WAIT` 等待已接受列表中的所有操作，`LIO_NOWAIT` 在入队后返回控制。单个操作的错误可通过 `aio_error` 获取，其余请求继续。如果没有足够的空闲槽位容纳该列表，函数在将请求入队之前返回 `EAGAIN`。[C 批量测试](tests/aio.c)

`lio_listio(LIO_WAIT)` 在将列表入队之前检查延迟取消。当等待线程被取消时，已接受的操作继续，列表的内部槽位在其完成后释放。应用程序保持控制块和缓冲区直到每个请求完成。[重复数据包取消检查](tests/pthread-cancel-aio.c)

`SIGEV_SIGNAL` 在发布结果后，以代码 `SI_ASYNCIO` 和值 `sigev_value` 投递指定信号，包括请求被取消时。`SIGEV_THREAD` 在单独分离的线程上以相同值调用该函数。请求被接受时复制线程属性。如果应用程序提供栈，则该栈必须在该线程退出前专供其使用。在通知线程中，所有可阻塞信号均被阻塞。

对于 `LIO_NOWAIT`，可以指定附加信号或整列表函数。通知在其所有操作完成后到达。接受时预留信号队列中的槽位或一个线程。如果资源耗尽，调用返回 `EAGAIN`。[投递测试](tests/aio.c)

[C ABI 检查](tests/check-c-abi.sh) 为 ILP32 编译头文件声明。然后一个 DCPU-32 汇编程序调用归档中的符号，并检查子进程退出：代码 71，失败时状态 127 为 `posix_spawn`，对缺失文件调用 `execve` 时为 `ENOENT`，通过 `pipe` 交换，描述符重新分配，以及通过剩余控制台引用输出。

同一检查在普通配置和 9P 配置下分别运行每个 C 程序 `tests/pthread-*.c`。这些测试需要来自 LLVM 23.1.6 工具链的 Clang（路径可通过 `CLANG` 设置）。Clang 通常为 ARM 生成采用 ILP32 数据模型的中间 LLVM IR。按值传递 `datum` 或 `union sigval` 的程序使用 `wasm32` 前端，该前端按照 DCPU-32 约定生成 `byval` 参数。在两种情况下，使用 DCPU-32 后端的 `llc` 生成客户机目标代码。

客户机 `<stdatomic.h>` 提供 C17 原子类型和操作。对于 Clang，客户机头文件目录就足够了。对大小为 1、2 和 4 字节的对象的操作无需锁即可执行。对于 64 位对象，`atomic_is_lock_free` 返回 false；后端尚不支持 64 位 `atomic_fetch_add`。该地址处还提供用于 `atomic_flag` 和内存屏障的函数。客户机测试检查字节标志、16 位比较交换，以及 pthread 之间共享的 32 位计数器。[C 示例](tests/atomic.c) · [C ABI 实现](src/ffi/atomic.rs)

<a id="запуск-c-программы"></a>

<a id="running-a-c-program"></a>

### 运行 C 程序

定义 `int main(int argc, char *argv[])` 或 `int main(void)`。启动归档导出 `_start`，从引导块传递参数，并在调用 `main` 之前设置 `environ`。对于直接从 OS 映像启动的任务，`argc` 为零，且两个向量均包含单个空指针。从 `main` 返回时，启动归档将其结果传递给 `exit`。[启动块 ABI](../../docs/abi.zh-Hans.md#6-начало-исполнения)

```sh
make -C os c-runtime
runtime=target/os/dcpu32-unknown-none-elf/release/examples
dcpu32-ld --gc-sections -o app.elf main.o \
    "$runtime/libdcpu32crt.rlib" "$runtime/libdcpu32c.a"
```

构建使用 [工具指南](../../tools/rustc-dcpu32/README.zh-Hans.md) 中描述的客户机 rustc。指定其 sysroot 中 `dcpu32-ld` 的路径，并以 DCPU-32 格式传递 `main.o` 对象。对于由程序自身定义的入口点，`libdcpu32c.a` 归档已足够。头文件在 ILP32 模式下检查。用于从 C 生成 DCPU-32 的原生 Clang 前端仍是一项单独任务。

```c
#include <stdlib.h>

int main(int argc, char *argv[]) {
    return argc > 0 && argv[0] && getenv("PATH") ? EXIT_SUCCESS : EXIT_FAILURE;
}
```

`getenv` 返回指向当前环境中值的指针，若名称缺失则返回空指针。`atexit` 最多注册 32 个调用。`exit` 按逆序调用它们，包括终止期间注册的处理程序，然后刷新线程缓冲区。`_Exit` 和 `_exit` 立即终止进程。[C 头文件](include/stdlib.h) · [POSIX atexit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atexit.html)

`abort()` 从 `<stdlib.h>` 通过微内核传递 `SIGABRT`，即使信号已被阻塞。如果信号被忽略或处理程序返回，进程以状态 `waitpid` 中的原因 `SIGABRT` 终止。Abort 跳过 `atexit` 处理程序，并留下未写入的缓冲输出。在 Rust 中，该调用可通过 `dcpu32_user::ffi::abort()` 使用。[实现](src/ffi/termination.rs) · [POSIX abort](https://pubs.opengroup.org/onlinepubs/9799919799/functions/abort.html)

`assert(expression)` 从 `<assert.h>` 对标量表达式求值一次。当结果为假时，该宏将表达式、文件、行和函数名输出到 `stderr`，然后调用 `abort()`。每次包含该头文件时都遵循 `NDEBUG` 的当前定义。当定义了 `NDEBUG` 时，表达式及其副作用会被跳过。[C 头文件](include/assert.h) · [POSIX assert](https://pubs.opengroup.org/onlinepubs/9799919799/functions/assert.html)

进程的所有线程都可以通过 `atexit` 和 `at_quick_exit` 注册处理程序。每种终止类型都有自己的表。正常的 `fork` 将已注册的处理程序复制到子进程中。

`at_quick_exit()` 为 `quick_exit()` 注册最多 32 个处理程序。它们按相反顺序调用。如果处理程序添加了新条目，则接下来运行它。然后 `quick_exit(status)` 将状态传递给 `_Exit(status)`，留下未写入的 `stdio` 缓冲区。正常的 `exit()` 使用其自己的 `atexit` 列表。[C 头文件](include/stdlib.h) · [POSIX quick_exit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/quick_exit.html)

来自 `<stdlib.h>` 的 `strtol`、`strtoul`、`strtoll` 和 `strtoull` 在 C 区域设置中读取字符串的整数前缀。`long` 占用 32 位，`long long` — 64。基数 0 识别十进制表示法、用于八进制的前导 `0` 以及用于十六进制的 `0x`。基数可以从 2 到 36 显式设置。`endptr` 指向第一个未读字节，并允许区分数字 0 与没有数字的情况。超出范围时返回限制值并将 `errno` 设置为 `ERANGE`。`atoi`、`atol` 和 `atoll` 适用于调用者已知适合该类型的十进制值。[头文件](include/stdlib.h) · [POSIX strtol](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strtol.html) · [POSIX strtoul](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strtoul.html)

来自 `<wchar.h>` 的 `wcstol`、`wcstoll`、`wcstoul` 和 `wcstoull` 对 `wchar_t` 字符串使用相同的解析。指针 `endptr` 接收第一个未读宽字符的地址，或者如果没有数字，则接收字符串的起始地址。[C 头文件](include/wchar.h) · [POSIX wcstol](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wcstol.html) · [POSIX wcstoul](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wcstoul.html)

来自 `<stdlib.h>` 的 `a64l()` 和 `l64a()` 将 32 位数字转换为基数 64 字符串并转换回来。最低有效位在前，例如，`l64a(64)` 返回 `"./"`。`a64l()` 最多读取六个字符。对 `l64a()` 的下一次调用会覆盖共享缓冲区。`atof()` 使用与 `strtod()` 相同的解析，但结束指针为空。[POSIX a64l](https://pubs.opengroup.org/onlinepubs/9799919799/functions/a64l.html) · [POSIX atof](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atof.html)

`rand()` 返回从零到 `RAND_MAX` 的值（2147483647）。`srand(seed)` 重新开始序列。默认情况下，种子为 1。同一进程的线程共享该序列，`fork()` 之后的子进程继续其自己的副本。该生成器用于可重现的计算。[客户机测试](tests/random.c)

对 `random` 和 `srandom` 的调用使用一个初始值为 1 的单独生成器。`initstate` 根据传入数组的大小选择算法，将其向下舍入到 8、32、64、128 或 256 字节。`setstate` 返回前一个数组，并从所选数组的保存位置继续序列。当数组处于活动状态时，应用程序保持其可写，并将其内容的控制权交给库。[客户机检查](tests/random.c)

XSI `drand48` 系列使用单独的 48 位线性同余生成器。`drand48` 返回从 0（含）到 1（不含）的分数，`lrand48` — 一个非负 31 位整数，`mrand48` — 一个有符号 32 位整数。对于独立序列，使用 `erand48`、`nrand48` 和 `jrand48` 及其自己的三个 16 位字数组，从最低有效字开始。`lcong48` 更改两组的乘数和增量。`srand48` 和 `seed48` 恢复标准系数。[XSI 规范](https://pubs.opengroup.org/onlinepubs/9799919799/functions/drand48.html)

`crypt()`、`setkey()` 和 `encrypt()` 提供与 XSI Encryption 的兼容性。`crypt()` 使用口令的前 8 个字节和盐值的前两个字符计算传统 DES 哈希，并在静态缓冲区中返回长度为 13 个字符的字符串。`setkey()` 为 `encrypt()` 设置进程专用密钥。后者就地转换 64 个值为 0 或 1 的字节。标志 0 用于加密，标志 1 用于解密。`sysconf(_SC_XOPEN_CRYPT)` 返回 1。[客户机 C ABI 测试](tests/legacy-crypt.c)

`<stdint.h>` 定义精确、最小和快速整数类型、其限制以及常量宏。在 DCPU-32 ABI 中，`intptr_t` 和 `uintptr_t` 占用 32 位，而 `intmax_t` 和 `uintmax_t` — 64。最多 32 位的快速类型使用机器字。`<inttypes.h>` 提供格式宏 `PRI*` 和 `SCN*`、通过 `imaxdiv` 的带余除法，以及字节和宽字符转换 `intmax_t` 和 `uintmax_t`。[POSIX inttypes.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/inttypes.h.html)

`<endian.h>` 定义 `BYTE_ORDER == LITTLE_ENDIAN` 并提供 `htobe16/32/64`、`be16/32/64toh`、`htole16/32/64` 和 `le16/32/64toh`。这些宏对参数求值一次，并返回相应宽度的无符号值。例如，`htobe32(0x01020304)` 产生一个在内存中存储为字节 `01 02 03 04` 的值。[C 头文件](include/endian.h) · [POSIX endian.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/endian.h.html)

来自 `<unistd.h>` 的 `swab(src, dest, nbytes)` 将完整的字节对复制到非重叠缓冲区，并交换每对字节的字节。允许未对齐地址。长度为奇数时，最后一个目标字节保持不变。长度小于二时，调用立即返回。来自 `<strings.h>` 的 `ffs`、`ffsl` 和 `ffsll` 返回最低有效置位的位数，从 1 开始计数，对于零参数返回 0。[POSIX swab](https://pubs.opengroup.org/onlinepubs/9799919799/functions/swab.html) · [POSIX ffs](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ffs.html)

`<stddef.h>` 定义常见类型 `size_t`、`ptrdiff_t`、`wchar_t` 和 `max_align_t`，以及 `NULL` 和 `offsetof`。DCPU-32 ABI 中的最大基本对齐为 8 字节。宏 `<stdbool.h>`、`<stdalign.h>` 和 `<stdnoreturn.h>` 可用。在 `<stdlib.h>` 中，`abs` 系列返回模数，而 `div`、`ldiv` 和 `lldiv` 返回向零舍入的商和余数。[DCPU-32 ABI](../../docs/abi.zh-Hans.md) · [POSIX stddef.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/stddef.h.html)

来自 `<libgen.h>` 的 `basename` 和 `dirname` 提取最后一个组件或其目录。这些函数对路径字节进行操作，可能修改输入缓冲区，对于空字符串或空指针返回 `.`。仅由斜杠组成的路径（包括 `//`）产生 `/`。解析保留内部分隔符和 `..` 组件；不需要文件系统访问。[路径解析](src/path_component.rs) · [POSIX dirname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/dirname.html)

在 `<math.h>` 中，可以使用 `float`、`double` 和 `long double` 的分类和比较，包括 NaN、无穷大、次正规值和零的符号。例如，`isunordered(x, y)` 检查是否至少有一个参数是 NaN。该头文件还定义了 `float_t`、`double_t`、`NAN`、`INFINITY` 和 `HUGE_VAL*`。XSI 变体提供类型为 `double` 的 18 数学常量（例如，`M_PI`）及其类型 `long double` 变体（`M_PIl`）。如果恰好一个参数是 NaN，`fmin` 和 `fmax` 返回数值参数。有两个 NaN 时，结果为 NaN。对于所有三种格式，`fmin`、`fmax`、`fabs`、`copysign`、`ceil`、`floor`、`trunc` 和 `round` 都可用，并带有相应后缀。`frexp`、`frexpf` 和 `frexpl` 将数字分解为归一化尾数和 2 的幂。例如，对于 −12，结果为 −0,75，指数为 4。`modf`、`modff` 和 `modfl` 通过指针存储整数部分，并返回具有相同符号的小数部分。对于 −∞，整数部分是 −∞，小数部分是 −0。例如，`round(-2.5)` 返回 −3，`trunc(-2.5)` 返回 −2。[舍入函数的客户机测试](tests/math-round.c)。[头文件](include/math.h) · [客户机检查](tests/float-limits.c)

`ldexp`、`scalbn` 和 `scalbln` 将数字乘以二的整数次幂。三种类型均有对应变体。客户机 libc 在结果格式中对次正规结果舍入一次。溢出时，返回带原始符号的无穷大，并设置 `errno = ERANGE`。精度损失时，如果舍入后的结果仍为次正规或变为零，库还会设置 `ERANGE`。[客户机检查](tests/math-round.c) · [POSIX scalbn](https://pubs.opengroup.org/onlinepubs/9799919799/functions/scalbn.html)

`nextafter` 和 `nexttoward` 返回指定方向上最近的可表示数。当参数相等时，函数以结果格式返回第二个参数，保留零的符号。`nexttowardf` 完全按照 `long double` 比较方向，因此它能区分舍入到 `float` 时重合的值。向次正规数、零的转变，或从有限数到无穷大的转变会报告 `ERANGE`。[客户机检查](tests/math-round.c) · [POSIX nextafter](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nextafter.html)

在`fmod`中，余数取被除数的符号。`remainder`和`remquo`相对于最接近的整数商计算余数，在中点处选择偶数商。`remquo`还返回商的绝对值的最低三位及其符号。对于所有三种格式，余数都精确计算，包括次正规值。当两个参数均为数值时，零除数和无穷被除数产生 NaN 并设置`EDOM`。当参数为 NaN 时，函数返回 NaN 而不设置`EDOM`。[客户机检查](tests/math-round.c) · [POSIX remquo](https://pubs.opengroup.org/onlinepubs/9799919799/functions/remquo.html)

`sqrt`变体计算平方根并保留零的符号。小于 −0 的负参数产生 NaN 并设置`EDOM`。`fma`变体以单次舍入计算乘积与和。无效运算设置`EDOM`，有限结果溢出——`ERANGE`。两个系列都使用客户机 Rust sysroot 中的软件算术，C ABI 错误由 libc 处理。[客户机检查](tests/math-round.c) · [POSIX fma](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fma.html)

`exp`、`exp2`和`expm1`变体计算指数。`log`、`log2`、`log10`和`log1p`计算对数。`expm1`和`log1p`在零附近保持精度，包括次正规输入。对数极点返回负无穷并设置`ERANGE`。超出定义域的参数产生 NaN 和`EDOM`。指数函数在溢出时设置`ERANGE`，`exp`和`exp2`还会在结果舍入为零时报告结果丢失。[客户机检查](tests/math-round.c) · [POSIX exp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/exp.html) · [POSIX log1p](https://pubs.opengroup.org/onlinepubs/9799919799/functions/log1p.html)

`pow`变体将数提升到幂，并对奇整数指数保留符号。对于负有限底数和分数指数，函数报告`EDOM`。零底数与负有限指数、溢出以及非零结果舍入为零都报告`ERANGE`。`cbrt`支持负参数，`hypot`通过缩放中间值计算斜边长度。[客户机检查](tests/math-round.c) · [POSIX pow](https://pubs.opengroup.org/onlinepubs/9799919799/functions/pow.html) · [POSIX hypot](https://pubs.opengroup.org/onlinepubs/9799919799/functions/hypot.html)

`sin`、`cos`、`tan`、`asin`、`acos`、`atan` 和 `atan2` 变体使用弧度角。`atan2(y, x)` 根据两个参数的符号确定象限，包括零的符号。对于 `sin`、`cos` 和 `tan`，无穷参数产生 NaN 和 `EDOM`。当参数超出区间 [−1, 1] 时，`asin` 和 `acos` 报告相同的错误。如果 `atan2` 对有限参数将非零角舍入为零，该函数保留其符号并报告 `ERANGE`。[Guest check](tests/math-round.c) · [POSIX atan2](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atan2.html)

双曲函数`sinh`、`cosh`、`tanh`、`asinh`、`acosh`和`atanh`可用于所有三种格式。`sinh`或`cosh`溢出设置`ERANGE`。对于`acosh`，低于1的值给出 NaN 和`EDOM`。对于`atanh`，参数 ±1 给出相应符号的无穷和`ERANGE`，而超出 [−1, 1] 的值给出 NaN 和`EDOM`。[客户机检查](tests/math-round.c) · [POSIX atanh](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atanh.html)

在定点模式下，DCPU-32函数`rint`、`nearbyint`、`lrint`和`llrint`舍入到最接近的整数，平局取偶。`lround`和`llround`在平局时选择离零更远的整数。整数变体将舍入结果与32位`long`或64位`long long`的边界比较。超出范围、NaN 和无穷设置`EDOM`。[客户机检查](tests/math-round.c) · [POSIX lrint](https://pubs.opengroup.org/onlinepubs/9799919799/functions/lrint.html)

[<fenv.h>](include/fenv.h)描述当前的浮点软件环境。`FE_TONEAREST`表示舍入到最近偶数。`fegetenv()`和`feholdexcept()`保存快照，而`fesetenv()`和`feupdateenv()`接受快照或`FE_DFL_ENV`。`FE_ALL_EXCEPT`等于0，因为 DCPU-32算术运行时没有可观察的异常标志。`fesetround()`对其他舍入方向报告错误。[客户机检查](tests/fenv.c) · [POSIX fenv.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/fenv.h.html)

`ilogb`和`logb`变体提取二进制指数，包括规范化次正规数的指数。对于零，`logb`返回负无穷并设置`ERANGE`。对于零、NaN 和无穷，`ilogb`分别报告`EDOM`并返回`FP_ILOGB0`、`FP_ILOGBNAN`或`INT_MAX`。`fdim`变体返回正差值或 +0，传递 NaN，并在有限数之差溢出时设置`ERANGE`。[客户机检查](tests/math-round.c) · [POSIX ilogb](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ilogb.html)

`erf`和`erfc`变体计算误差函数及其补函数。对于`erfc`，单独的算法保留小的正尾部值。如果有限参数产生舍入为零的结果，`erfc`报告`ERANGE`。`tgamma`变体计算伽马函数。负整数和 −∞ 给出 NaN 和`EDOM`。零给出带原始符号的无穷和`ERANGE`。溢出以及非零结果舍入为零时使用相同的错误码。[客户机检查](tests/math-round.c) · [POSIX erfc](https://pubs.opengroup.org/onlinepubs/9799919799/functions/erfc.html) · [POSIX tgamma](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tgamma.html)

`lgamma`变体直接计算伽马函数绝对值的对数，并将伽马函数的符号写入 XSI 对象`signgam`。为了将符号与特定调用关联，应用程序同步对`lgamma`的调用和对`signgam`的读取。极点和溢出报告`ERANGE`。`nan`、`nanf`和`nanl`返回具有固定载荷的静默 NaN，相应的数字解析函数也是如此。[客户机检查](tests/math-round.c) · [POSIX lgamma](https://pubs.opengroup.org/onlinepubs/9799919799/functions/lgamma.html) · [POSIX nan](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nan.html)

来自 `<math.h>` 的 `j0`、`j1`、`jn`、`y0`、`y1` 和 `yn` 以 `double` 格式计算 XSI 贝塞尔函数。计算由 Rust 软件 `libm` 执行。第二类函数对负参数报告 `EDOM`，在零点极点处报告 `ERANGE`。[Guest check](tests/math-bessel.c)

在`<complex.h>`中，构造函数`CMPLX*`以及系列`creal`、`cimag`、`cabs`、`carg`、`conj`、`cproj`、`csqrt`、`cexp`和`clog`可用于客户机 C ABI 的`float`、`double`和`long double`。`csqrt`和`clog`返回主分支，并通过虚部零的符号区分割线两侧。同样可用的还有针对相同三种类型的直接三角函数`ccos`、`csin`、`ctan`和双曲函数`ccosh`、`csinh`、`ctanh`。反函数`cacos`、`casin`、`catan`、`cacosh`、`casinh`和`catanh`返回主分支，并考虑割线上零的符号。`cpow`系列使用复幂的主分支，底数沿负实轴切割。对于非常大的指数，底数对数中的舍入误差可能明显改变结果的相位。[客户机检查](tests/math-complex.c)

包含`<tgmath.h>`以按参数类型选择数学函数变体。例如，`sqrt(4.0f)`调用`sqrtf`，`sqrt(CMPLXF(-4, 0))`调用`csqrtf`。整数参数被视为`double`，对于`nexttoward`，选择仅由第一个参数决定。[头文件](include/tgmath.h) · [客户机检查](tests/math-tgmath.c)

通过 `<float.h>`，应用程序可以获得客户机类型的精度和范围。对于十进制表示及后续值恢复，对 `float` 和 `DBL_DECIMAL_DIG` 使用 `FLT_DECIMAL_DIG`（9 位数字），或对其他两种类型使用 `LDBL_DECIMAL_DIG`（17 位数字）。[Header](include/float.h) · [Guest check of number representation](tests/float-limits.c)

`strtof`、`strtod`、`strtold`、`wcstof`、`wcstod`和`wcstold`在 C 语言环境中读取十进制和十六进制数，`INF`、`INFINITY`和`NAN`。转换期间，`endptr`接收第一个未读元素的地址。按照 DCPU-32 ABI，`float`使用 binary32，而`double`和`long double`使用 binary64。解析使用舍入到最近、平局取偶。标签`NAN(...)`被识别并给出具有固定载荷的静默 NaN。[POSIX strtod](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strtod.html) · [实现](src/float_parse.rs)

[客户机检查](tests/crt-main.s)仅定义`main`并链接两个归档。`make -C os check`检查加载模式以及使用常规服务和 9P 服务重复`execvp`、环境继承、ABI 寄存器、完成注册的32以及`waitpid`中的状态。

<a id="строки-и-буферы-c"></a>

<a id="c-strings-and-buffers"></a>

### C 字符串和缓冲区

`<string.h>`提供字符串和二进制缓冲区中的复制、比较和搜索。`strnlen`、`strncmp`和`strncpy`在指定字节数内读取。`stpncpy`返回指向第一个追加的零或已填充范围末尾的指针。`strlcpy`和`strlcat`返回未截断时所需的长度。截断检查示例形如`strlcpy(dst, src, sizeof dst) >= sizeof dst`。`strdup`和`strndup`分配的内存必须通过`free`释放。

`strtok_r` 将状态存储在调用者提供的指针中，并允许交错解析多个字符串。`strcoll`、`strxfrm` 以及来自 `<strings.h>` 的大小写不敏感比较在 C 区域设置中工作。`strerror_r` 直接返回错误码，而来自 `<stdio.h>` 的 `perror` 将当前 `errno` 的诊断信息写入 `stderr`。

普通的`memcpy`、`memmove`、`memset`和`memcmp`使用 DCPU-32环境的机器函数。`make -C os check`从独立的汇编应用程序检查 ABI，并在不可访问页旁边检查有界读取。[头文件](include/string.h) · [实现](src/ffi/strings.rs) · [客户机测试](src/bin/strings-probe.rs)

<a id="сортировка-и-поиск-в-массивах-c"></a>

<a id="sorting-and-searching-in-c-arrays"></a>

### C 数组中的排序和搜索

`qsort(items, count, sizeof *items, compare)`以`O(count log count)`次比较和常数辅助内存在原地排序数组。比较器接收指向数组元素的指针。在`qsort_r(items, count, sizeof *items, compare, context)`中，指针`context`成为比较器的第三个参数。相等元素的顺序未指定。`bsearch(&key, items, count, sizeof *items, compare_key)`将键作为第一个参数传递给比较器，并返回指向一个匹配元素或`NULL`的指针。对于空数组，这些函数跳过比较器调用。[头文件](include/stdlib.h) · [实现](src/ffi/array.rs) · [客户机检查](tests/array.s)

在`<search.h>`中，`lfind(&key, items, &count, sizeof *items, compare)`和`lsearch()`以相同参数可用。它们按顺序检查元素并返回指向第一个匹配项的指针。如果没有匹配，`lfind()`返回`NULL`，而`lsearch()`将键复制到下一个数组元素并递增计数。调用者为插入分配空间。`insque()`和`remque()`处理线性链表和循环链表。每个元素的前两个字段包含指向下一个和上一个元素的指针。[头文件](include/search.h) · [搜索](src/ffi/array.rs) · [队列](src/ffi/queue.rs) · [客户机检查](tests/array.s)

来自`<search.h>`的哈希表通过调用`hcreate(count)`创建。`hsearch((ENTRY){key, data}, FIND)`按字符串内容搜索，而`ENTER`在没有匹配时插入记录。重复的`ENTER`保留先前的键和数据。指向记录的指针在`hdestroy()`之前有效。表存储指针，因此键字符串在此期间必须保持可访问且不变。`hdestroy()`释放表的内存。键和数据的内存由调用者释放。当表满时，新的`ENTER`返回`NULL`并设置`ENOMEM`。[实现](src/ffi/hash_search.rs) · [客户机检查](tests/array.s)

对于搜索树，声明`posix_tnode *root = NULL`并将`&root`传递给`tsearch()`、`tfind()`或`tdelete()`。`tsearch()`存储指向键的指针，重新插入相等的键返回现有节点。`tdelete()`释放节点的内存并在必要时更新根。删除根时，可以检查结果是否非零。键的内存属于应用程序。`twalk(root, visit)`按深度优先遍历顺序调用处理程序，从层级0开始。遍历使用常数辅助内存。当插入有序键时，不平衡的树可能退化为链。[实现](src/ffi/tree_search.rs) · [客户机检查](tests/tree-search.s)

<a id="разбор-аргументов-c-программы"></a>

<a id="parsing-c-program-arguments"></a>

### 解析 C 程序参数

在`<unistd.h>`中声明的`getopt(argc, argv, "ab:")`返回每个短选项的字母。例如，`-abvalue`首先给出`a`，然后给出`b`，其值`value`在`optarg`中。返回`-1`时，索引`optind`指向第一个操作数或列表末尾。分隔符`--`被跳过。对于未知选项，返回`?`，且`optopt`包含其字母。前导冒号禁用诊断并将缺少必需参数时的结果改为`:`。`opterr = 0`仅禁用诊断。[头文件](include/unistd.h) · [使用 shell getopts 的通用解析](src/options.rs) · [POSIX getopt](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getopt.html)

来自 `<stdlib.h>` 的 `getsubopt` 解析可变参数字符串，例如 `ro,size=64k`。它将逗号替换为零字节并将指针推进到下一个字段。结果是该键在以 NULL 结尾的数组中的索引，对于未知键则为 `-1`。值从第一个 `=` 字符之后开始。对于 `size=` 它是空字符串，对于 `ro` 它是 NULL。实现也对未知键保留此规则。[C ABI implementation](src/ffi/options.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getsubopt.html)

`dcpu32_user::regex::parse`将 BRE 或 ERE 的字节模式解析为标记并返回捕获组的数量。解析考虑 BRE 反向引用、C 语言环境方括号表达式和 ERE 最短重复修饰符。函数在解析时将标记传递给接收者；标记的内存分配仍由接收者负责。[入口点](src/regex.rs) · [客户机检查](src/bin/strings-probe.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap09.html)

`Regex::compile(pattern, syntax)?.matcher()?.is_match(line, options)`检查是否存在匹配。`Matcher`对象可为每个字符串重用。自动机在每个输入位置至多处理每个状态一次。支持字符串开头和结尾检查、C 语言环境中的大小写不敏感匹配以及`REG_NEWLINE`的规则。区间被展开为65 536条自动机指令；如果超出，返回`CompileError::Space`。对于 BRE 反向引用，引擎为每个分支存储单独的捕获，并将引用与该组最后一次匹配比较。如果超出65 536个不同分支状态，搜索返回`ENOMEM`。`Matcher::find_longest(input, options)`返回整个匹配的字节范围。它选择最早的起始位置，对于单个起始位置，选择最长范围。对于捕获，`CaptureRegex::compile`存储所有组的指令。如果通向所选匹配的路径对请求的组给出相同结果，`CaptureMatcher::find_unique_captures`返回组范围。空组具有相等边界；被跳过的组由`None`表示。如果边界不同，返回`CaptureError::Ambiguous`。`CaptureMatcher::find_captures_longest`应用贪婪选择顺序。它从左到右比较子表达式的长度，并在返回最后一组之前考虑重复迭代的长度。例如，在`abcd`上，模式`.*(.*)`为组`4..4`返回。`CaptureMatcher::find_captures`考虑最短重复。在`abc abc`上，模式`.*?c`返回`0..3`，而`.*c`返回`0..7`。[自动机](src/regex/matcher.rs)

在 C 中，包含 `<regex.h>`，通过 `regcomp()` 编译模式，调用 `regexec()` 并通过 `regfree()` 释放对象。`regmatch_t` 包含字节边界。第一个元素描述整个匹配；被跳过的组收到 `-1, -1`。使用 `REG_NOSUB` 时，搜索结果已足够，因此匹配数组可以替换为 NULL。`REG_MINIMAL` 使 ERE 重复默认最短，而在特定重复上的尾随 `?` 将其切换回最长。`regerror()` 报告诊断字符串所需的大小（含 NUL），包括截断情况。实现使用选定的区域设置，并在引擎资源耗尽时返回 `REG_ESPACE`。[头文件](include/regex.h) · [C ABI 实现](src/ffi/regex.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/regcomp.html)

<a id="обход-каталогов"></a>

<a id="directory-traversal"></a>

### 目录遍历

`nftw()` 来自 `<ftw.h>` 对树中的每个对象调用应用程序函数，并返回其第一个非零代码。例如，`nftw("/tmp", visit, 1, FTW_PHYS | FTW_DEPTH)` 在其目录之前访问元素，并将引用作为 `FTW_SL` 传递。逻辑遍历跟随符号链接，并通过 `st_dev` 和 `st_ino` 这一对来检查祖先。`FTW_MOUNT` 将列表限制为原始设备，而 `FTW_XDEV` 还会报告边界处的目录。`FTW_CHDIR` 从对象的父目录执行应用程序调用，并在返回前从保存的路径恢复工作目录。传递一个正的文件描述符限制。遍历在下降前保存父目录的位置，并在重新打开时检查目录标识符。对于短于 `PATH_MAX` 的路径，一个文件描述符就足够了。要遍历更长的路径，请传递至少为 2 的限制，并保持 `FTW_CHDIR` 禁用。[Rust API](src/walk.rs) · [C 头文件](include/ftw.h) · [POSIX nftw](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nftw.html)

`ftw()` 为具有 POSIX.1-2017 接口的应用程序提供三参数回调。它在目录内容之前访问目录，跟随可解析的符号链接，并将断开的链接报告为 `FTW_SL`。遍历在 9P 之上执行相同的 POSIX 文件操作，并返回第一个非零回调结果。[C ABI 实现](src/ffi/walk.rs) · [POSIX.1-2017 ftw](https://man7.org/linux/man-pages/man3/ftw.3p.html)

<a id="сопоставление-шаблонов"></a>

<a id="pattern-matching"></a>

### 模式匹配

`fnmatch()` 来自 `<fnmatch.h>` 在 C 语言环境中将字符串与 shell 模式进行匹配。例如，`fnmatch("src/*.RS", "src/lib.rs", FNM_PATHNAME | FNM_CASEFOLD)` 返回 `0`。不匹配时，返回 `FNM_NOMATCH`。`FNM_PATHNAME` 需要显式的 `/`，`FNM_PERIOD` 限制前导点的匹配，而 `FNM_NOESCAPE` 使反斜杠成为普通字符。`FNM_IGNORECASE` 等价于 `FNM_CASEFOLD`。Rust API 接受字节切片并返回 `bool`。[头文件](include/fnmatch.h) · [共享 Rust 模块](src/pattern.rs) · [POSIX fnmatch](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fnmatch.html)

`glob()` 来自 `<glob.h>` 展开名称模式。例如，`glob("/catalog/item-0[0-2]", 0, NULL, &paths)` 在 `paths.gl_pathv` 中返回一个排序列表。该列表以空指针结尾。`GLOB_APPEND` 添加一个新组，同时保留先前组的顺序，而 `GLOB_DOOFFS` 在第一个组之前保留空指针。使用后，调用 `globfree(&paths)`。

展开使用 C 区域设置中的匹配和排序。字面组件进行正常查找，而带替换的组件通过 POSIX 服务及其 9P 客户端读取目录。读取或打开错误由 `errfunc` 接收。如果它返回非零值或设置了 `GLOB_ERR`，函数返回 `GLOB_ABORTED` 并保留已找到的路径。遍历期间，最多同时打开一个目录。客户机限制 `PATH_MAX` 适用于查找。[头文件](include/glob.h) · [路径展开](src/glob.rs) · [POSIX glob](https://pubs.opengroup.org/onlinepubs/9799919799/functions/glob.html)

<a id="временные-файлы-и-каталоги"></a>

<a id="temporary-files-and-directories"></a>

### 临时文件和目录

`mkstemp` 和 `mkdtemp` 替换可修改模板的最后六个 `X`，例如 `/tmp/report-XXXXXX`。`mkstemp` 创建一个新文件，权限为 `0600`，并考虑 `umask`，返回用于读写的文件描述符。`mkdtemp` 创建一个目录，权限为 `0700`，并考虑 `umask`，在 C 中返回指向模板的指针。`dcpu32_user::temporary` 中的 Rust 版本接受不带 NUL 的切片并返回 `Result`。名称的选择考虑 PID、单调时钟和计数器。冲突通过在服务器上的原子创建处理；客户端最多尝试 128 个名称。错误使模板保持完整。使用后关闭文件描述符并删除临时对象。[C 头文件](include/stdlib.h) · [Rust API](src/temporary.rs) · [OpenBSD 文档](https://man.openbsd.org/OpenBSD-8.0/mkstemp.3)

`mkostemp` 按与 `mkstemp` 相同的规则创建文件，并接受标志 `O_APPEND`、`O_CLOEXEC`、`O_CLOFORK`、`O_DSYNC`、`O_RSYNC` 和 `O_SYNC`。这些标志被传入原始创建请求。无效标志产生 `EINVAL` 并使模板保持完整。[Rust API](src/temporary.rs) · [C 头文件](include/stdlib.h) · [mkostemp 描述](https://man.openbsd.org/mkdtemp.3)

<a id="буферизованные-потоки-c"></a>

<a id="buffered-c-streams"></a>

### 缓冲 C 流

`remove(path)` 删除常规条目或空目录。POSIX 服务检查条目类型并在单个请求中执行删除。符号链接被完全删除；其目标被保留。打开的文件仍可通过其文件描述符访问。在 9P 配置文件中，删除被传递给现有的 `Tunlinkat`。[Rust API](src/client.rs) · [C ABI](include/stdio.h) · [POSIX remove](https://man7.org/linux/man-pages/man3/remove.3p.html)

`tmpnam()` 来自 [stdio.h](include/stdio.h) 返回一个在 `/tmp` 中检查时是空闲的名称。调用者可以传递大小为 `L_tmpnam` 的缓冲区，或获取指向库内存的指针。要原子地创建临时文件，请使用 `mkstemp` 或 `tmpfile`。[POSIX tmpnam](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tmpnam.html)

`tmpfile()` 以模式 `wb+` 打开一个临时常规文件，其权限不宽于 `0600`。POSIX 服务检查 `/tmp` 上的权限，tmpfs 立即分配一个无名称且链接计数为零的 inode。该文件仍可通过打开的描述符访问，包括通过 `dup` 创建的那些。在 9P 配置文件中，服务通过本地 IPC 传递 `Ttmpfile`（220）。在根 `tmp` 的请求 `fid` 中，模式、UID 和 GID 作为四个 32 位小端字段传递。被复用的 `fid` 开始指向新的 inode，`Rtmpfile`（221）返回其 QID。客户端通过单次 IPC 调用请求创建，而不生成名称。工作线程 pthread 可以通过 `pthread_join` 将打开的流传递给另一个线程。[9P 请求](src/ninep/server.rs) · [客户机检查](src/bin/stdio-probe.rs) · [POSIX tmpfile](https://man7.org/linux/man-pages/man3/tmpfile.3p.html)

`memfd_create(name, flags)` 来自 `<sys/mman.h>` 创建一个匿名 tmpfs inode，并返回一个用于读写的文件描述符。最多 249 字节的名称用作标签。在当前 tmpfs 中，一个文件容纳 64 KiB。`MFD_ALLOW_SEALING` 允许通过 `fcntl(F_ADD_SEALS)` 添加限制。`MFD_CLOEXEC` 将文件描述符标记为在 exec 时关闭。本地 9P 请求 `Tfileseals`（236）传递 `fid[4], op[4], arg[4]`，并在 `Rfileseals`（237）中返回 seals 掩码。seals 在写入和 inode 大小变化时检查。当添加 `F_SEAL_WRITE` 时，POSIX 服务在微内核中检查所有允许写入的共享映射。[客户机检查](src/bin/linux-file-probe.rs)


函数 `fmemopen(buffer, capacity, mode)` 在进程内存中的固定容量缓冲区上打开流 `FILE`。读取保留嵌入的零字节。模式 `a` 从第一个零字节开始，每次写入将数据追加到末尾。模式 `w` 以空流开始。随着数据增长，如果还有空间，则写入终止零。当缓冲数据被传递时，写入超出容量产生 `ENOSPC`。使用空指针时，带 `+` 的模式分配内存，该内存在流关闭时释放。带 `b` 的模式以与不带它的对应模式相同的方式处理字节。`fileno` 返回 `EBADF`。[头文件](include/stdio.h) · [内存适配器](src/ffi/stdio/memory.rs) · [POSIX fmemopen](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fmemopen.html)

`open_memstream(&buffer, &length)` 在进程内存中打开一个用于写入的增长字节流。在成功的 `fflush` 或 `fclose` 之后，库发布指针以及当前位置和数据长度的最小值。`SEEK_END` 从完整数据长度测量偏移。回绕保留尾部，写入超过末尾用零填充间隙。成功关闭后，通过 `free` 释放缓冲区。客户机测试将结果字节保存到常规文件，并在两种文件配置文件中读回它们。[实现](src/ffi/stdio/memstream.rs) · [客户机检查](src/bin/stdio-probe.rs) · [Austin Group 澄清](https://www.austingroupbugs.net/view.php?id=1858)

`popen(command, "r")` 读取命令的标准输出，`popen(command, "w")` 写入其标准输入。命令通过客户机 `/bin/sh -c --` 使用当前 C 环境执行。模式 `re` 和 `we` 在创建时原子地在管道两端设置 `FD_CLOEXEC`。启动会在新 shell 中关闭先前流的文件描述符 `popen`。`pclose` 关闭流，等待恰好其进程并以 `waitpid` 格式返回状态。如果状态已被回收，调用返回 `-1` 和 `ECHILD`。[实现](src/ffi/stdio/process.rs) · [POSIX pclose](https://man7.org/linux/man-pages/man3/pclose.3p.html)

在 `pclose` 期间发生延迟取消时，如果信号成功送达，库会用 `SIGKILL` 终止子 shell 并回收其状态。`FILE` 表中的槽位和锁在线程清理处理程序被调用之前释放。当客户机 libc 通过 `fclose` 或 `freopen` 关闭流 `popen` 时，也适用相同的顺序。[客户机检查](tests/pthread-cancel-pclose.c)

`<stdio.h>` 提供 `stdin`、`stdout`、`stderr` 以及通过 `fopen`、`fdopen` 和 `freopen` 打开。正常模式使用最多 1024 字节的缓冲区，终端 `stdin` 和 `stdout` 使用行缓冲模式，`stderr` 立即写入。`setvbuf` 允许在操作流之前选择模式或传递自定义缓冲区。使用 `fdopen(fd, "a")` 时，`O_APPEND` 标志适用于共享打开描述。`freopen` 接受文件路径。

POSIX.1-2024 的模式修饰符 `e` 设置 `FD_CLOEXEC`。`fopen` 和 `freopen` 在打开文件时原子设置该标志。`fdopen` 在现有描述符上设置该标志，并保留其他描述符标志。`x` 在 `w` 和 `a` 模式下要求排他创建文件，在 `r` 模式及调用 `fdopen` 时无效。

打开流时，libc 在访问 POSIX 服务或分配内存之前原子地在 `FILE` 表中保留一个槽位。打开失败将槽位返回给表。两个 pthread 可以同时调用 `tmpfile()` 并获得独立的流。

提供逐字节、字符串和块操作，通过 `ungetc` 返回单个字节，EOF 和错误指示符，`fflush` 和 64 位 `fseeko` 和 `ftello`。流位置考虑未读和回推的字节。

`flockfile()` 和成功的 `ftrylockfile()` 在考虑嵌套的情况下锁定流 `FILE`。每次锁定通过调用 `funlockfile()` 释放。对于每个 `FILE`，libc 使用递归 pthread 互斥锁。当流忙时，`ftrylockfile()` 立即返回非零值，而正常写入等待所有者。在 `fork()` 之后的子进程中，流锁被重置。显式 `fflush(NULL)` 一次锁定一个流。在终端读取之前的自动刷新期间，libc 跳过忙流，以便两个读取者不会互相等待。`getc_unlocked()`、`getchar_unlocked()`、`putc_unlocked()` 和 `putchar_unlocked()` 使用正常流缓冲区和相同的 EOF 和错误规则。[头文件](include/stdio.h) · [POSIX flockfile](https://pubs.opengroup.org/onlinepubs/9799919799/functions/flockfile.html)

从 `fopen("/tmp/log", "w")` 开始，通过 `fputs` 写入字符串并检查结果 `fclose`。端到端测试在两种文件配置文件中使用命令 `make -C os check` 运行。[头文件](include/stdio.h) · [流状态](src/stdio.rs) · [C ABI 适配器](src/ffi/stdio.rs) · [客户机测试](src/bin/stdio-probe.rs)

<a id="форматированный-вывод-c"></a>

<a id="formatted-c-output"></a>

### 格式化 C 输出

`printf`、`fprintf`、`dprintf`、`sprintf`、`snprintf` 及其带 `va_list` 的变体使用公共格式化器。例如，`snprintf(buf, sizeof buf, "%s: %.2f", "size", 2.5)` 产生 `size: 2.50` 并返回 10，即使缓冲区更短。支持整数、`%f`、`%e`、`%g`、`%a` 格式的二进制浮点数、指针、字符串、`%n`、来自参数的宽度和精度。`n$` 编号允许最多 64 个参数。C 区域设置规则也适用于 `%lc`、`%ls` 及其 XSI 同义词。`long double` 按 DCPU-32 ABI 作为 binary64 传递。[格式化器](src/printf.rs) · [C ABI 适配器](src/ffi/stdio/print.rs) · [POSIX fprintf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fprintf.html)

`scanf`、`fscanf`、`sscanf` 及其带 `va_list` 的变体解析整数和浮点数、文本、字符集和指针。位置参数、宽度限制、赋值抑制、`%n` 以及通过 `%m` 为 `%c`、`%s` 和 `%[` 分配缓冲区均可用。`%m` 缓冲区由调用者通过 `free` 释放。对于不完整的指数，消耗数字前缀，第一个不匹配的字节保留在流中。例如，对于 `100er` 和 `%f` 没有赋值，下一个 `fgetc` 将读取 `r`。[实现](src/scanf.rs) · [POSIX fscanf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fscanf.html)

`wscanf`、`fwscanf`、`swscanf` 及其带 `va_list` 的变体使用相同的解析，以宽字符测量字段宽度和 `%n`。`%[` 集比较完整的 `wchar_t` 值。对于 `%lc`、`%ls` 和 `%l[`，结果保持宽字符，没有 `l` 时转换为 C 区域设置字节并可能产生 `EILSEQ`。[POSIX fwscanf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fwscanf.html)

<a id="виртуальная-память"></a>

<a id="virtual-memory"></a>

### 虚拟内存

工作线程 pthread 可以创建文件映射 `MAP_PRIVATE` 或 `MAP_SHARED`，并调用 `msync` 映射其进程的另一个线程。共享可写映射需要以读写方式打开的文件描述符。[exFAT 客户机检查](src/bin/exfat-probe.rs)

在 C 中，包含 `<sys/mman.h>` 并调用 `mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0)`。成功时页面用零填充；出错时返回 `MAP_FAILED` 并设置 `errno`。在 Rust 中，相同的调用在 `dcpu32_user::vm` 中可用并返回 `Result`。`munmap` 释放页面，`mprotect` 更改权限。对于可执行代码，先写入字节，然后移除写权限并允许执行。

匿名映射支持 `MAP_PRIVATE` 和 `MAP_SHARED`。在 `fork` 之后，私有页面被复制，而在共享映射中父进程和子进程看到彼此的写入。每个进程通过 `mprotect` 更改其映射的权限。`MAP_FIXED` 在验证整个范围和可用内存后替换调用进程的映射。共享页面在对其的最后一个引用被移除后释放。操作将长度向上舍入到 4096 字节。

文件 `MAP_PRIVATE` 接受以读取方式打开的常规文件的文件描述符以及页面大小倍数的偏移。客户端通过位置 POSIX 调用读取数据，在 9P 配置文件中该调用联系文件服务器。文件描述符偏移被保留。微内核以给定权限发布准备好的页面，并在 `MAP_FIXED` 时在成功读取后替换先前的范围。最后一个部分页面用零填充。使用允许的操作类型访问超过 EOF 的整个页面产生 `SIGBUS`。

POSIX 服务在读取和发布映射的整个准备期间持有打开文件描述的引用。获取引用后，并发的 `close` 或 `dup2` 无法更换来源。准备完成前会占用一个临时 I/O 引用。

准备私有文件映射时，内部定位读取会保留待处理的延迟取消请求。公开的 `pread` 和 `preadv` 仍是取消点。[客户机检查](tests/pthread-cancel-positioned.c)

该映射保留一份数据副本，在描述符关闭后仍可访问。对私有副本的后续写入保留在进程中。POSIX 服务持有打开的打开描述及其关联的`fid`，直到最后一页被移除，包括 EOF 之后的页以及`fork`之后的映射。微内核通过一个不透明数字报告释放。单个 POSIX 服务一次最多有64个文件映射，每个映射都可以在描述符关闭后继续存在。即使替换一个范围，准备副本也需要临时地址空间和内存。`make -C os check`在普通配置和 9P 配置中，在有和没有 CPU 缓存的情况下运行映射检查。[Rust 客户端](src/vm.rs) · [POSIX 服务中的参考](src/server/file_mapping.rs) · [客户机测试](src/bin/vm-probe.rs) · [POSIX mmap](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mmap.html)

文件 `MAP_SHARED` 支持启动 ustar 的不可变文件。在 9P 配置文件中，POSIX 服务在打开的 `fid` 上通过 `Tstatfs` 确认卷类型，并通过 `Tread` 读取数据。当页面被映射时，此文件的独立 `mmap` 按偏移使用同一物理帧，包括通过不同的打开描述符。内核在最后一个映射之后释放该帧。完全由已映射页面覆盖的请求无需读取文件内容即可得到服务。在部分命中时，服务临时准备整个请求的数据范围。

exFAT 文件服务器在持久卷上支持可读写的`MAP_SHARED`。第一个映射在服务中保留一个连续的共享 RAM 范围，其大小为文件大小向上取整到页。同一 inode 的独立映射使用相同的页。通过`pwrite`的写入在响应客户端之前更新 RAM 中受影响的字节。通过`MAP_SHARED`的更改通过`pread`立即可见。写权限在创建映射时需要`O_RDWR`。在该描述符关闭后它仍被保留。如果文件增长超出已分配的范围，新的`mmap`返回`ENOMEM`，直到先前的映射被移除。

文件服务器在写入发生时将数据从共享 RAM 复制到扇区缓冲区。微内核收集通过用户别名写入或通过内核复制到应用程序缓冲区所影响页的文件偏移。单个请求保存从第一个到最后一个修改页的范围，受当前 EOF 限制。它们之间未修改的页可能最终出现在写入中。`msync(MS_SYNC)`、`fsync`和`fdatasync`等待刷新到介质，即使同步是通过同一 inode 的另一个描述符请求的。`MS_ASYNC`将写入排队。后台处理和移除最后一个映射也会保存更改。出错后，不完整的写入会持有页和范围，直到重试。`make -C os exfat-check`在映射仍然存活时检查重启后的一致性和读取。

在创建映射时以及后续的 `mprotect` 上，包括超出 EOF 的页面，ustar 的 `PROT_WRITE` 被禁止。[POSIX 映射权限](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mprotect.html)

常规文件`/tmp`支持可写的`MAP_SHARED`。`read`、`write`和独立映射使用相同的 RAM 页。以`O_RDWR`打开允许稍后通过`mprotect`添加写访问。`O_RDONLY`提供对数据的只读访问。权限在`close`和`fork`之后保留，活动映射在`unlink`之后保持文件。

本地 9P 请求 `Tgetpages`（210）接受一个以 `u32` 格式打开用于读取的 `fid`。响应 `Rgetpages`（211）包含文件服务中的虚拟地址和文件大小，两者均为 `u32` 小端格式。该扩展在受信任的启动 IPC 通道上启用。内核通过 `BORROW_SHARED_CALLER` 将页面与调用进程关联，并原子地将最后一个部分页面的尾部清零。访问超出原始 EOF 的整个页面会导致 `SIGBUS`。大小更改后，对旧映射中新增或移除部分的访问按 POSIX 是未定义的。写入超出 EOF 不会增长文件。[操作 ABI](../abi/src/vm.rs) · [POSIX mmap 语义](https://man7.org/linux/man-pages/man3/mmap.3p.html)

对于 exFAT，在同一 `fid` 上重复 `Tgetpages` 会保留对该区域的单个引用。额外的 `u32` 可以传递一个以 `O_RDWR` 为同一 inode 打开的 `fid`，以允许通过原始 `fid` 保存。`Twritepages`（214）将原始 `fid` 和对齐的范围边界作为三个小端 `u32` 传递。上限不包括在内。带有单个 `fid` 的消息变体保存整个持有的区域。数据保存后，会到达空响应 `Rwritepages`（215）。在最后一个映射被移除后，POSIX 服务发送带有相同 `fid` 的 `Tputpages`（212）。空响应 `Rputpages`（213）确认引用的释放，无论描述符的生命周期如何。`Tclunk` 也会释放对页面的剩余引用。

为`MAP_SHARED`换出 tmpfs 页会标记同一 inode 的`atime`，就像常规读取一样。该标记在准备映射时设置一次。如果页被换出后映射创建失败，已设置的标记可能持续存在。

`msync`在 Rust 和 C 中可用。地址必须页对齐，范围会舍入到整页。映射中的空洞在访问文件服务之前产生`ENOMEM`。指定`MS_SYNC`和`MS_ASYNC`之一，可选地添加`MS_INVALIDATE`。`MS_SYNC`对每个受影响的 tmpfs 文件同步一次。在 9P 配置中，它等待对`Tfsync`的响应。在 tmpfs 中数据已在共享 RAM 中，`MS_INVALIDATE`不需要额外操作。私有页、匿名内存和不可变文件通过范围检查。[POSIX msync 语义](https://man7.org/linux/man-pages/man3/msync.3p.html)

通过共享别名进行的第一次允许的写入尝试，或从内核成功复制到此类映射，会标记 tmpfs 文件。通过该文件的任何别名的`msync`更新`mtime`和`ctime`。POSIX 服务还在最后一个映射被移除后更新标记，包括在进程终止时，或在自写入通知以来单调时钟经过100毫秒后。计时器在事件发生时启动。同一间隔内的重复写入会被合并。

对于 9P 配置中的 tmpfs，更新标记会触发`Tsetattr`。在 exFAT 上，标记在映射数据保存时写入。临时错误后，服务在持有文件引用时重试请求。由于 DCPU-32在比较`CAS`之前检查权限，比较不匹配的尝试也可能标记文件。[POSIX mmap 语义](https://man7.org/linux/man-pages/man3/mmap.3p.html)

带有直接发布调用的旧 ELF 保留先前的复制行为。要持有文件引用，请使用当前库重新构建应用程序。

`posix_madvise(address, length, advice)`接受`POSIX_MADV_NORMAL`、`RANDOM`、`SEQUENTIAL`、`WILLNEED`和`DONTNEED`。微内核检查指定范围的所有页，包括带有`PROT_NONE`的页和 EOF 之后的文件页。地址必须页对齐。长度为零时，检查对齐和选择器。如果范围落入空洞或溢出地址空间，返回`ENOMEM`。页目前是预先分配的，因此这些提示不会改变页、访问权限和文件数据。C 函数直接返回错误号并保留`errno`。[Rust API](src/vm.rs) · [C ABI](include/sys/mman.h) · [客户机检查](src/bin/vm-probe.rs) · [POSIX posix_madvise](https://man7.org/linux/man-pages/man3/posix_madvise.3p.html)

`mlock()`和`munlock()`适用于与字节范围相交的所有页。`mlockall(MCL_CURRENT)`锁定当前映射，`MCL_FUTURE`启用对新映射的锁定。`munlockall()`移除这两个设置。这些调用可从[<sys/mman.h>](include/sys/mman.h)和 Rust 模块`dcpu32_user::vm`使用。`sysconf()`报告对两种变体的支持。

客户机的可用页已在 RAM 中。微内核为每个虚拟映射存储一个锁。同一物理页的两个映射具有独立的锁状态。`fork()`和`exec()`以干净的锁状态开始。`msync(MS_INVALIDATE)`在与锁定页相交时返回`EBUSY`。对于带空洞的范围，`mlock()`和`munlock()`返回`ENOMEM`，当尝试锁定超出文件末尾的页时，`mlock()`返回`EAGAIN`。[微内核记账](../kernel/src/dcpu32/memory/anonymous/locks.rs) · [客户机检查](tests/memory-lock.c)

<a id="именованная-общая-память-posix"></a>

<a id="posix-named-shared-memory"></a>

### POSIX 命名共享内存

在 C 中，包含 `<fcntl.h>` 和 `<sys/mman.h>`。在 Rust 中，使用 `dcpu32_user::{shm_open, shm_unlink, ftruncate}` 以及 `dcpu32_user::vm` 中的函数。第一个进程创建 `shm_open("/example", O_CREAT | O_EXCL | O_RDWR, 0600)` 并通过 `ftruncate(fd, 4096)` 设置大小。第二个进程通过 `shm_open` 打开相同的名称。两个进程都用 `MAP_SHARED` 调用 `mmap`，并看到彼此的写入。

名称以`/`开头，包含一个最长255字节的单一组件。POSIX 服务检查所有者、模式和`umask`。使用`O_CREAT | O_EXCL`创建是原子的。每个获得的描述符都有`FD_CLOEXEC`。`shm_unlink`立即为新对象释放名称。旧对象的描述符和映射保留其页，直到最后一个引用被移除。一个工作 pthread 可以取消链接名称并在其下创建新对象，而另一个线程正在使用前一个对象的映射。

在启动 9P 配置中，服务在首次访问时挂载`shm`导出。它使用与`/tmp`相同的 tmpfs 池，共享限制为16个文件和每个文件64 KiB。导出名称可通过共享内存 API 获得。常规`/tmp`路径有自己的根。对象存储在 RAM 中直到重启。`sysconf(_SC_SHARED_MEMORY_OBJECTS)`返回支持版本。

`make -C os check`在两种配置中运行客户机检查。[客户机测试](src/bin/probes/named_memory.rs) · [POSIX shm_open](https://pubs.opengroup.org/onlinepubs/9699919799/functions/shm_open.html) · [POSIX shm_unlink](https://pubs.opengroup.org/onlinepubs/9699919799/functions/shm_unlink.html)

<a id="безымянные-семафоры-posix"></a>

<a id="posix-unnamed-semaphores"></a>

### POSIX 无名信号量

在 Rust 中，从 `dcpu32_user::semaphore` 创建 `Semaphore::new(0)`。一个进程调用 `wait()`，另一个调用 `post()`。在 C 中，包含 `<semaphore.h>` 并通过 `sem_init` 初始化 `sem_t`。对于进程间交换，将信号量放在可写的 `MAP_SHARED` 映射中，并在 C 中传递非零的 `pshared`。在对象被其他进程使用之前，先初始化一次。

当值为零时，`sem_trywait`返回`EAGAIN`。`sem_timedwait`接受根据`CLOCK_REALTIME`的绝对截止时间，`sem_clockwait`也支持`CLOCK_MONOTONIC`。如果有效截止时间落在微内核时钟范围之外，等待使用最后可表示的瞬间。截止时间到期产生`ETIMEDOUT`，等待期间被拦截的信号产生`EINTR`。`sem_wait`、`sem_timedwait`和`sem_clockwait`在获取可用令牌之前检查取消，并可在队列中被取消。计数器最多存储`SEM_VALUE_MAX`个令牌。`sem_post`上的溢出产生`EOVERFLOW`。

无竞争时，SDK 通过 CAS 更改计数器。在零时，微内核在单个陷阱中检查字并注册等待。具有不同虚拟地址的别名使用共享物理地址。第一次等待后，`sem_post`在陷阱中将令牌传递给选定的等待者，如果队列为空则递增计数器。微内核考虑`SCHED_FIFO`和`SCHED_RR`的当前优先级，在优先级相等时选择等待更久的一个。客户机测试通过`shm_open`创建共享映射，包括启动 9P 配置。[Rust SDK](src/semaphore.rs) · [微内核](../kernel/src/scheduler/word_wait.rs) · [客户机测试](src/bin/semaphore-probe.rs) · [POSIX sem_post](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sem_post.html)

<a id="именованные-семафоры-posix"></a>

<a id="posix-named-semaphores"></a>

### POSIX 命名信号量

当同一进程的不同 pthread 重复`sem_open`时，库返回相同的地址并计入每个打开的引用。在`sem_unlink`之后，以相同名称创建会产生单独的信号量。打开的引用仍然控制旧对象的计数器。[客户机检查](src/bin/probes/named_semaphores.rs)

第一个进程创建 `NamedSemaphore::open(b"/ready", O_CREAT | O_EXCL, 0o600, 0)`，第二个打开 `NamedSemaphore::open(b"/ready", 0, 0, 0)`。一个调用 `wait()`，另一个调用 `post()`。Rust 在值被丢弃时释放引用。C 通过 `<semaphore.h>` 提供 `sem_open`、`sem_close`、`sem_unlink` 和 `SEM_FAILED`。[Rust API](src/semaphore/named.rs) · [C API](include/semaphore.h)

对同一对象的重复打开在进程中返回相同的地址，并需要相应数量的关闭。`fork`继承打开的引用。`sem_unlink`立即释放名称，打开的引用继续使用旧计数器工作。以相同名称的新创建获得单独的对象。所有者和模式考虑有效标识符和`umask`。使用`O_CREAT | O_EXCL`的创建在进程之间是原子的，第一个映射失败会回滚创建。

名称以`/`开头，包含一个最长255字节的单一组件。`sem` 导出独立于 `shm` 和 `/tmp` 的文件，为 256 个信号量各预留一个内存页。`sysconf(_SC_SEM_NSEMS_MAX)` 返回 256，`_SC_SEM_VALUE_MAX` 返回计数器上限。使用旧版 libc 链接的程序仍采用原有的每进程上限 16 或 32。[通过 9P 路由](../9p.zh-Hans.md#загрузочное-пространство-имён) · [客户机测试](src/bin/probes/named_semaphores.rs)

<a id="динамическая-память"></a>

<a id="dynamic-memory"></a>

### 动态内存

`<stdlib.h>`提供`malloc`、`calloc`、`realloc`、`reallocarray`、`aligned_alloc`、`posix_memalign`和`free`。失败的`realloc`保留先前的块。成功的零大小分配返回一个可传递给`free`的指针。释放的相邻块会被合并。保留一个最大16 KiB 的空闲区域用于重复的小分配；其余完全释放的区域返回给内核。

客户机 Rust `no_std` 二进制文件可以通过声明 `#[global_allocator] static HEAP: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;` 来使用 `alloc`。一个进程的线程使用共享的 C 和 Rust 堆。在正常的 `fork` 期间，libc 等待当前堆操作完成，并在复制地址空间时持有互斥锁。已注册的 `pthread_atfork` 处理程序可以分配和释放内存。[分配器](src/allocator.rs) · [使用 Vec 的客户机示例](src/bin/heap-probe.rs)

`asprintf`分配结果字符串，而`getline`和`getdelim`增长调用代码传递的缓冲区。对于第一次读取，传递变量`char *line = 0`和`size_t capacity = 0`的地址。通过`free(line)`释放结果缓冲区。`getline`和`getdelim`的返回包含读取分隔符；长度`asprintf`不包含终止零。[stdio 头文件](include/stdio.h) · [读取记录](src/ffi/stdio/line.rs) · [带分配的格式化](src/ffi/stdio/print.rs)

<a id="потоки-каталогов-в-c"></a>

<a id="directory-streams-in-c"></a>

### C 中的目录流

调用`opendir("/tmp")`，通过`readdir`读取记录，最后调用`closedir`结束。在读取之前，设置`errno = 0`以区分目录结束和错误。`fdopendir`接受从其当前位置打开的打开描述符，成功时将所有权转移给流。`dirfd`允许获取此描述符，例如用于相对`openat`。

该流通过 POSIX 服务分批读取记录，在 9P 配置文件中该服务发送 `Treaddir`。在 tmpfs 中，实际的目录读取会更新 `atime`，包括在未返回记录的情况下到达末尾时。从缓冲区返回记录 `DIR` 会保留标记。该服务将目录位置作为不透明的 64 位值传递给库。XSI 调用 `telldir` 和 `seekdir` 在同一流内保留位置，直到第一次 `rewinddir`，后者会重置缓冲区。C 程序可以用 `scandir` 筛选记录，并用 `alphasort` 按当前的 `LC_COLLATE` 区域设置排序。在 `scandir` 之后，通过 `free` 释放每条记录，然后释放向量本身。[Header](include/dirent.h) · [Streams](src/ffi/directory.rs) · [Guest test](src/bin/directory-probe.rs)

<a id="канонический-путь"></a>

<a id="canonical-path"></a>

### 规范路径

在工作线程 pthread 中，`realpath` 从进程的共享工作目录解析相对路径。模式 `realpath -E` 允许最后一个组件缺失，并检查父目录的搜索权限。[Guest check](src/bin/semaphore-probe.rs)

在 C 中，调用 `realpath("link/../file", NULL)` 并通过 `free` 释放结果，或从 `<limits.h>` 传入你自己的长度为 `PATH_MAX` 的数组。在 Rust 中，向 `dcpu32_user::realpath` 传入缓冲区。使用短缓冲区时，该函数返回 `ERANGE`。成功时，切片包含不带终止零的名称。

POSIX 服务从工作目录或根目录解析组件，在处理 `..` 之前检查搜索权限，并通过文件层（包括 9P）展开链接。最终条目必须存在，末尾斜杠要求是目录。结果在单次 IPC 交换中返回，不改变工作目录。[Rust client](src/client.rs) · [Service](src/server.rs) · [Name traversal](src/pathname.rs) · [Guest test](src/bin/directory-probe.rs)

`PATH_MAX` 等于 1024 字节，包括终止零。在 `/tmp` 中，组件名称最多可容纳 255 字节。重命名目录时，会检查组件名称。如果后代的完整路径长度超过 `PATH_MAX`，可以通过目录描述符访问它。如果完整路径无法放入可用缓冲区，`getcwd` 仍会返回错误。[Guest test](src/bin/tmpfs-probe.rs)

<a id="окружение-процесса-в-c"></a>

<a id="process-environment-in-c"></a>

### C 中的进程环境

`setenv("PATH", "/bin:/usr/bin", 1)` 将字符串复制到当前环境中。如果变量已设置，第三个参数中的零会保留先前的值。`unsetenv` 移除该名称，`putenv` 将传入的形如 `NAME=value` 的字符串包含在向量 `environ` 中。它必须在被移除或替换之前保持可访问。更改其字节会立即更改环境。带单个名称的 `putenv` 变体会移除该变量。

来自 `getenv` 的指针可能在下次环境更改时失效。如果应用程序将自己的向量赋给 `environ`，请传入一个以 `NULL` 结尾的指针数组，并允许 libc 更改其元素。`execv` 和 `execvp` 将当前的 `environ` 传递给新程序。`posix_spawnp` 使用当前的 `PATH` 搜索可执行文件，新程序的环境取自显式的 `envp`。参数和环境总大小的限制在启动新程序时应用。[Header](include/stdlib.h) · [Implementation](src/ffi/environment.rs) · [Guest check](src/bin/exec-search-probe.rs)

如果在映像启动时真实和有效 UID 匹配且真实和有效 GID 匹配，`secure_getenv` 会返回一个值。POSIX 服务在成功的 `execve` 或 `fexecve` 之后记住结果，并且 `fork` 会继承它。例如，以 set-ID 启动的程序在放弃特权后继续收到 `NULL`。如果无法查询服务，该函数也会返回 `NULL`，保留 `errno`。[Identifier snapshot](src/credentials.rs) · [Guest check](src/bin/exec-target.rs) · [POSIX secure_getenv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/secure_getenv.html)

<a id="идентификация-системы"></a>

<a id="system-identification"></a>

### 系统标识

在 Rust 中，调用 `dcpu32_user::utsname::uname()` 并读取 `machine()` 或结果的其他字段。在 C 中，包含 `<sys/utsname.h>` 并将 `struct utsname` 的地址传递给 `uname()`。成功时，C 函数返回 0 并保留 `errno`。所有五个字段都包含以 NUL 结尾的字符串。

数据属于正在运行的微内核。`sysname` 等于 `DCPU-32`，`machine` 等于 `dcpu32`，而 `nodename` 当前具有固定名称 `dcpu32`。`release` 字段包含 major.minor 对，`version` 字段包含完整的内核包版本。[Rust API](src/utsname.rs) · [C header](include/sys/utsname.h) · [Microkernel ABI](../README.zh-Hans.md#abi-загрузочного-образа) · [POSIX uname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/uname.html)

`gethostname` 从与 `uname` 相同的来源返回节点名称。在 C 中，包含 `<unistd.h>`；在 Rust 中，调用 `dcpu32_user::utsname::gethostname(&mut buffer)`。短缓冲区接收名称的初始字节，仅当名称之后有空间时才写入 NUL。大小为零时缓冲区保持不变。对于保证终止的缓冲区，分配 `HOST_NAME_MAX + 1` 字节。限制可通过 `sysconf(_SC_HOST_NAME_MAX)` 获得。[POSIX gethostname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/gethostname.html) · [Guest check](src/bin/file-probe.rs)

`gethostid()` 返回一个 32 位的客户机标识符。对于你自己的 ID，在映像根目录中添加一个包含四个小端字节的常规文件 `/etc/hostid`。该文件必须由 UID 0 拥有，并防止组和其他用户写入。如果没有合适的文件，则使用 FNV-1a 从节点名称计算 ID。在 Rust 中，调用 `dcpu32_user::utsname::gethostid()` 返回 `u32`。[Implementation](src/utsname.rs) · [POSIX gethostid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/gethostid.html)

<a id="пределы-системы"></a>

<a id="system-limits"></a>

### 系统限制

在 C 中，包含 `<unistd.h>` 并调用 `sysconf(_SC_OPEN_MAX)`。在 Rust 中，使用 `dcpu32_user::config::sysconf(SC_OPEN_MAX)`，从同一模块导入 `SC_OPEN_MAX`。在两种情况下，都会返回当前进程的文件描述符软限制。已知参数但没有可用值时，例如 `_SC_V8_LP64_OFF64`，会产生 `-1`，同时在 Rust 中保留 `errno` 或 `Ok(None)`。未知编号会产生 `EINVAL`。[C header](include/unistd.h) · [Implementation](src/config.rs) · [POSIX sysconf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sysconf.html)

C 中的 `getrlimit(RLIMIT_NOFILE, &limit)` 和 `setrlimit(RLIMIT_NOFILE, &limit)` 使用 `<sys/resource.h>`。在 Rust 中，它们可在 `dcpu32_user::resource` 中使用。软限制定义了从零到但不包括限制的编号范围。降低限制时，已打开的描述符继续工作。两个限制的初始值都是 32。有效 UID 为 0 的进程可以在表的容量范围内提高硬限制。子进程在 `fork` 时继承两个值，而 `exec` 会保留它们。POSIX 服务在两种文件配置文件中应用这些规则。[Descriptor table](src/descriptors.rs) · [Guest test](src/bin/file-probe.rs)

`RLIMIT_CPU` 限制用户时间和系统时间之和（以秒为单位）。两个限制的初始值都是 `RLIM_INFINITY`。达到软限制时，内核为设定值排队一次 `SIGXCPU`。达到硬限制时，内核排队 `SIGKILL`，如果两个限制在一个时间片内都达到，则首先投递该信号。降低限制会考虑已使用的时间。`fork` 继承限制并从零开始子进程的时间计数，`exec` 保留限制和累积时间。[Guest test](src/bin/clock-probe.rs)

`RLIMIT_FSIZE` 限制常规文件的大小（以字节为单位）。默认情况下两个限制都是 `RLIM_INFINITY`。`write`、`pwrite` 和 `writev` 写入适合软限制范围内的那部分数据。如果非零写入连一个字节都放不下，POSIX 服务返回 `EFBIG` 并发送 `SIGXFSZ`。超过限制时，`truncate(path, length)` 和 `ftruncate(fd, length)` 返回相同的错误并保留先前的大小和偏移量。限制在 `fork` 时继承，在 `exec` 时保留。[Guest test](src/bin/probes/file_size.rs) · [POSIX getrlimit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getrlimit.html) · [POSIX truncate](https://pubs.opengroup.org/onlinepubs/9799919799/functions/truncate.html)

`RLIMIT_AS` 限制地址空间（以字节为单位）。内核计入映射的用户页，包括程序映像、栈以及使用 `PROT_NONE` 的映射。超过软限制时，增长的 `mmap` 和在 `malloc` 中分配新页会返回 `ENOMEM`。降低限制会保留映射，通过 `MAP_FIXED` 替换页只消耗增加量。`fork` 继承限制。在 `exec` 时，内核完整检查新映像的大小，包括初始栈和参数。失败的 `exec` 会保留旧地址空间。[Guest test](src/bin/vm-probe.rs) · [POSIX getrlimit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getrlimit.html)

`_SC_ARG_MAX` 根据 [Program replacement](#замена-программы) 一节中的核算规则返回 5128 字节。`_SC_CHILD_MAX` 返回 25。在 `fork` 上，内核统计具有相同真实 UID 的进程，包括父进程和状态仍在等待 `waitpid` 的子进程。系统服务占用 32 任务的共享表中的槽位。创建进程时达到限制会产生 `EAGAIN`。请求 `_SC_VERSION` 和 `_SC_XOPEN_VERSION` 当前返回 `-1`。[Guest argument check](src/bin/exec-search-probe.rs) · [Guest descriptor check](src/bin/file-probe.rs) · [POSIX limits.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/limits.h.html)

`sysconf(_SC_SPAWN)` 和 `sysconf(_SC_MESSAGE_PASSING)` 返回 `202405`。`sysconf(_SC_MQ_PRIO_MAX)` 返回 32，因此消息优先级范围为 0 到 31。`getconf` 也可以查询这些值。

`dcpu32_user::config::confstr(CS_PATH)` 返回 `/bin:/usr/bin`，在通过 `execvp` 和 `posix_spawnp` 搜索程序且未指定 `PATH` 时使用同一路径。C 调用 `confstr(_CS_PATH, NULL, 0)` 返回包含终止 NUL 的长度。若缓冲区过短，结果被截断并以 NUL 终止，而返回的长度仍为完整长度。尚未加入客户机配置文件的编译标志选择器返回 0，同时保留 `errno`。未知选择器产生 `EINVAL`。[C 声明](include/unistd.h) · [POSIX confstr](https://pubs.opengroup.org/onlinepubs/9799919799/functions/confstr.html)

<a id="ограничения-пути-и-дескриптора"></a>

<a id="path-and-descriptor-limits"></a>

### 路径和描述符限制

在工作 pthread 中，`pathconf`、`fpathconf`、`statvfs` 和 `fstatvfs` 可用。例如，线程可以从目录描述符获知名称限制，并在打开的文件被删除后检查卷何时释放了空间。[Guest check](src/bin/semaphore-probe.rs)

在 Rust 中使用 `dcpu32_user::config::{pathconf, fpathconf}`，在 C 中使用 `<unistd.h>`。POSIX 服务使用调用进程的权限解析路径，或使用打开描述符的对象。`NAME_MAX` 取自本地卷的限制，或取自 9P 服务器上的 `Tstatfs`。例如，`pathconf("/tmp", _PC_NAME_MAX)` 返回 255。`PIPE_BUF` 可用于管道、FIFO 和目录。`MAX_CANON`、`MAX_INPUT` 和 `VDISABLE` 可通过控制台描述符获得。

`getconf TEXTDOMAIN_MAX каталог` 和请求 `_PC_TEXTDOMAIN_MAX` 返回域名 `gettext` 的最大长度（以字节为单位）。服务从目录的 `NAME_MAX` 中减去后缀 `.mo` 的长度。在 tmpfs 上限制为 252 字节，在 USTAR 上为 97。[POSIX.1-2024 limits.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/limits.h.html)

`getconf POSIX_ALLOC_SIZE_MIN файл` 和请求 `_PC_ALLOC_SIZE_MIN` 返回常规文件数据的分配粒度。在 tmpfs 上为 65536 字节，在 USTAR 中为 512 字节，在 exFAT 上为服务器通过 `Tstatfs` 发布的簇大小。该请求也适用于为读取而打开的描述符。[POSIX.1-2024 pathconf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fpathconf.html)

对于常规文件，`_PC_REC_MIN_XFER_SIZE` 和 `_PC_REC_INCR_XFER_SIZE` 返回卷的粒度，受单个 POSIX 请求的缓冲区大小限制。`_PC_REC_MAX_XFER_SIZE` 返回适合该缓冲区的步长的最大倍数。`_PC_REC_XFER_ALIGN` 建议页对齐，以便完整请求的缓冲区适合单个页内。例如，`getconf POSIX_REC_MAX_XFER_SIZE файл` 在 tmpfs 和 USTAR 上返回 4096 字节。[POSIX.1-2024 limits.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/limits.h.html)

选择器 `_PC_PATH_MAX`、`_PC_CHOWN_RESTRICTED`、`_PC_NO_TRUNC` 和 `_PC_2_SYMLINKS` 描述 POSIX 服务的规则。对不支持选项的请求 `_PC_ASYNC_IO` 在 Rust 中返回 `Ok(None)`，在 C 中返回 `-1` 且不修改 `errno`。未知选择器或不适用于对象类型的请求返回 `EINVAL`。

`getconf SYMLINK_MAX /tmp` 显示链接目标限制（以字节为单位，不含 NUL）。对于 tmpfs 目录，`LINK_MAX` 考虑可能的子目录数量，对于常规文件则受卷上条目数量限制。USTAR 返回 1。对于 exFAT 和 TexFAT，`pathconf` 和 `fpathconf` 返回共享硬链接限制 2 147 483 647。当添加链接会超过此限制时，文件服务器返回 `EMLINK`。

`FILESIZEBITS` 报告文件限制的有符号位宽。对于 tmpfs，这是 18 位，最大为 65536 字节。对于 exFAT，位宽根据卷上簇数设定的上限计算。`_POSIX_TIMESTAMP_RESOLUTION` 返回纳秒。对于 tmpfs，这是 1，对于 USTAR 为 1000000000，对于 exFAT 为基于最粗访问时间戳的 2000000000。这些值反映当前卷的边界，包括超出 POSIX 要求的情况。[Request handling](src/config/path.rs) · [Guest checks](src/bin/file-probe.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fpathconf.html)

<a id="приоритет-процессов"></a>

<a id="process-priority"></a>

## 进程优先级

`<sched.h>` 中的 `sched_yield()` 主动把处理器让给下一个就绪任务。若没有其他就绪任务，调用会立即返回。在 Rust 中使用 `dcpu32_user::process::sched_yield`。该操作不会向定时器队列添加延迟。[客户机测试](src/bin/fork-probe.rs) · [POSIX sched_yield](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sched_yield.html)

`getpriority` 和 `setpriority` 在 C 中可通过 `<sys/resource.h>` 使用，而 `nice` 可通过 `<unistd.h>` 使用。在 Rust 中，这三个函数都在 `dcpu32_user::resource` 中。选择器 `PRIO_PROCESS`、`PRIO_PGRP` 和 `PRIO_USER` 分别选择进程、进程组或有效 UID。标识符 0 表示当前进程、其进程组或其有效 UID。对于多个进程，`getpriority` 返回最低的 nice 值。在 C 中，在调用 `getpriority` 或 `nice` 之前将 `errno` 清零，以便将 `-1` 的成功结果与错误区分开来。[POSIX getpriority](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getpriority.html) · [POSIX nice](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nice.html)

nice 值从 0 开始，并受 −20 到 19 的范围限制。较小的数字给出更长的时间片。有效 UID 为 0 的进程可以降低 nice，而普通进程可以为其有效 UID 与其真实或有效 UID 匹配的目标提高 nice。`fork` 继承 nice，`exec` 保留它。时间片为 2400 到 18000 微秒，最近的定时器截止时间可能会缩短它。[Process selection rules](../kernel/src/scheduler/process.rs) · [Quantum calculation](../kernel/src/scheduler/clock.rs) · [Guest test](src/bin/clock-probe.rs)

DCPU-32 扩展 `resource::adjust_priority` 支持 `renice`。它接受显式标识符，包括 UID 0，并将该量加到每个进程的当前 nice 值上。对于普通调用者，其真实或保存的 UID 必须与目标进程的保存 UID 匹配。内核在第一次更改之前检查所有选定进程的权限。[renice command](../programs/README.zh-Hans.md#измерение-времени-команды) · [Kernel ABI](../README.zh-Hans.md)

<a id="состояние-процессов"></a>

<a id="process-state"></a>

## 进程状态

`dcpu32_user::process::snapshot(&mut rows)` 返回活动进程和已终止但尚未回收进程的快照。内核最多返回 32 个条目。有效 UID 为 0 的进程可以看到所有 POSIX 进程。在其他情况下，观察者的有效 UID 必须与被观察进程的真实或有效 UID 匹配。具有专用 IPC 地址的服务任务不包含在 POSIX 进程列表中。

`comm` 从最后一次成功 `exec` 的 `argv[0]` 中最多存储 32 字节。`fork` 继承该名称，从映像启动时使用输入 ELF 文件的名称。快照包含进程、组和会话标识符，实际和有效 UID 与 GID，状态，控制终端标志，nice 值，生存时间和 CPU 时间。POSIX 服务在确认调用时传递凭据。在 `exec` 上，内核将它们与进程映像一起发布。在首次写入之前检查缓冲区。[入口 ABI](../abi/src/process.rs) · [快照规则](../kernel/src/scheduler/process.rs) · [ps 实用程序](../programs/src/bin/ps.rs)

`dcpu32_user::process::snapshot_with_memory(&mut rows)` 还会填充 `virtual_kib`。以 KiB 为单位的大小包括所有已映射的用户页，包括带有 `PROT_NONE` 的页。对于终止后没有地址空间的进程，大小为零。普通的 `snapshot` 跳过页表遍历。[内核记账](../kernel/src/dcpu32/memory.rs) · [客户机测试](src/bin/vm-probe.rs)

`dcpu32_user::process::snapshot_with_start_time(&mut rows)` 返回自 Unix 纪元起的微秒数 `started_realtime_us`。内核在启动初始任务时以及发生 `fork` 时记录该时间。后续的 `exec` 和系统时钟调整会保留该时间戳。启动时间格式跳过页表遍历。

`dcpu32_user::process::snapshot_long(&mut rows)` 返回创建时间、内存大小和带有标志及等待类别的 `detail`。长条目包含 96 字节的启动时间格式，然后是以 KiB 为单位的 32 位虚拟内存大小、一个标志字节、一个类别字节和两个零字节。`WaitChannel` 区分 IPC、延迟的服务回复、UART、子进程的终止或状态变化、定时器、信号和作业停止。[代码和标志](../abi/src/process.rs)

<a id="дескрипторы-и-исполняемый-образ-в-procfs"></a>

<a id="descriptors-and-executable-image-in-procfs"></a>

### procfs 中的描述符和可执行镜像

`/proc/self/fd` 列出调用线程已占用的描述符。`readlink` 显示文件名以及删除后的后缀 ` (deleted)`。`open` 重新检查对对象的访问权限。对于常规文件，它创建一个带有自身位置的新打开描述。`/proc/<pid>/exe` 在成功的 `execve` 或 `fexecve` 之后出现，并持有可执行文件。在模拟器启动时直接加载到内存的镜像在第一次从文件系统执行 `exec` 后获得引用。客户机脚本使用命令 `make -C os linux-proc-check` 启动。[POSIX 服务](src/server/proc_links.rs) · [客户机检查](src/bin/linux-proc-probe.rs)

<a id="маршруты-через-af_netlink"></a>

<a id="routes-via-af_netlink"></a>

### 通过 AF_NETLINK 的路由

应用程序打开 `socket(AF_NETLINK, SOCK_RAW, NETLINK_ROUTE)`，使用 `nl_pid = 0` 向内核地址发送请求，并通过 `recvfrom` 读取回复。`SOCK_DGRAM` 也可用。请求 `RTM_GETLINK`、`RTM_GETADDR` 和 `RTM_GETROUTE` 配合 `NLM_F_DUMP` 列出以太网接口、其 IPv4/IPv6 地址和路由。多部分回复的最后一条消息类型为 `NLMSG_DONE`。要请求到特定地址的路由，请传递 `RTA_DST`。

POSIX 服务在更改路由或地址时检查调用线程的 `CAP_NET_ADMIN`。网络服务器将 `RTM_NEWADDR`、`RTM_DELADDR`、`RTM_NEWROUTE` 和 `RTM_DELROUTE` 应用到工作 smoltcp 表。带有 `NLM_F_ACK` 标志的更改结果以 `NLMSG_ERROR` 消息到达，成功时代码为零，出错时为负 errno。

该配置文件支持主路由表、经由可达网关的单播路由以及每个数据报一个请求。在存在活动 TCP 监听器时更改地址集会返回 `EBUSY`；更改已分配地址的前缀长度可用。Netlink 自身的多播组尚不可用。客户机示例使用命令 `make -C os linux-netlink-check` 启动。[客户机代码](../net/examples/network-route-probe.rs) · [网络服务器中的处理程序](../net/src/ninep/route.rs)
