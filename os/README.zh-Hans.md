[English](README.md) · [Русский](README.ru.md) · 简体中文 · [日本語](README.ja.md)

<a id="гостевая-ос-dcpu-32"></a>

<a id="dcpu-32-guest-os"></a>

# 微内核和操作系统

主要开发平台为 ARM64。在仓库根目录运行 `make -C os` 构建 QEMU 镜像，或运行 `make -C os arm64-check` 执行测试并启动。[ARM64 配置](arch/arm64/README.md) · [架构](architecture.md)

## DCPU-32 模拟器

这里是微内核及其启动的程序所在之处。模拟器执行 DCPU-32 指令。在开发者机器上，一个单独的工具将内核、应用程序和服务的 ELF 汇编成启动映像。处理器从物理地址 0 开始并将控制权转移给客户机内核。

9P2000.L 被选为操作系统文件空间的基础。原版命令 `make -C os shell` 启动带有隔离文件服务器的 shell。POSIX 服务通过 9P 挂载归档根 `/` 和可变 `/tmp`。`shell-9p` 启动相同的配置文件。[基于 9P 的操作系统架构](9p.zh-Hans.md)

`make -C os exfat-image` 配置文件挂载 exFAT 根。`make -C os exfat-check` 检查客户机 POSIX 操作、映像持久性和重启后的读取。[使用 exFAT 卷启动](9p.zh-Hans.md#корень-exfat)

`make -C os graphics` 命令启动一个客户机 GDI 示例，带有琥珀色 Hercules SDL3 监视器。应用程序绘制到内存中，并通过 POSIX 和 9P 将帧发送到单独的视频驱动程序。[API、启动配置文件和像素验证](gdi.zh-Hans.md)

`make -C os user-window` 命令在相同的 GDI 和 Hercules 之上启动一个 USER 窗口子系统示例。[窗口管理和输入验证](win-user.zh-Hans.md)

<a id="первый-запуск"></a>

<a id="first-launch"></a>

## 首次启动

首先根据 [DCPU-32 的 rustc 说明](../tools/rustc-dcpu32/README.zh-Hans.md) 构建原生编译器。构建映像需要相同的 LLVM 23.1.6、GNU Make、Cargo 以及在仓库中构建的 LLVM 模块。从项目根目录运行

```sh
export LLVM_CONFIG=llvm-config-23
make -C os shell
```

在 shell 提示符下，创建一个临时文件并用归档程序 `cat` 读取它。

```sh
printf '%s\n' ready >/tmp/status
cat /tmp/status
exit
```

Cargo 将客户机产物存储在 `target/os` 中。正常构建仅选择所需的 POSIX 命令和服务器。对于图形客户端和 Hercules 服务器，Make 在单独调用中调用 Cargo 函数 `graphics`。对于 `bc`、`compress`、`uncompress` 和 `zcat`，Make 在单独调用中调用 `text-extras`。exFAT 服务器和格式化程序使用 `exfat`。对于主机模拟器，SDL3 缓存存储在 `target/sdl3` 中，终端配置文件使用 `target`。

完成的 shell 文件保留在 `target/os` 中。要再次运行，请使用

```sh
target/release/dcpu32 run target/os/shell-9p.bin 18446744073709551615 --ram-mib 16 \
    --console --disk-ro target/os/shell.ustar
```

`make -C os shell-direct` 启动带有直接归档读取的比较配置文件。`make -C os run` 启动单独的微内核检查。它输出 `microkernel: init`、`EBADF ok` 和 `console: stopped` 并保存映像 `target/os/system.bin`。

原版 `shell.ustar` 包含文件 `/etc/passwd` 和 `/etc/group`，其中条目 `root` 对应 UID 和 GID 0。在 shell 中，`id` 显示名称。启动配置文件传递 `HOME=/root`，因此 `cd` 和 `cd ~root` 打开 `/root`。归档根可用于读取。对于写入，使用 `/tmp`。`make -C os shell-check` 构建模拟器、两个映像和归档，启动每个 shell，并比较客户机命令的输出。此检查也是 `make -C os check` 的一部分。[源文件](rootfs/etc) · [端到端检查](tests/shell-root.py)

在客户机 shell 中，`man ctags` 显示命令描述，`man -k 'source|terminal'` 搜索简短描述。参考从 `/usr/share/man/commands.tsv` 使用普通 POSIX 文件调用读取。输出到终端时，页面通过 `PAGER` 命令或通过 `/bin/more` 传递。目录包含第一组页面。[命令目录](rootfs/usr/share/man/commands.tsv) · [man 程序](programs/src/bin/man.rs) · [客户机检查](tests/man.py)

<a id="как-найти-нужный-код"></a>

<a id="how-to-find-the-right-code"></a>

## 如何找到正确的代码

| 目录 | 其中要更改的内容 |
|---|---|
| [image/](image/src/main.rs) | 在主机上准备启动映像。该工具使用共享 ELF 加载器，并将内核、页表、栈和初始任务描述符放入 RAM。|
| [abi/](abi/src/lib.rs) | 启动块格式以及内核、映像和用户服务器的共享常量。|
| [arch/dcpu32/](arch/dcpu32/entry.s) | 复位后的第一条指令、陷阱入口及其返回。这里切换硬件寄存器，包括页表根。|
| [kernel/](kernel/src/scheduler.rs) | 任务状态、调度、消息传递和唤醒条件。[Rust 入口点](kernel/src/dcpu32/main.rs) 将这些规则连接到处理器代码。|
| [user/](user/src/lib.rs) | 客户端函数、请求格式、终端规程和文件读取。[Rust 和 C 的接口](user/README.zh-Hans.md) 描述了头文件、静态库和磁盘挂载。可运行进程位于 [bin/](user/src/bin)。|
| [user/src/filesystem.rs](user/src/filesystem.rs) | 文件命名空间。归档根由 [archive.rs](user/src/archive.rs) 提供，`/tmp` 中的更改由 [tmpfs.rs](user/src/tmpfs.rs) 执行。|
| [user/src/ninep/](user/src/ninep.rs) | 9P2000.L 帧、会话状态和归档导出。主机测试直接调用处理程序。|
| [programs/](programs/README.zh-Hans.md) | 作为普通进程启动的 shell 和实用程序。这里是 `sh`、`cat`、`wc` 和 `unlink`、它们的入口点以及通过通道进行命令验证所在之处。|
| [rootfs/](rootfs/etc) | 用于原版 shell 磁盘的 `/etc` 的源文件。打包规则在 [Makefile](Makefile) 中。|
| [tests/](tests/boot.py) | 在真实模拟器执行路径上对完成的映像和用户隔离进行端到端检查。|
| [net/](net/src/ethernet.rs) | 用于用户 TCP/IP 栈的 PIO 以太网适配器。|

<a id="гостевой-tcp"></a>

<a id="guest-tcp"></a>

## 客户机 TCP

`make -C os tcp-check` 构建单独的 [网络进程](net/examples/tcp-echo.rs) 并通过 `os-image --network DRIVER.elf` 启动它。构建器仅将此进程映射以太网页，并具有读写权限。该进程通过单调时钟轮询设备，并在 `10.77.0.2:8080` 上服务 IPv4/TCP。客户机客户端在同一任务中通过 9P2000.L 消息进行，并通过 TCP 返回数据。[端到端测试](tests/tcp.py) 检查会话访问权限、ARP、校验和以及由单个监听器接受的两个 TCP 连接。两个流在监听器关闭后继续工作。

[TCP 导出](net/src/ninep.rs) 在打开 `tcp/clone` 时分配一个会话，并在读取控制 fid 时返回其编号。`tcp/N/ctl` 中的 `bind IPv4!PORT` 命令保留本地地址和端口。地址 `0.0.0.0` 将选择留给接口，端口 `0` 分配一个空闲的临时端口。`tcp/N/local` 和 `tcp/N/remote` 各返回六个字节。前四个包含 IPv4 地址，后两个包含网络字节序的端口。对于已接受的连接，即使监听器绑定到 `0.0.0.0`，本地地址也是具体的。连接建立前的远程地址返回 `ENOTCONN`。对于传出连接，向 `tcp/N/ctl` 写入 `connect IPv4!PORT`。要接受连接，写入 `listen PORT BACKLOG`。用 `O_RDWR` 打开 `tcp/N/accept` 会提取最旧的连接并返回新会话的控制 fid。如果队列为空，操作返回 `EAGAIN`。当有连接可接受时，`tcp/N/status` 中的监听器状态从 `listen` 变为 `listen-ready`。`tcp/N/data` 传输流，`hangup` 命令终止它。关闭监听器的最后一个 fid 会释放队列。已接受的连接保留自己的 fid。

池中共有四个 TCP 套接字，包括监听器、待处理和已接受的连接。队列深度限制在 1 到 3 的范围内，并受可用套接字限制。`announce PORT` 保留单连接模式。标准 POSIX 服务在使用 `--network-service` 启动时通过此导出打开流式 `AF_INET` 套接字。应用程序可以绑定套接字、启用监听、接受传入连接并获取其地址。阻塞的 `accept()` 等待时不占用对网络服务的请求。如果复制地址失败，连接仍可供下一次调用使用。[连接接受检查](tests/network-accept.py) 传出的 `connect()` 等待 TCP 握手，或对于非阻塞套接字返回 `EINPROGRESS`。失败后，`SO_ERROR` 返回一次错误。文件 `tcp/N/connect-result` 以 `u32` 小端格式返回单个 errno 代码。`ENOTCONN` 表示尚未有传出连接，`EINPROGRESS` 表示等待握手，零表示连接成功。其他值保留失败原因。IPv4 描述符通过 `read()`、`write()`、`readv()`、`writev()`、`send()` 和 `recv()` 传输数据。POSIX 服务为共享套接字描述保留一个 `data`-fid 打开。如果复制数据到应用程序内存失败，数据会保留以供下一次读取。`poll()` 和 `select()` 通过 `tcp/N/events` 以 16 位小端掩码获取当前状态。POSIX 服务还考虑复制失败后遗留的已保存字节和连接。传入的 FIN 使读取就绪以获取 EOF，同时保持相反的写入方向打开。`shutdown()` 向 `tcp/N/ctl` 写入 `shutdown read`、`shutdown write` 或 `shutdown both`。关闭读取会丢弃 POSIX 服务和 TCP 会话中保存的数据，后续读取返回 EOF。关闭写入会在已接受发送的字节之后发送 FIN，并保持读取可用。该状态适用于同一套接字的所有描述符。`sendmsg()` 和 `recvmsg()` 通过同一个 `data`-fid 传输 TCP 字节。微内核检查 `iovec` 的列表，POSIX 服务在 `MSG_WAITALL` 保留单个超时。保留的控制数据缓冲区与接收字节兼容；通过 IPv4 发送 `SCM_RIGHTS` 返回 `EOPNOTSUPP`。[客户机数据交换检查](tests/network-stream.py) [客户机传出 TCP 检查](tests/network-connect.py) [客户机 POSIX API 检查](tests/network-posix.py) [以太网 PIO](../docs/platform.zh-Hans.md#ethernet-pio) · [9P 中的职责划分](9p.zh-Hans.md#диалект-и-границы)

`os-image --network-service network-server` 启动 [9P 网络服务](net/src/bin/network-server.rs)，具有自己的地址空间以及以太网和随机数源的私有映射。启动模拟器时，使用 `--ethernet LOCAL_ADDR PEER_ADDR` 参数启用设备。服务通过 IPC 从 POSIX 中介接收帧，并在单调超时到期时服务网络设备。[IPC 检查](tests/network-ipc.py) 加载单独的应用程序和测试 POSIX 中介，通过 9P 打开 TCP 会话，并验证应用程序直接访问被拒绝。

网络服务的一个周期处理最多八个传入帧，并执行最多八次传出处理。服务交替以哪个方向开始周期。在单个发送槽的情况下，这既给对传入帧的立即响应，也给已排队的数据提供了机会。在一批帧之后，服务更新 TCP 会话状态并返回接收 9P 请求。[轮询实现](net/src/ninep.rs)

<a id="гостевой-udp"></a>

<a id="guest-udp"></a>

## 客户机 UDP

带有 `--network-service` 的网络服务在同一 9P 树中与 TCP 一起发布 UDP。用 `O_RDWR` 打开 `udp/clone` 会分配四个会话之一并返回控制 fid。从其中读取会话编号。`udp/N/ctl` 中的 `bind IPv4!PORT` 命令绑定地址和端口。地址 `0.0.0.0` 接受任何本地地址的帧，零端口从临时范围中选择。未绑定会话的首次发送也会分配一个临时端口。`udp/N/local` 返回四字节地址和两字节网络字节序端口。`udp/N/events` 返回 16 位小端就绪掩码。

偏移为零的`udp/N/data`操作传输单个数据包。写入时前六个字节包含目的地址，读取时包含发送方地址。其余字节包含0到1472字节的载荷。空队列返回`EAGAIN`。过短的读取缓冲区返回`EMSGSIZE`并将数据包保留在队列中。POSIX服务通过9P接收整个数据包并保持它直到成功复制。客户机应用程序可以访问`AF_INET/SOCK_DGRAM`套接字，支持`bind()`、`sendto()`、`recvfrom()`、`sendmsg()`、`recvmsg()`以及`poll()`/`select()`。空数据报保留发送方地址。`MSG_PEEK`保留整个数据包，`MSG_TRUNC`允许请求原始长度。在Rust中，使用`sendto_ipv4()`、`recvfrom_ipv4()`、`sendmsg_to_ipv4()`和`recvmsg_from_ipv4()`。POSIX中间服务总共为TCP和UDP最多打开四个网络描述。

UDP`connect()`将`connect IPv4!PORT`写入`udp/N/ctl`，必要时分配本地端口并选择源地址。`udp/N/remote`返回选定的对端。常规的`send()`、`write()`、`writev()`和`sendmsg()`使用此地址。`sendto()`中的显式赋值仅适用于一次发送。网络服务在接收时只接受来自选定地址和端口的数据报。当对端改变时，在`MSG_PEEK`之后保存的来自先前地址的数据包会被丢弃。`connect(AF_UNSPEC)`发送`disconnect`并移除过滤器，同时保留本地绑定。[POSIX UDP客户机检查](tests/network-udp.py) [通过IPC的TCP和UDP端到端测试](tests/network-ipc.py)

<a id="ipv6-в-сетевой-службе"></a>

<a id="ipv6-in-the-network-service"></a>

### 网络服务中的IPv6

`tcp6`导出提供POSIX`AF_INET6`流套接字。它使用与`tcp`相同的四个TCP会话池，每个协议族独立绑定端口。文件`local`和`remote`返回16字节的IPv6地址和两字节的网络序端口。这些套接字支持在配置的以太网接口上进行传入和传出连接。[TCP IPv6客户机检查](tests/network-tcp6.py)

文件`reuseaddr`在会话`tcp`、`tcp6`、`udp`和`udp6`中包含一个值为`SO_REUSEADDR`的字节。默认值为零。对于TCP，服务器在`bind`处检查绑定重叠，并在`listen`处再次检查，已接受的会话继承监听器的设置。对于UDP，在传递数据报时会考虑重新绑定。[UDP接收方选择](user/README.zh-Hans.md#датаграммы-ipv6)

标准网络服务为接口`eth0`分配静态地址`fd77::2/64`和`fe80::2/64`以及索引1。它响应针对这两个地址的邻居发现请求。绑定到`::`且使用默认设置的IPv6 TCP监听器通过单个队列接受两个IPv6地址上的连接，并且可以与同一端口上的IPv4监听器同时运行。如果在绑定前向`tcp6/N/v6only`写入零，该监听器还通过同一队列接受IPv4地址`10.77.0.2`上的连接。该文件包含一个字节，0或1。9P文件`interfaces`包含一个四字节小端索引和16字节的名称，以NUL结尾。POSIX服务使用此文件来枚举和验证接口索引。

`udp6`导出使用与`udp`相同的四个会话池。会话通过`udp6/clone`打开，命令`bind ::!8081`和`connect fd77::1!32000`使用`адрес!порт`语法。会话标识符仅在其所属协议族的树中可用。

文件`udp6/N/local`、`remote`和`data`使用18字节前缀。它包含16字节的IPv6地址和两个字节的网络序端口。在前缀之后，`data`包含最多1452字节（IPv6）或最多1472字节（IPv4），由地址`::ffff:a.b.c.d`表示。文件`udp6/N/v6only`产生一个字节，0或1。默认值为1。在绑定前写入零可在单个会话中启用IPv4和IPv6。网络服务在队列之间分发数据报时会考虑地址族、地址和目的端口。文件`broadcast`在会话`udp`和`udp6`中包含一个值为`SO_BROADCAST`的字节。写入一可启用向广播IPv4地址发送。[POSIX数据报套接字](user/README.zh-Hans.md#датаграммы-ipv6) · [9P客户机检查](tests/network-ipc.py)

<a id="каталог-процессов-proc"></a>

<a id="process-directory-proc"></a>

## 进程目录/proc

运行`make -C os shell`并执行`ps`，然后执行`cat /proc/1/status`。数字1表示标准镜像的shell的PID。exFAT配置文件还会挂载`/proc`，包括当磁盘挂载在根目录之下时。

该目录包含调用应用程序可见的数字PID。在每个PID目录中，文件`status`以只读方式可用。它产生行`Name`、`State`、`Pid`、`PPid`、`Pgid`、`Sid`、`Uid`、`Gid`和`Nice`。`Uid`和`Gid`各包含两个数字，即真实和有效标识符。状态编码为：`R`表示可运行进程，`S`表示等待中的进程，`T`表示已停止的进程，`Z`表示僵尸进程。名称中的控制字节和非ASCII字节通过`?`符号传达。

POSIX服务向文件服务器发送9P请求。[进程导出](user/src/ninep/boot/proc.rs)从[微内核快照](kernel/src/scheduler/process.rs)形成文本。可见性规则与`ps`一致：UID0可以看到所有用户进程，其他用户只能看到真实或有效UID匹配的进程。打开的描述符在读取和元数据请求时会重新检查。进程终止并被回收后，其文件无法再打开，通过剩余描述符的操作返回`ENOENT`。每次读取都会获取新快照，因此分部分读取时值可能变化。

`make -C os check`通过标准IPC和9P运行[客户机检查](user/src/bin/archive-posix-probe.rs)。它检查读取和列出、在打开描述符的情况下更改UID，以及任务槽被重用后旧PID的无效性。

<a id="как-строка-попадает-на-экран"></a>

<a id="how-a-line-reaches-the-screen"></a>

## 一行如何到达屏幕

1. [init](user/src/bin/init.rs)调用`write(1, bytes)`。数字1表示该进程的标准输出。
2. 客户端库将描述符和字节打包到寄存器中并执行`SYS`。在系统调用时，处理器进入内核模式。
3. 内核保存客户机的寄存器，将请求传递给服务器并阻塞客户机直到响应。服务器有自己的栈和自己的页表。
4. [POSIX服务](user/src/bin/platform/posix.rs)验证描述符并向本地9P终端导出发送`Twrite`。该导出将字节传递给虚拟UART。应用程序收到写入的字节数或错误码。

要检查，请运行`make -C os check`。一个单独的测试进程尝试直接向UART写入一个字节。该测试检查硬件异常码、设备地址以及服务器后续的执行。主镜像正常终止客户机。另一项检查传递硬件滴答，抢占两个任务并验证恢复的寄存器和地址空间。定时器量子为模型时间的10毫秒。

<a id="как-запускается-новая-программа"></a>

<a id="how-a-new-program-is-started"></a>

## 新程序如何启动

[客户机示例](user/src/bin/spawn-probe.rs)从[用户库](user/src/spawn.rs)调用`posix_spawnp`。子进程应用属性和描述符操作，然后通过`execve`将路径传递给POSIX服务。在9P配置文件中，服务解析路径并从9P服务器读取ELF。微内核在新的物理页中准备新映像，然后将进程切换到该映像。出错时，当前映像继续运行。`make -C os check`在两个配置文件上运行此场景。[Rust示例和C规则](user/README.zh-Hans.md#запуск-дочернего-процесса) · [程序查找和脚本启动](user/README.zh-Hans.md#поиск-программы-и-запуск-сценария) · [C程序入口](user/README.zh-Hans.md#запуск-c-программы)

<a id="несколько-приложений-в-образе"></a>

<a id="multiple-applications-in-one-image"></a>

## 一个镜像中的多个应用程序

`os-image KERNEL.elf CLIENT.elf SERVER.elf OUTPUT.bin [CLIENT.elf ...]`实用程序最多接受七个应用程序和一个POSIX服务器。额外的ELF在输出文件之后指定。每个进程有自己的栈和页表。服务器为每个客户机创建一个描述符表，包含标准流0、1和2。

在配置文件参数之后、额外ELF之前，`--arg VALUE`和`--env NAME=VALUE`可以重复。该实用程序从第一个客户机ELF的名称形成`argv[0]`，并将其参数和显式指定的环境放入私有启动块。微内核在第一个客户机的寄存器A中传递块地址。对于不带这些参数的启动，协议使用A = 0。[启动块格式](../docs/abi.zh-Hans.md#6-начало-исполнения) · [镜像实用程序](image/src/main.rs) · [环境继承检查](tests/boot-arguments.py)

端到端测试加载同一ELF的两个实例。两者都在各自的表中关闭stdout。一个因访问磁盘页而收到异常，之后另一个继续运行。服务器一次处理一个请求。当它等待当前请求的输入时，其他客户机的请求在队列中等待。[双客户机测试](tests/multi-client.py)

<a id="как-приложение-запускает-другую-программу"></a>

<a id="how-an-application-launches-another-program"></a>

## 应用程序如何启动另一个程序

[客户机示例](user/src/bin/exec-probe.rs)使用文件名、参数和环境调用`execve`。[POSIX服务器](user/src/server.rs)找到文件并检查执行权限。[内核加载器](kernel/src/dcpu32/exec.rs)验证ELF并组装启动块。[调度器](kernel/src/scheduler.rs)在服务器成功响应后切换地址空间，[新程序](user/src/bin/exec-target.rs)读取启动块。`make -C os check`为DCPU-32构建两个程序并在模拟器上运行此场景。

<a id="как-процессы-передают-данные-через-канал"></a>

<a id="how-processes-pass-data-through-a-pipe"></a>

## 进程如何通过管道传递数据

[管道示例](user/src/bin/pipe-probe.rs)调用`pipe`，创建子进程并通过`dup2`重定向它们的stdout。[描述符表](user/src/descriptors.rs)存储对两端的引用。[管道队列](user/src/pipe.rs)存储字节，[请求处理器](user/src/server/pipe_io.rs)从IPC消息组装记录并恢复延迟的读取或写入。内核管理对响应的等待，并在进程终止时通知服务器。[模拟器检查](tests/pipe.py)

<a id="как-процесс-ждёт-по-таймеру"></a>

<a id="how-a-process-waits-on-a-timer"></a>

## 进程如何在定时器上等待

[示例](user/src/bin/clock-probe.rs)通过[库](user/src/time.rs)调用`nanosleep`。[板级驱动](kernel/src/dcpu32/interrupts.rs)读取微秒计数器，[调度器](kernel/src/scheduler/clock.rs)将进程从执行中移除，直到指定的截止时间。如果没有剩余要运行的内容，内核在`WFI`中等待中断。定时器在最近的截止时间唤醒它。捕获的信号可以提前将睡眠进程移至就绪状态。`make -C os check`在模拟器中使用两种文件配置文件检查此场景。[Rust和C接口](user/README.zh-Hans.md#часы-posix-и-ожидание)

<a id="abi-загрузочного-образа"></a>

<a id="boot-image-abi"></a>

## 启动镜像ABI

在物理RAM的地址`0x1000`处，有记录，每条为三个32位小端字。记录字段为页表根、入口地址和用户栈顶。记录数存储在地址`0x1060`处，第一个空闲物理地址在`0x1064`处，启动服务集在`0x1068`处。从`0x106c`开始，存储输入ELF文件的名称，每条记录32字节。第一条记录属于PID为1的客户机，第二条属于PID为2的POSIX服务。当服务集为零时，它接收UART和PIO磁盘页，额外的客户机获得从3到8的PID。服务集的位0为归档服务器分配PID3并向其传递PIO磁盘页。每个ELF获得自己的物理帧。内核栈占用`[0x300000, 0x310000)`。[共享ABI常量](abi/src/lib.rs) · [ISA和MMU](../docs/isa.zh-Hans.md) · [平台](../docs/platform.zh-Hans.md)

| EX 于 SYS | 操作 | 寄存器 |
|---|---|---|
| 0 | 终止当前进程 | A包含退出状态。微内核移除该进程的所有任务并向父进程按PID报告单一状态。|
| 1 | 调用服务器并等待响应 | A指定端点。B、C、X、Y包含四个请求字。|
| 2 | 接收请求 | 内核在A中返回发送方ID，在B、C、X、Y中返回消息。|
| 3 | 回复等待中的客户机 | A指定接收方。B、C、X、Y包含响应。|
| 4 | 等待UART中断 | 服务器在处理请求期间可用。内核在等待期间启用UART线路。|
| 5 | 准备子进程 | 服务器在A中指定当前请求的客户机PID。内核将结果存储在B中。子进程在服务器成功响应后才被允许执行。|
| 6 | 等待子进程 | A根据`waitpid`的规则选择一个PID、一个组或所有子进程。B指定`WNOHANG`、`WUNTRACED`和`WCONTINUED`的组合。成功时，B包含PID，C包含状态。出错时，B包含错误码。|
| 7 | 准备新的客户机镜像 | POSIX服务器可用于当前请求。A包含客户机PID。B和C指定ELF的地址和长度，X和Y指定服务器内存中字符串块的地址和长度。|
| 8 | 延迟响应 | POSIX服务器在A中指定当前请求的客户机PID。内核让客户机保持阻塞并允许服务器接收下一个请求。B中的标志1指定无论`SA_RESTART`如何都由信号处理器中断。|
| 9 | 接收请求或内核事件 | 类似于操作2，但针对内核事件。在A = 0的响应中，寄存器B包含PID，C指定事件。0表示进程终止，1表示因信号取消延迟的IPC，2表示UART就绪。在请求中，B中的位0在等待期间启用UART IRQ。位1在C/X中指定绝对单调截止时间，响应为4。位4在Y/A中按`CLOCK_REALTIME`添加绝对截止时间，响应为8。截止时间以微秒为单位。网络服务可使用B = 2和A/Y = 0的单调截止时间等待。如果截止时间与队列同时发生，则先发出请求。|
| 10 | 带写入缓冲区调用服务器 | A包含服务器PID。B和C作为请求字传递，X指定客户机内存中的目的地址，Y指定从1到4096的大小。服务器收到Y和零而不是X。|
| 11 | 写入客户机的缓冲区 | 用于具有写权限的当前请求，以及 POSIX 服务中具有相同权限的延迟请求。A 传递客户机 PID，B 传递服务器端的源地址，C 传递字节数。内核在首次写入前验证所有受影响的页。一次成功传输后，服务器以通常方式回复。|
| 12 | 调用带有读取缓冲区的服务器 | A 包含服务器 PID。B 和 C 作为请求字传递，X 指定客户机内存中的源地址，Y 指定从 1 到 4096 的大小。服务器收到 Y 和零而不是 X。|
| 13 | 读取客户机的缓冲区 | 仅用于操作为 12 的当前请求。A 传递客户机 PID，B 传递服务器端的目标地址，C 传递字节数。内核验证读取源和写入目标。|
| 14 | 获取 PGID | A 传递进程 PID，或为当前进程传递 0。PGID 在 B 中返回。|
| 15 | 更改 PGID | A 包含 PID，B 包含 PGID。零分别选择当前进程和所选进程的 PID。|
| 16 | 获取 SID | A 传递进程 PID，或为当前进程传递 0。SID 在 B 中返回。|
| 17 | 创建会话 | 新会话的 SID 在 B 中返回。|
| 18 | 获取父 PID | 父 PID 在 B 中返回。|
| 19 | 获取或设置处理程序 | A 包含信号编号。B 指定动作，或为读取指定 `0xffffffff`。C 包含掩码，X 包含标志，Y 包含从处理程序返回的地址。先前的设置在 B、C、X 中返回。|
| 20 | 读取或更改掩码 | A 指定对掩码的操作，B — 信号集，C — 更改标志。先前的掩码在 B 中返回。|
| 21 | 获取待处理信号 | 被阻塞的待处理信号集在 B 中返回。|
| 22 | 向自身发送信号 | 信号编号在 A 中传递。|
| 23 | 从处理程序返回 | 内核恢复当前进程保存的寄存器和掩码。|
| 24 | 带信号回复客户机 | 可供 POSIX 服务器用于当前或延迟请求。A 指定客户机 PID。B、C 和 X 携带回复，Y 指定信号。内核在客户机返回前将信号排队。|
| 25 | 在单个缓冲区中交换请求和回复 | 对于应用程序，A 包含 POSIX 服务的 PID，B — 操作，C — 请求前缀的长度。对于 POSIX 服务对文件服务器的调用，A 包含文件服务器的 PID，B — 请求长度。X 包含对服务隐藏的地址，Y — 容量。POSIX 服务与文件服务器之间通信的容量限制为 4120 字节，对于其他调用 — 4096 字节。服务器通过操作 13 读取一次确切的请求长度，然后可以通过操作 11 写入一次回复。在操作 3 的回复中，B 包含错误码，C — 结果大小。地址 `0x80000000` 仅允许 POSIX 服务使用，并从启动配置中选择网络服务器。在投递时，内核将活动 POSIX 请求的客户机 PID 或零替换到 C 中。如果 POSIX 服务在 C 中传递了值 `0xffffffff`，内核使用服务自身的 PID。这允许服务由多个文件描述符或进程共享的 9P fid。|
| 26 | 向进程发送信号 | A 包含有符号 PID 或组选择器。B 包含信号编号。当 B = 0 时，内核检查存在性和权限。|
| 106 | 向其组的其他进程发送信号 | B 包含信号编号。内核应用与操作 26 相同的权限检查，并排除调用线程的进程。|
| 27 | 带 UID 回复客户机 | 仅用于对 POSIX 服务器的当前请求。A 指定客户机 PID。B、C 和 X 传递真实、有效和保存的 UID，Y 保留为值 0。内核在客户机返回或准备好的映像启动前更新 UID。|
| 28 | 确认取消 | POSIX 服务器在取消延迟操作且无新副作用后调用。A 包含客户机 PID。内核唤醒客户机以投递信号或根据取消请求终止线程。|
| 29 | 读取或更改控制台前台组 | 仅 POSIX 服务器用于当前请求。A 包含客户机 PID，B 指定 0 用于读取，或指定目标 PGID。内核验证会话。读取时，B 返回 PGID，C — 控制控制台的 SID。|
| 30 | 从控制台发送信号 | 仅 POSIX 服务器。寄存器 B 指定 `SIGINT`、`SIGQUIT`、`SIGTSTP` 或 `SIGWINCH`。零表示 `SIGINT`。内核将信号发送到控制会话的前台组。|
| 33 | 读取单调时钟 | 微秒计数的低字和高字（64 位）在 B 和 C 中返回。|
| 34 | 将进程挂起直到截止时间 | A 指定模式（0 表示持续时间，1 表示单调截止时间，2 表示日历截止时间）。B 和 C 指定微秒计数的低字和高字。中断时，B 包含 `EINTR`，C 和 X 包含相对等待的剩余部分。|
| 35 | 读取日历时钟 | Unix 微秒计数的低字和高字在 B 和 C 中返回。|
| 36 | 设置日历时钟 | B 和 C 接受 Unix 微秒计数的低字和高字。需要有效 UID 0。调度器重新计算绝对日历等待。|
| 37 | 等待信号处理程序 | A 等于 0 以使用当前掩码等待，或等于 1 以使用 B 中的临时掩码。从处理程序返回会恢复原始掩码并以 `EINTR` 结束等待。|
| 38 | 接受被阻塞的信号 | A 包含信号集。在 B 中返回信号编号并将其从待处理集中移除。库在遇到外来处理程序后重复调用。|
| 39 | 调度 `SIGALRM` | A 指定以秒为单位的持续时间。零取消截止时间。B 返回先前的剩余时间，向上舍入到秒。|
| 40 | 与 POSIX 服务的可中断交换 | 类似于与 POSIX 服务的缓冲区交换，但 A 中带有临时信号掩码。返回时恢复原始掩码。如果信号处理程序在临时掩码下运行，交换以 `EINTR` 结束。|
| 41 | 通过缓冲区列表写入的请求 | A等于POSIX服务的PID。B和C传递请求。X指向由两个32位字组成的对数组`(адрес, длина)`。Y包含从1到16的对数。服务在Y中接收总长度。|
| 42 | 按缓冲区列表进行读请求 | 格式相同。内核允许向 POSIX 服务复制。对于这两种操作，寄存器 Y 的位 31 选择带显式偏移的形式。X 随后指向 12 字节，其中包含 64 位偏移和以小端序表示的 32 位对数组地址。位 30 在数组开头添加一对，超出指定的主对数。前缀包含在总长度中，并与其他缓冲区一起检查。|
| 43 | 映射匿名内存 | A 指定地址或提示，B — 以字节为单位的长度，C — 权限，X — 标志。成功时，B 包含映射地址。|
| 44 | 取消映射 | A 和 B 指定起始和长度。|
| 45 | 更改映射权限 | A 和 B 指定起始和长度，C 包含新权限。|
| 46 | 获取处理器时间 | A 包含自启动以来的滴答数。B 和 C 返回调用进程的用户时间和系统时间，X 和 Y — 子进程的累计时间。|
| 47 | 获取子进程事件 | A 包含 ID，B — 标志，C — 选择器类型 `waitid`。成功时，B、C、X 和 Y 包含 PID、代码 `CLD_*`、完整状态和真实 UID。使用 `WNOHANG` 且无事件时，四个寄存器均为零。出错时，B 包含错误码。|
| 48 | 读取或设置备用信号栈 | A 等于 0 表示查询，或等于 1 表示更改。B、C 和 X 指定地址、大小和标志。成功时，这些寄存器包含先前状态。|
| 49 | 接受带数据的被阻塞信号 | A 包含掩码，B 和 C — 以微秒为单位的相对超时，X — 模式（0 无超时，1 有超时，2 无效超时）。成功时，B、C、X、Y 返回信号编号、原因码、PID 和真实 UID，A — 子进程状态或 `SI_QUEUE` 的值。|
| 50 | 向进程排队一个信号 | A 包含 PID，B — 信号编号，C — 32 位 `union sigval`。编号为零时检查进程是否存在以及权限。|
| 51 | 创建进程定时器 | A 指定时钟，B — 通知方法，C — 信号编号，X — 通知值。B 返回标识符。|
| 52–56 | 管理定时器 | A 包含标识符。52 删除定时器。53 读取剩余时间和间隔。54 和 55 设置相对或绝对截止时间，在 B/C 中接受截止时间，在 X/Y 中接受间隔，并返回先前的值。56 在 B 中返回错过的到期次数。时间以微秒传递。|
| 57 | 获取 `setjmp` 的状态 | B 返回处理程序栈深度，C — 当前信号掩码。|
| 58 | 恢复 `longjmp` 的状态 | A 指向由 11 个字组成的缓冲区。B 包含恢复调用的结果，零被替换为一。内核恢复寄存器和处理程序状态，直到下一次信号投递。[缓冲区格式](user/src/ffi/jump.s) |
| 59 | 获取精确的处理器时间 | A 等于 0 表示当前进程，或等于 −1 表示状态已被收集的已终止子进程。B/C 和 X/Y 以微秒为单位返回用户时间和系统时间，低字在前。|
| 60–61 | 读取或更改 CPU 限制 | B 和 C 包含以秒为单位的软限制和硬限制。数字 `0xffffffff` 表示无限制。|
| 62–63 | 读取或更改地址空间限制 | B 和 C 包含以字节为单位的软限制和硬限制。数字 `0xffffffff` 表示无限制。|
| 64–66 | 读取或更改 nice 值 | 在 64 和 65 中，寄存器 A 包含选择器 `PRIO_*`，B — 标识符。在 65 中，寄存器 C 包含新值。在 66 中，寄存器 B 包含当前进程的增量。操作 64 和 66 在 B 中返回有符号结果。|
| 67 | 按给定增量更改每个所选进程的 nice 值 | A 包含选择器 `PRIO_*`，B — 显式标识符，C — 有符号增量。`PRIO_USER` 按保存的 UID 选择。|
| 68 | 快照可见进程的状态 | A 指向可写缓冲区，B 指定以记录为单位的容量，最多 32。输入 C 选择格式。格式 0 占用 80 字节。格式 1 添加真实和有效 GID，占用 88 字节。对于格式 1，格式 2 添加以 KiB 为单位的虚拟内存大小（92 字节），格式 3 — 自 Unix 纪元以来以微秒为单位的进程创建时间（96 字节）。格式 4 扩展格式 3，添加以 KiB 为单位的内存大小、标志和等待代码（104 字节）。成功时，B 包含记录数，C 包含格式 1–4 的记录大小。如果容量不足，缓冲区被保留并返回 `EOVERFLOW`。[记录格式](abi/src/process.rs) |
| 69 | 带 UID 和 GID 回复客户机 | 仅用于对 POSIX 服务器的当前请求。A 指定客户机 PID，B 指向服务器内存中的五个 32 位小端字。这些字包含真实、有效和保存的 UID，然后是真实和有效 GID。内核在确认调用或准备好的映像启动时更新标识符。|
| 70 | 读取原始程序参数 | A 包含 PID，B — 缓冲区地址，C — 其大小。B 返回写入的字节数，最多 256。参数以 NUL 分隔，最后一个参数可能被截断。环境不包含在缓冲区中。|
| 79 | 读取待回写的文件范围 | 仅 POSIX 服务器。B 包含映射引用号，C、X 和 Y 等于零。回复 B/C 包含起始和排除末端的对齐文件偏移。该请求不确认保留。[映射 ABI](abi/src/vm.rs) |
| 80 | 读取当前向量请求的偏移 | 仅 POSIX 服务器。A 包含当前客户机的 PID，B 等于 1 表示写入客户机的缓冲区，或等于 0 表示从其中读取。C、X 和 Y 等于零。回复 B/C 包含保存偏移的低半部分和高半部分。|
| 83 | 读取运行系统的标识符 | A指向调用进程内存中的325字节。内核按顺序`sysname`、`nodename`、`release`、`version`、`machine`返回五个65字节的字符串，包括终止NUL和零填充。如果缓冲区的任何部分不可写，调用返回`EFAULT`而不修改缓冲区。[记录格式](abi/src/utsname.rs) |
| 84 | 检查内存使用提示 | A 包含对齐地址，B — 长度（字节），C — 值 `POSIX_MADV_*`。内核检查调用进程的映射。允许空范围。缺少映射或范围溢出产生 `ENOMEM`。[映射 ABI](abi/src/vm.rs) |
| 85 | 读取进程的 CPU 时钟 | A 包含带槽位代号的完整 PID，或为零表示调用者。B/C 返回用户和系统微秒之和的低字和高字，X — 完整 PID。内核检查调用者读取该进程信息的权限。[CPU 记账](kernel/src/scheduler/accounting.rs) |
| 86 | 映射共享匿名页 | 仅限当前客户机的 POSIX 服务器。A 指定客户机 PID，B — 服务器内存中页面的地址，C — 长度，为页大小的倍数，X — 目标地址或为零由内核选择，Y — `PROT_READ` 或 `PROT_READ \| PROT_WRITE`。目标范围必须空闲。|
| 87 | 取消映射共享匿名页 | 仅限当前客户机的 POSIX 服务器。A 指定客户机 PID，B — 地址，C — 长度，为页大小的倍数。X 和 Y 等于零。内核在取消映射前检查范围内的每一页。|
| 90 | 预留或投递服务信号 | 仅限 POSIX 服务器。A 包含接收方 PID。B = 0 为信号预留槽位，B = 0xffffffff 取消预留。当信号编号在 B 中传递时，寄存器 C、X 和 Y 包含 `sigval`、发送方的 PID 和真实 UID。内核使用预留并以代码 `SI_MESGQ` 将信号排队给接收方。|
| 91 | 获取当前任务标识符 | B 返回任务标识符及槽位代号。互斥锁 `ERRORCHECK` 和 `RECURSIVE` 用它验证所有者。|
| 92 | 释放一个字并唤醒等待者 | A 包含可写内存中对齐字的地址，B — 期望值。内核比较该值，写入零，并通过共享操作 81 和 93 唤醒等待同一物理字的任务。不匹配时，返回 `EAGAIN` 且不写入或唤醒。|
| 93 | 释放一个字并开始等待 | A 指向客户机内存中的六个字。它们包含等待字的地址、要释放的字的地址和期望值、时钟和超时（微秒，作为两个 32 位字）。时钟选择器与操作 81 匹配。B = 1 为条件变量启用取消。在此模式下，释放地址为零保留递归互斥锁获取。`EINTR`、`ETIMEDOUT` 和 `ECANCELED` 表示请求的释放已经发生。|
| 94 | 获取当前进程的 PID | 无输入参数。B 包含调用任务所属进程的 PID。此调用由 Rust 和 C 中的 `getpid()` 提供。[进程 ABI](abi/src/process.rs) |
| 95 | 接收请求并获取发送方 PID | 参数和内核事件与 9 操作匹配。对于请求，EX 包含进程 PID，A 是用于回复的任务标识符，B/C/X/Y 是消息。对于事件，EX 和 A 为零。错误在 EX = −1 中返回。仅限 POSIX 服务器。[进程 ABI](abi/src/process.rs) |
| 96 | 向线程发送信号 | A 包含其自身进程的任务标识符，B 是信号编号。零检查任务是否存在。|
| 97 | 在客户机进程中创建任务 | 仅限有活动请求的 POSIX 服务。A 指定调用任务的标识符，B 是 U 模式下的入口地址，C 是对齐到 16 的栈上界，X 是参数，Y 中位 0 指定分离线程。位 8–15 包含内核在退出时释放的页数，包括保护页。映射结束于将 C 向上取整得到的页边界。零表示栈由应用程序自行处置。其余位保留。内核将客户机可写内存中的初始参数区和 TCB 清零。成功时客户机收到 C 中包含任务标识符的回复。出错时服务保留请求以回复客户机。|
| 98 | 终止工作线程 | POSIX 服务在 A 中传递活动请求的发送方标识符，在 B 中传递线程结果。进程的其他任务继续运行。如果没有存活邻居，内核在 C 中向客户机返回 `EXIT_LAST_THREAD`。库在最后一个线程的栈上调用 `exit(0)`。当初始线程退出时，其余线程保留进程 PID、地址空间和定时器。初始线程的退出值可通过 `pthread_join` 获取。|
| 99 | 等待线程 | A 指定其自身进程中线程的标识符。B 向一个等待者返回其 32 位结果。对已释放工作线程槽位的重复请求产生 `ESRCH`，对保留的初始线程记录产生 `EINVAL`。|
| 100 | 分离线程 | A 指定其自身进程中线程的标识符。已终止线程的结果立即释放，运行中线程的结果在退出时释放。如果结果已被等待或线程先前已分离，返回 `EINVAL`。|
| 107 | 等待信号量令牌 | A 包含要写入的信号量字的地址。C、X 和 Y 按 81 操作中的方式指定时钟和绝对截止时间。如果字的状态在等待注册前已改变，调用返回 `EAGAIN`。成功返回表示已获取一个令牌。|
| 108 | 投递信号量令牌 | A 包含字的地址，B — 带 `SEM_CONTENDED` 标志的期望值。内核比较该字，并在同一陷阱中将令牌传递给一个等待者或递增计数器。不匹配时返回 `EAGAIN`。[同步 ABI](abi/src/sync.rs) |
| 109 | 管理延迟线程取消 | B 为其自身进程中线程选择取消请求、状态变更或显式取消点。A 分别指定 TID、新状态或零。内核在取消点返回 `ECANCELED`，以便 libc 执行线程清理。[进程 ABI](abi/src/process.rs) |
| 116 | 使用临时信号掩码发送 POSIX 请求 | A 指定临时掩码，B/C/X/Y 将普通请求传递给 POSIX 服务。内核在服务处理请求前应用掩码，并在等待后恢复先前的掩码。如果服务已完成操作，客户机收到其结果。shell 使用此调用处理被 Ctrl+C 中断的读取。[请求 ABI](abi/src/lib.rs) |
| 117 | 读取最后一次日历时钟变更 | 如果存在变更，A 返回 1，B/C 和 X/Y 包含以 Unix 微秒表示的先前值和新值，低字在前。首次变更前所有五个寄存器为零。|

`ps -o args`显示保存在`exec`处的原始`argv`的前缀。请求看到的是读取时指定PID的映像。参数对进程本身、超级用户以及具有相同有效UID的进程可用，前提是目标的实际、有效和保存UID在启动时和读取时匹配，且其实际和有效GID相等。如果没有参数或没有访问权限，`ps`在方括号中显示命令名。[POSIX ps](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ps.html)

进入信号处理程序时，A 包含信号编号，L — 19 操作的返回过程地址。使用 `SA_SIGINFO` 标志时，B 和 C 还分别指向用户栈中的 `siginfo_t` 和 `ucontext_t`。这些对象分别占用 32 和 88 字节，并紧跟在为参数保留的 16 字节之后。内核为 23 操作保留自己的上下文副本。[调用约定](../docs/abi.zh-Hans.md#3-аргументы-результат-и-переменное-число-параметров)

对于同步异常，输入适配器传递 `CAUSE`、`BADADDR` 和保存的 PC。发生页错误时，内存适配器检查映射，包括带有 `PROT_NONE` 的页。调度器将异常类型传递给当前进程现有的信号投递机制。[内核入口](arch/dcpu32/entry.s) · [异常原因](../docs/isa.zh-Hans.md#6-точный-шаг-и-вход-в-ядро)

匿名私有页从共享 RAM 池分配，并属于进程页表。`[0x40000000, 0x60000000)` 范围在冷启动和 `exec` 时都为其保留。内核在修改表之前检查权限和页存在性，更新转换并使代码缓存失效。在 `fork` 时子进程获得映射的副本，`exec` 将进程切换到新的表根。在退出或确认 `exec` 时，调度器从任务上下文中移除对旧根的引用。当最后一个引用消失时，内存适配器将动态页返回池中。加载出错时，内核释放不完整映像的页。[ABI 契约](abi/src/vm.rs) · [用户页适配器](kernel/src/dcpu32/memory/anonymous.rs)

从 IPC 返回时，成功时寄存器 EX 为零，内核错误时为 `0xffffffff`。内核按到达顺序发出请求，并接受针对当前或延迟请求客户机的回复。PID 与槽位代号一起检查。9 操作在请求之前发出累积的退出事件。当服务器终止时，内核以错误唤醒所有等待的客户机。当客户机已终止且通知已发出时，接收操作返回错误。在成功回复中，服务器传递其错误码和结果。短消息在寄存器中携带数据。对于大回复，缓冲区长度传递给服务器，而其地址保留在内核中。一次性传输使用一个复制授权。向量授权复制连续块，最多 4 KiB，在首次写入前验证整个下一块，并保持到请求完成。从通道的延迟读取使用写入权限进入调用进程的缓冲区列表。[向量 IPC 权限](kernel/src/scheduler/vectors.rs) · [页验证与复制](kernel/src/dcpu32/memory.rs)

<a id="ввод-вывод-и-очереди"></a>

<a id="io-and-queues"></a>

## I/O 和队列

客户机应用程序通过 IPC 使用 `readv`、`writev`、`preadv` 和 `pwritev`。微内核检查对客户机页的访问权限，并保持缓冲区传输授权直到回复。在 9P 配置文件中，POSIX 服务检查文件描述符并通过文件服务器执行文件操作。[向量 IPC](kernel/src/scheduler/vectors.rs) · [Rust 接口](user/src/uio.rs)

延迟取消 `pthread_cancel` 在客户机 `read` 和 `readv` 中受支持。POSIX 服务撤回挂起的读取，并向内核确认缓冲区请求已释放。确认后，线程运行清理处理程序。已完成的读取可能返回数据，将取消请求保留到下一个取消点。[调度器](kernel/src/scheduler/cancellation.rs) · [读取验证](user/tests/pthread-cancel-read.c)

如果 `write` 或 `writev` 已传输部分数据，取消等待返回已写入的字节数。取消请求保持活动直到下一个取消点。在首次写入前取消时，POSIX 服务在清理线程之前丢弃挂起的请求。[写入验证](user/tests/pthread-cancel-write.c)

等待 `poll`、`ppoll`、`select` 和 `pselect` 属于调用线程。它们读取进程的共享文件描述符表。取消时，POSIX 服务仅撤回此线程的等待。对于 `ppoll` 和 `pselect`，微内核在清理处理程序之前恢复原始信号掩码。[就绪等待](user/src/server/poll.rs) · [客户机验证](user/tests/pthread-cancel-poll.c)

客户机 `open`、`openat` 和 `creat` 在入口检查延迟取消。如果打开 FIFO 等待第二端，POSIX 服务在终止线程之前释放持有的引用。文件描述符号仅在成功打开后出现在进程的共享表中。[打开取消验证](user/tests/pthread-cancel-open.c)

挂起的请求 `fcntl(F_SETLKW)`、`fcntl(F_OFD_SETLKW)` 和 `lockf(F_LOCK)` 属于调用线程，并持有对打开文件的引用。取消撤回请求并释放引用。已建立锁的所有者仍是进程或打开文件描述。[范围锁](user/src/server/locks.rs) · [客户机验证](user/tests/pthread-cancel-lock.c)

客户机 `mq_send`、`mq_receive` 及其带绝对截止时间的变体支持延迟取消。队列文件描述符由进程共享。等待、缓冲区和截止时间属于调用线程。取消时，POSIX 服务仅撤回其请求并释放对队列的引用。[队列服务](user/src/server/named_queues.rs) · [客户机验证](user/tests/pthread-cancel-mqueue.c)

当 POSIX 队列中出现消息或出现发送空间时，微内核确定具有最高当前优先级的等待者组。POSIX 服务从中选择等待时间最长的线程。队列内消息的优先级单独设置。[等待者优先级验证](user/tests/pthread-mq-priority.c)

客户机 `msgsnd` 和 `msgrcv` 支持延迟取消。在 System V 中，等待请求属于线程，而队列统计中的访问权限和 PID 属于进程。取消时，POSIX 服务在更改队列内容之前撤回请求。[System V 队列服务](user/src/server/message_queues.rs) · [客户机验证](user/tests/pthread-cancel-sysv.c)

健壮互斥锁 `PTHREAD_MUTEX_ROBUST` 在线程之间和进程共享内存中工作。微内核通过带槽位代号的线程标识符检查所有者，并在其终止后唤醒等待者。下一个所有者收到 `EOWNERDEAD`，恢复数据并调用 `pthread_mutex_consistent`。如果互斥锁在未恢复的情况下被释放，后续获取返回 `ENOTRECOVERABLE`。[互斥锁实现](user/src/pthread.rs) · [客户机验证](user/tests/pthread-robust.c)

对于使用普通文件的后台工作，客户机 Rust 代码将请求放入 `aio::submit` 队列。应用线程取出请求，并通过相同的向量 IPC 联系 POSIX 服务。服务持有打开文件的引用，直到请求完成；在标准配置中，该操作经过 9P。模拟器示例写入文件、关闭文件描述符、调用 `aio::wait` 并通过 `aio::take` 获取结果。它可以在带有 `file-probe` 程序和 ustar 卷的客户机镜像中运行。[工作线程](user/src/aio/worker.rs) · [示例](user/src/bin/file-probe.rs) · [启动脚本](tests/file-io.py)

PIO 磁盘设备按顺序完成命令。在 `FLUSH` 上，镜像适配器将相邻的已修改扇区分组，然后同步文件并释放写缓冲区。对于有多个独立请求在途的工作负载，Linux `io_uring` 值得评估。对于客户机队列，将需要验证吞吐量和延迟方面的收益，以及描述符权限、缓冲区生命周期、取消和完成顺序。[主机磁盘适配器](../crates/adapters/src/disk.rs) · [Linux io_uring](https://man7.org/linux/man-pages/man7/io_uring.7.html)

## Curses

客户机 libc 提供 `<curses.h>`，用于在 VT510 上实现文本界面。示例调用 `initscr()`，写入 `stdscr` 和另一个窗口，通过 `wnoutrefresh()` 合并它们，然后调用 `doupdate()`。更新通过 POSIX TTY 发送更改的单元格。`getch()` 读取一个按键，`endwin()` 恢复原始的 `termios` 设置。[C 示例](user/tests/curses.c) · [单元格模型](user/src/curses/screen.rs) · [libc 适配器](user/src/curses/tty.rs)

`make -C os curses-check`将C示例构建为客户机ELF，在9P配置文件中使用POSIX服务运行它，并通过9P验证terminfo加载、窗口更新、VT510键盘输入和终端恢复。构建后手动运行，请执行`target/release/dcpu32 run target/os/curses.bin 18446744073709551615 --ram-mib 16 --disk-ro target/os/curses.ustar --vt510`并在`READY`出现时按`q`。要在VT510窗口中显示，请构建`make -C os emulator-sdl`并使用`--sdl3`参数指定`target/sdl3/release/dcpu32`而不是`--vt510`。

当前 API 支持可打印 ASCII、基本 VT510 属性和独立窗口。在 `keypad()` 模式下，输入从 terminfo 文件描述中读取方向键、导航键和 F0–F63。内置 VT510 配置文件支持其普通和应用代码，包括 F1–F20。对于公共前缀，最长匹配获胜，超出部分保留在输入队列中。未知序列逐字节返回。`wtimeout()` 设置第一个字节的超时。转义序列的延续最多等待 100 毫秒每字节，`notimeout()` 移除此限制。`ungetch()` 将值返回到共享屏幕队列。要覆盖 X/Open Curses，宽字符以及一些窗口和屏幕接口仍然缺失。对单个屏幕的调用必须顺序执行。

`scrollok()` 启用窗口滚动。`wsetscrreg()` 设置区域的顶部和底部行（含端点）。在底部边界处换行或换行符会将其内容向上移动。`wscrl()` 将行向任一方向移动给定数量的位置，用空格填充空出的行并保持光标位置。区域外行的位置和内容保持不变。结果在屏幕刷新时可见。[窗口模型](user/src/curses/screen.rs) · [客户机验证](tests/curses.py)

宽 Curses 函数在客户机 POSIX 区域设置中工作。`setcchar()` 和 `getcchar()` 转换带属性的字符，`wadd_wch()` 和 `waddnwstr()` 像普通文本一样写入同一窗口，`win_wch()` 返回光标下的单元格。`wget_wch()` 对字符返回 `OK`，对功能键返回 `KEY_CODE_YES`。宽输入和窄输入使用共享队列。输出限于客户机区域设置的可打印 ASCII 和控制字符。多列字符和组合标记需要支持多字节区域设置和相应的单元格模型。[C 接口](user/include/curses.h) · [libc 适配器](user/src/curses/tty/wide.rs)

低级接口 `<term.h>` 加载编译的 terminfo 记录，使用 16 位或 32 位数字。`setupterm()` 根据参数中的名称或 `TERM` 查找记录，检查其边界，并发布 `cur_term`。`tigetflag()`、`tigetnum()` 和 `tigetstr()` 读取记录的标准能力。支持目录 `TERMINFO`、`$HOME/.terminfo`、`TERMINFO_DIRS`、`/usr/share/terminfo` 和 `/lib/terminfo`。对于 VT510，如果文件缺失，则有内置描述。系统根据名称的第一个字符及其十六进制代码查找目录。`tigetstr()` 返回的指针属于描述，在 `del_curterm()` 之前有效。目前此接口返回记录中的大小。活动 Curses 窗口的大小通过 POSIX TTY 确定。命名的 ncurses 扩展和哈希索引数据库仍不在当前加载器范围内。客户机测试检查两种格式、切换描述以及损坏记录上的失败。[C 接口](user/include/term.h) · [通过 POSIX 读取](user/src/curses/terminfo/ffi.rs)

`tparm()` 和 `tiparm()` 展开数字和字符串。`%s` 在考虑宽度和精度的情况下替换字符串，`%l` 返回其字节长度。对于来自已加载描述的 `pfkey`、`pfloc`、`pfx`、`pln` 和 `pfxl`，类型由能力契约确定。对于应用程序指定的格式，字符串参数由直接引用确定，例如 `%p2%s` 或 `%p2%l`。静态 terminfo 变量存储数字，而动态变量还可以存储字符串，直到调用结束。

`tputs()` 通过回调发送字节，并通过客户机时钟应用延迟 `$<…>`。`putp()` 将字符串输出到 stdout。客户机 C 测试从 9P 上的记录中获取 `cup` 和 `pfx`，检查参数替换和强制暂停。[客户机检查](user/tests/curses.c) · [格式化](user/src/curses/terminfo/parameter.rs)

`initscr()` 通过 `TERM` 加载描述，并将其与屏幕一起存储。渲染使用 `clear`、`cup` 以及此描述中可用的属性，键盘模式切换使用 `smkx` 和 `rmkx`。屏幕大小取自 POSIX TTY。加载错误或缺少 `clear` 或 `cup` 会在更改终端模式之前返回 `NULL`。更改低级 `cur_term` 会使屏幕选择的描述保持可用。客户机测试验证来自 9P 归档的绘图命令和非标准键盘序列。[渲染适配器](user/src/curses/tty.rs) · [命令检查](tests/curses.py)

<a id="цель-совместимости"></a>

<a id="compatibility-goal"></a>

## 兼容性目标

该项目的目标是 POSIX.1-2024 和 Single UNIX Specification 第 5 版，包括 C 语言和 XSI 接口、进程环境、shell、标准实用程序以及 X/Open Curses。兼容性的完整性迄今仅得到部分验证。

在 C11 和 XSI 配置下同时包含头文件时，客户机 libc 提供 Issue 8 索引中的 **86 个头文件（共 86 个）**和 **1,243 个接口名称（共 1,243 个）**。在检查识别出的 **1,181 个外部声明**中，客户机 libc 归档为每个声明提供了符号。宏和静态定义计入头文件检查。函数签名、客户机行为以及 shell 和实用程序的兼容性需要单独验证。支持的线程取消点见[ libc 文档](user/README.zh-Hans.md#создание-процесса-и-ожидание)。

要更新数字，请下载 [头文件索引](https://pubs.opengroup.org/onlinepubs/9799919799/idx/head.html) 和 [接口索引](https://pubs.opengroup.org/onlinepubs/9799919799/idx/functions.html)。从仓库根目录运行 `python3 scripts/posix-api-coverage.py head.html functions.html`。索引保留了一些历史名称：例如，[`asctime_r` 在问题 8 中被移除](https://pubs.opengroup.org/onlinepubs/9799919799/functions/asctime_r.html)。 `--clang` 指定 Clang 的路径。 使用 `--archive /path/to/libdcpu32c.a --nm /path/to/llvm-nm` 检查归档中的导出符号。`--missing` 列出缺失的接口名称和符号。归档缺少符号时，脚本返回非零退出状态。

客户端可以通过 `fork` 创建子进程，通过 `execve` 替换其程序，并通过 `waitpid` 获取状态。内核为子进程分配单独的地址空间。POSIX 服务器按有效 UID 和 GID 检查文件访问。在 `execve` 上，内核验证新的 ELF 并准备新空间，保留旧空间直到服务器确认。在转移控制之前，更新新映像的转换。[凭据和文件权限](user/README.zh-Hans.md#учётные-данные-и-права-файлов) · [映像替换测试](tests/exec.py)

还可使用 `getpid`、进程组和会话、管道 `pipe` 和 `pipe2`、可被信号中断的延迟输入等待，以及交互式 shell 中的作业控制。终端支持逐行输入、队列管理，以及为逐字节读取配置阈值和定时器。每个进程都有自己的工作目录，接口为 `chdir`、`fchdir` 和 `getcwd`。shell 在管道中运行静态程序。[Rust 和 C 接口](user/README.zh-Hans.md) · [启动 shell](programs/README.zh-Hans.md)

启动配置支持用于读取的 `ustar` 归档、临时写入 `/tmp`，以及通过 9P 持久写入 exFAT。完整配置仍然需要动态加载器、线程、`termios` 扩展、C 库、shell 和命令集。[9P 启动配置](9p.zh-Hans.md)
