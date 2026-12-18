[English](linux.md) · [Русский](linux.ru.md) · 简体中文 · [日本語](linux.ja.md)

<a id="дорожная-карта-внедрения-linuxisms-в-микроядерную-ос-с-9p"></a>

<a id="roadmap-for-introducing-linuxisms-into-a-microkernel-os-with-9p"></a>

# 在采用 9P 的微内核操作系统中引入 Linux 风格特性的路线图

客户机程序使用 DCPU-32 的 ILP32 ABI。Rust 中的 `dcpu32c` 库提供 C 接口。微内核负责 IPC、地址空间、调度和任务权限。用户空间 POSIX 服务处理文件描述符，并通过 9P2000.L 访问文件系统和设备。

---

<a id="архитектурное-разделение"></a>

<a id="architectural-separation"></a>

## 架构分离

| 系统层 | 此处实现的内容 |
| :--- | :--- |
| **微内核** | Futex 等待与唤醒、任务创建、地址空间管理、权限检查和 IPC 传输。|
| **用户空间 9P 服务器** | `/proc` 中的进程文件、`/sys/fs/cgroup` 中的控制器、终端、网络栈，以及对板载随机字节源的访问。|
| **POSIX 服务** | 文件描述符表和打开标志、`epoll`、`eventfd`、`timerfd`、`signalfd`、`inotify` 事件，以及通过 `sendfile` 和 `splice` 的数据传输。`io_uring` 队列通过 sysmem 与客户机共享。|
| **客户机 libc** | 提供 C ABI，并将请求转发给微内核和用户空间服务。|

---

<a id="фаза-1-примитивы-микроядра-и-базовая-совместимость-критически-важно"></a>

<a id="phase-1-microkernel-primitives-and-basic-compatibility-critical"></a>

## 阶段 1。微内核原语与基本兼容性（关键）
*微内核本身以及运行 `musl libc`、Go、Rust 和网络守护进程所需运行时中的最小改动集。*

<a id="11-в-микроядре-kernel-space"></a>

<a id="11-in-the-microkernel-kernel-space"></a>

### 1.1。在微内核中（内核空间）
- [x] **`FUTEX_WAIT`、`FUTEX_WAKE`、`FUTEX_PRIVATE_FLAG`。** 值检查和转入等待在单个微内核陷阱中完成。客户机测试检查线程的私有 futex、`fork` 之后通过共享页的唤醒，以及 `SYS_futex` 和 `SYS_futex_time64` 系统调用的相对超时。[客户机测试](../os/user/src/bin/linux-process-probe.rs)
- [x] **通过 `clone()` 创建进程和线程。** 微内核在传入的栈上启动任务。`CLONE_VM` 保留共享地址空间，`CLONE_SIGHAND` 共享信号处理程序，`CLONE_THREAD` 将任务加入线程组。POSIX 服务处理 `CLONE_FILES` 和 `CLONE_FS`。[客户机 ABI 实现](../os/user/src/ffi/linux_process.rs)
- [x] **`getrandom()`：** `<sys/random.h>` 通过 POSIX 服务的受信任 9P 导出从板载密码学源获取字节。不需要文件描述符。大请求使用 256 字节的块，并在后续错误时返回已复制的长度。[客户机检查](../os/user/tests/getentropy.c)
- [x] **文件描述符原子性：** POSIX 服务在分配表项时设置 `O_CLOEXEC` 和 `SOCK_CLOEXEC`。`SOCK_NONBLOCK` 设置打开的套接字描述的状态。[文件描述符表](../os/user/src/descriptors.rs) · [客户机检查](../os/user/src/bin/socketpair-probe.rs)

客户机检查 `linux-process-check` 经过 POSIX 和 9P。它检查 futex 等待、唤醒和超时，在传入栈上执行子进程和线程，通过 pidfd 随信号传递值，以及进程终止后的文件描述符就绪状态。带有 `CLONE_VM | SIGCHLD` 的独立进程获取自己的 PID。父进程调用 `waitpid`，读取子进程附加的 SysV 段，并在子进程退出后将其分离。同一场景检查 `CLONE_SIGHAND` 对共享内存的效果。[客户机检查](../os/user/src/bin/linux-process-probe.rs)

<a id="12-асинхронный-io-поверх-9p-epoll-eventfd-timerfd-signalfd"></a>

<a id="12-asynchronous-io-over-9p-epoll-eventfd-timerfd-signalfd"></a>

### 1.2。基于 9P 的异步 I/O（`epoll`、`eventfd`、`timerfd`、`signalfd`）
这些文件描述符由 POSIX 服务处理。`dup` 和 `fork` 之后的多个文件描述符引用单个打开描述。
- [x] **`epoll_create[1]`、`epoll_ctl`、`epoll_wait`、`epoll_pwait` 和 `epoll_pwait2`。** 带临时信号掩码的等待经过单个 IPC 事务。支持 `EPOLLET`、`EPOLLONESHOT`、`EPOLLEXCLUSIVE` 和 `EPOLLRDHUP`。集合使用服务的匿名文件描述符共享池；观察用内存随注册发生而分配。[客户机 C ABI 测试](../os/user/tests/epoll.c)
- [x] **`eventfd`** 支持 64 位计数器、信号量模式、非阻塞和向量化读写。
- [x] **`timerfd`** 返回到期次数，并支持相对和绝对定时器。对于绝对定时器 `CLOCK_REALTIME`，`TFD_TIMER_CANCEL_ON_SET` 标志允许通过 `ECANCELED` 检测挂钟跳变。
- [x] **`signalfd`** 在 128 字节结构中读取带数据的待处理阻塞信号。[四个接口的客户机测试](../os/user/src/bin/linux-events-probe.rs)

<a id="13-procfs-как-9p-сервер-proc"></a>

<a id="13-procfs-as-a-9p-server-proc"></a>

### 1.3。`procfs` 作为 9P 服务器（`/proc`）
对于 9P 系统，`/proc` 是天然的 9P 服务器，将进程状态暴露为虚拟文件（如同 Plan 9，但具有 Linux 兼容的目录结构）。
- [x] `/proc/self` — 指向 POSIX 服务代表其访问 9P 服务器的应用程序 PID 的链接。客户机测试在 `fork` 和 UID 更改后检查链接目标。
- [x] `/proc/[pid]/exe` 在成功 `execve` 或 `fexecve` 后指向可执行文件。加载器在操作系统启动时直接传入的映像没有关联的文件 inode。[execve 后的客户机检查](../os/user/src/bin/linux-proc-probe.rs)
- [x] `/proc/[pid]/fd/` 列出打开的文件描述符。客户机测试在重命名和删除后通过链接重新打开常规文件，检查独立偏移量，并检查 UID 更改后的访问拒绝。[客户机测试](../os/user/src/bin/linux-proc-probe.rs)
- [x] `/proc/[pid]/maps` — 页范围、权限、共享或私有映射标志、64 位文件偏移量、设备、inode 和路径。POSIX 服务在文件描述符关闭后保留文件信息。客户机测试检查通过 `mprotect` 的分割、跨 `fork` 的继承、文件重命名和删除，以及超过 4 GiB 的偏移量。[客户机检查](../os/user/src/bin/linux-proc-probe.rs) · [Linux 格式](https://man7.org/linux/man-pages/man5/proc_pid_maps.5.html)
- [x] `/proc/[pid]/cmdline` — 来自进程地址空间的 NUL 分隔参数。检查带偏移量读取以及参数与环境之间的边界。
- [x] `/proc/[pid]/stat` — 52 个字段。客户机测试将 PID、父进程、组和会话与 POSIX 调用比较，检查线程数、内存大小、ELF 段地址、初始栈以及 argv 和环境的边界。`PF_FORKNOEXEC` 标志在 `fork` 和 `exec` 之间设置。如果读取者的凭据允许访问，对于可观察的阻塞单线程进程，`wchan` 字段等于 1。对于活动进程，29–30 字段为零：ABI 不通过此文件发布当前寄存器。块 I/O 延迟统计已禁用，因此 42 字段为零。CPU 时间以 `_SC_CLK_TCK` 个 tick 报告。`minflt` 字段统计对共享文件映射常驻页的成功回写，`cminflt` — 统计终止已被 `wait` 回收的子进程错误。页按需加载，因此 `majflt` 和 `cmajflt` 为零。过时字段 `itrealvalue`、`nswap`、`cnswap`、单 CPU 索引、嵌套 vCPU 时间和 `start_brk` 也为零（分配器使用 `mmap`）。[客户机检查](../os/user/src/bin/archive-posix-probe.rs)
- [x] `/proc/meminfo` 报告受管理内存量和空闲 KiB 数。`/proc/cpuinfo` 报告 DCPU-32 处理器型号。[从客户机进程通过 POSIX 和 9P 检查](../os/user/src/bin/archive-posix-probe.rs)

---

<a id="фаза-2-файловая-система-и-zero-copy-в-архитектуре-9p-высокий-приоритет"></a>

<a id="phase-2-file-system-and-zero-copy-in-the-9p-architecture-high-priority"></a>

## 阶段 2。9P 架构中的文件系统与零拷贝（高优先级）

<a id="21-мониторинг-фс-inotify-через-9p-серверы"></a>

<a id="21-fs-monitoring-inotify-via-9p-servers"></a>

### 2.1。通过 9P 服务器进行 FS 监控（`inotify`）
通过 POSIX 服务的更改在操作成功后发布。目录项通知中的名称和重命名对的公共 cookie 可通过常规文件描述符、`poll` 和 `epoll` 获得。实例使用匿名文件描述符共享池。监视表和队列随使用而增长。队列保存 16 个 384 事件，并为 `IN_Q_OVERFLOW` 保留一个条目。在写入和最后一次关闭时，父目录接收打开文件所通过硬链接的名称。文件描述符副本保留此名称。[客户机测试](../os/user/src/bin/linux-inotify-probe.rs)

在 Linux 主机上，VirtIO-9P 适配器通过固定到已授权 9P fid 的文件描述符，在 `/mnt/host` 中为文件或目录安装原生监视。主机上所做的更改到达客户机 inotify 文件描述符。适配器在重命名时保留 Linux 内核 cookie。事件源受主机的 `fs.inotify` 限制。[适配器](../crates/adapters/src/virtio_9p/export/notices.rs)

POSIX 服务在读取和就绪检查时通过 9P 获取事件。当进程在阻塞的 `read`、`poll` 或 `epoll` 中等待它们时，服务按客户机单调时钟在 10 毫秒后安排重新检查。`make -C os virtio-9p-check` 启动客户机，在主机上修改文件，并检查 `epoll` 的唤醒、掩码、名称和事件 cookie。[端到端测试](../os/tests/virtio-9p.py)

<a id="22-анонимная-память-и-передача-данных"></a>

<a id="22-anonymous-memory-and-data-transfer"></a>

### 2.2。匿名内存与数据传输
- [x] **`mmap(MAP_ANONYMOUS)`：** 客户机 libc 使用微内核现有的虚拟内存管理器。[两种配置和缓存模式的客户机检查](../os/tests/vm.py)
- [x] **`memfd_create()`** 创建一个未命名的 tmpfs 文件。`F_SEAL_*` 限制存储在 inode 中，并通过文件描述符副本生效。`F_SEAL_WRITE` 统计可写共享映射，`F_SEAL_FUTURE_WRITE` 保留现有映射的权限。数据页随文件增长而分配，并在截断或最后一次关闭时释放。大小取决于空闲内存和服务的连续虚拟地址范围。[实现](../os/user/src/memfd.rs) · [客户机测试](../os/user/src/bin/linux-file-probe.rs)
- [x] **`sendfile()` 和 `splice()`。** 当整个队列被移入空管道时，POSIX 服务将缓冲区交给它而不复制数据。在管道之间的部分传输中，数据直接复制到接收方。在从管道传输时，文件或网络适配器接收其队列的一个切片。读入管道的常规文件直接填充队列的空闲部分。单个读写操作的大小与 9P 传输协商。在部分写入时，服务推进偏移量，并仅从输入管道中移除已写入的字节。[数据传输](../os/user/src/server/file_transfer.rs)

<a id="23-современные-системные-вызовы-фс-и-процессов"></a>

<a id="23-modern-filesystem-and-process-system-calls"></a>

### 2.3。现代文件系统与进程系统调用
- [x] **`statx()`** 返回基本 VFS 字段、tmpfs inode 创建时间（`STATX_BTIME`）以及按路径打开文件的挂载 ID。绑定挂载有自己的 ID。打开的文件描述符在命名空间更改后保留它。支持相对路径和 `AT_EMPTY_PATH`。[客户机测试](../os/user/src/bin/linux-file-probe.rs)
- [x] **`pidfd_open()` 和 `pidfd_send_signal()`** 将描述符绑定到带有代际的 PID。客户机测试检查 `SI_QUEUE` 值的传递、`waitpid` 之后 `dup` 和 `POLLHUP` 的行为。[客户机测试](../os/user/src/bin/linux-process-probe.rs)
- [x] **`close_range()`** 关闭一段文件描述符或设置 `FD_CLOEXEC`。`CLOSE_RANGE_UNSHARE` 分离调用线程的表。[从相邻线程检查继承和可见性](../os/user/src/bin/linux-file-probe.rs)

---

<a id="фаза-3-контейнеризация-сильная-сторона-9p-архитектуры-средний-уровень"></a>

<a id="phase-3-containerization-the-strength-of-the-9p-architecture-intermediate-level"></a>

## 阶段 3。容器化：9P 架构的优势（中级）
*与 Linux 不同——在 Linux 中命名空间被硬加到全局文件系统树之上——在具有每进程命名空间的 9P 系统中，容器化是原生实现的，而且干净得多。*

<a id="31-пространства-имён-unshare-setns"></a>

<a id="31-namespaces-unshare-setns"></a>

### 3.1。命名空间（`unshare`、`setns`）
- [x] **`CLONE_NEWNS` 和 `pivot_root`。** POSIX 服务在 `clone` 和 `unshare` 时复制挂载表。`/proc/self/ns/mnt` 的文件描述符在离开后保留命名空间。通过 pidfd，单个 `setns` 调用可以加入另一进程的挂载和 UTS 命名空间。对于目录，`mount(..., MS_BIND, ...)` 可用。在 `pivot_root(new_root, put_old)` 之后，先前的树可通过 `put_old` 获得，绝对链接从新根解析。客户机测试检查 `getcwd`、指向先前 `/etc/passwd` 的相对路径，以及父进程原始根的保留。挂载表和持有目录列表随挂载点添加而增长。复制命名空间时，服务创建独立表。[客户机检查](../os/user/src/bin/linux-process-probe.rs)
- [x] **`CLONE_NEWNET`。** 通过 POSIX，`clone`、`unshare`、`setns` 以及用于 `/proc/<pid>/ns/net` 的描述符均可工作。每个网络命名空间获得独立的 smoltcp 栈和 9P 会话。私有栈在创建命名空间时分配。它们与原始栈的合计上限等于任务槽数量（32）。在命名空间的最后一个引用释放后，网络归还其资源。私有接口 `lo` 初始为 down，通过 `NETLINK_ROUTE` 启用。打开的套接字保持与栈的绑定，抽象 Unix 套接字名称被隔离。通过 `/net`，应用程序可以枚举协议、读取接口信息并打开连接克隆文件。打开的目录在 `unshare` 之后在 `openat` 上保留其命名空间。[客户机检查](../os/net/examples/network-route-probe.rs)
- [x] **`clone(CLONE_NEWPID | SIGCHLD)`。** 子进程在新命名空间中成为 PID 1。父进程为 `waitpid` 接收其外部 PID。`/proc` 中的 9P 目录、信号、pidfd、进程组和 CPU 时钟使用调用者可见的 PID。当本地 PID 1 退出时，内核终止该命名空间及嵌套命名空间的进程。客户机测试检查 `/proc/self`、子进程 PID 2 和线程的本地 TID。在 `unshare(CLONE_NEWPID)` 之后，调用进程的 PID 被保留。其第一个子进程接收本地 PID 1。后续子进程在同一命名空间中接收 PID。在本地 PID 1 退出后，尝试创建另一子进程返回 `ENOMEM`。`setns(pidfd, CLONE_NEWPID)` 调用为未来子进程选择当前或子 PID 命名空间。文件 `/proc/<pid>/ns/pid` 可通过 9P 获得。打开的文件描述符在进程退出后保留命名空间。对文件描述符副本的 `setns(fd, 0)` 调用选择保留的命名空间，包括在其 PID 1 已退出之后。[客户机检查](../os/user/src/bin/linux-process-probe.rs)
- [x] **`CLONE_NEWUTS`** 为 `uname` 和 `sethostname` 隔离节点名称。`/proc/self/ns/uts` 提供命名空间标识符和用于 `setns` 的文件描述符。打开的文件描述符在最后一个成员退出后保留命名空间。[客户机测试](../os/user/src/bin/linux-process-probe.rs)
- [x] **用户命名空间。** 在 `clone(CLONE_NEWUSER | SIGCHLD)` 上，子进程以空的 UID/GID 映射启动。通过 `unshare(CLONE_NEWUSER)` 的单线程进程获得相同的映射以及独立的工作目录和 umask 上下文。在共享的 `CLONE_NEWUSER | CLONE_NEWPID` 上，调用者保留其 PID，第一个子进程获得 PID 1。无法映射的 ID 显示为 65534。非特权所有者可以通过 9P 将自己的映射一次性写入 `/proc/<pid>/uid_map` 和 `gid_map`。要写入自己的 GID 映射，首先需要 `setgroups` 中的 `deny`。每个映射从偏移零开始每次写入最多接受 340 个不重叠的范围。文本长度必须小于一页。[Linux 映射写入规则](https://man7.org/linux/man-pages/man7/user_namespaces.7.html) 常规的 `fork` 继承这些映射。所有者可以通过 `setns(pidfd, CLONE_NEWUSER)` 或通过经 9P 打开的文件 `/proc/<pid>/ns/user` 进入子用户命名空间。文件副本在进程退出后保留命名空间及其映射。当同时选择用户和 PID 命名空间时，权限检查错误会取消两个转换。POSIX 在读取凭据、`stat`、更改所有者和设置组时转换标识符。微内核根据所有者映射检查文件能力，在 set-ID `exec` 时检查两个映射和 `no_new_privs`。[客户机创建和映射检查](../os/user/src/bin/linux-process-probe.rs) · [通过 9P 的 Set-ID 检查](../os/user/src/bin/linux-proc-probe.rs)

<a id="32-безопасность-и-ограничение-ресурсов"></a>

<a id="32-security-and-resource-limiting"></a>

### 3.2. 安全与资源限制
- [x] **cgroups v2 CPU 和内存控制器。** 用户 9P 服务导出`/sys/fs/cgroup`。`cgroup.procs`在组之间移动进程，`cpu.max`限制每个周期的总 CPU 时间，`memory.max`限制组及其后代的物理页数。共享页只计一次。当限制耗尽时，分配返回`ENOMEM`；将限制降低到当前使用量以下返回`EBUSY`。页所有者标识符占一个字节。层次结构支持所有256值，包括根组。[客户机检查](../os/user/src/bin/linux-cgroup-probe.rs) · [Linux 中的 cgroup v2 接口](https://docs.kernel.org/admin-guide/cgroup-v2.html)
- [x] **受支持权限的 Linux 能力集。** `capget`读取线程的三个能力集，`capset`在验证允许的转换后更改它们。时钟、调度、资源限制、信号、UTS 和网络管理分别检查单独的位。`CAP_DAC_READ_SEARCH`允许读取文件和搜索目录。对于创建字符和块设备，在原始用户命名空间中检查`CAP_MKNOD`。客户机检查包括移除时钟更改权限、在`fork`上的继承以及尝试恢复从允许集中移除的位。[客户机测试](../os/user/src/bin/linux-capability-probe.rs) · [C ABI 格式](https://man7.org/linux/man-pages/man2/capset.2.html)
- [x] **针对原生 DCPU-32 调用的 seccomp 过滤器。** `seccomp_data.nr`从 EX 接收陷阱号，`args`接收寄存器 A、B、C、X、Y、Z。微内核在安装时验证 cBPF，在`fork`上保留过滤器，并对已运行的线程应用`TSYNC`。支持`ALLOW`、`LOG`、`ERRNO`、`TRAP`、`USER_NOTIF`、`KILL_THREAD`和`KILL_PROCESS`。在`TRAP`上，`SIGSYS`处理程序接收调用号、架构、指令地址和过滤器数据。同步`SIGSYS`在客户机的32位异步信号掩码之外有单独的处理程序入口。在`KILL_THREAD`上，服务释放已终止线程的私有描述符，其余线程继续运行。当整个组终止时，`waitpid`报告`SIGSYS`。对于没有附加跟踪器的`TRACE`，调用返回`ENOSYS`。
- [x] **审计和 seccomp 用户通知。** `RET_LOG`动作执行调用，并在日志中记录其编号、TID 以及溢出时丢失的记录数。`FILTER_FLAG_LOG`安装标志还为除`ALLOW`之外的所有结果启用所选动作的审计。它可以与`TSYNC`或`NEW_LISTENER`组合。在`USER_NOTIF`上，线程等待用`NEW_LISTENER`创建的描述符所有者的决定。该描述符支持`poll`和 ioctl `NOTIF_RECV`、`NOTIF_ID_VALID`、`NOTIF_SEND`和`NOTIF_ADDFD`。响应设置一个值或错误，`CONTINUE`标志允许微内核执行保存的调用。`ADDFD`将打开的文件描述复制到等待线程的表中，支持显式编号、`O_CLOEXEC`以及通过`ADDFD_FLAG_SEND`的原子响应。关闭监听器的最后一个引用会以`ENOSYS`唤醒等待的调用。[微内核中的实现](../os/kernel/src/scheduler/seccomp_notify.rs)，[客户机测试](../os/user/src/bin/linux-seccomp-probe.rs)

---

<a id="фаза-4-сетевой-стек-и-терминалы-через-9p-опционально"></a>

<a id="phase-4-network-stack-and-terminals-over-9p-optional"></a>

## 阶段4. 通过 9P 的网络栈和终端（可选）

- [x] **伪终端** — 打开`/dev/ptmx`创建一对，`grantpt`和`unlockpt`打开对`/dev/pts/N`的访问。客户机 C 测试在直接和 9P 配置中检查数据交换、权限、终端模式以及关闭该对。[设备服务器](../os/user/src/ninep/pty.rs) · [客户机测试](../os/user/tests/pty.c)
- [x] **`AF_NETLINK / NETLINK_ROUTE`**。通过 9P，客户机程序读取活动栈的接口、地址和路由。更改地址和主路由表需要`CAP_NET_ADMIN`。描述符通过`bind`或`NETLINK_ADD_MEMBERSHIP`订阅接口、地址和路由组。已应用更改的通知传递给同一网络命名空间的订阅者。`NETLINK_DROP_MEMBERSHIP`取消订阅。[客户机检查](../os/net/examples/network-route-probe.rs)
- [x] **基于 sysmem 的`io_uring`**。客户机将 SQ 和 CQ 映射到其地址空间。POSIX 服务处理`NOP`、`READ`、`WRITE`、`POLL_ADD`、`POLL_REMOVE`和`ASYNC_CANCEL`。队列大小在创建环时协商。SQ 最多容纳32个768条目，CQ 最多容纳65个536，并支持`IORING_SETUP_CQSIZE`和`IORING_SETUP_CLAMP`。注册文件表遵守打开描述符限制。`ASYNC_CANCEL`支持挂起读和写。对于已通过取消点的操作，返回`EALREADY`。通过系统调用425–427的验证涵盖 CQ 溢出、在`fork`上的继承以及从管道异步读取。[客户机测试](../os/user/src/bin/linux-uring-probe.rs)

---

## eBPF

客户机 C ABI 使用`syscall(SYS_bpf, cmd, &attr, sizeof attr)`和`<linux/bpf.h>`。POSIX 服务将 HASH、ARRAY、QUEUE 和 STACK 映射以及已加载的 SOCKET_FILTER 程序存储在文件描述符之后。描述符副本共享数据。已加载的程序持有其指令引用的映射`BPF_PSEUDO_MAP_FD`。解释器执行`map_lookup_elem`、`map_update_elem`和`map_delete_elem`。[从 libc 调用](../os/user/src/ffi/bpf.rs) · [字节码验证和解释](../os/user/src/ebpf_vm.rs)

QUEUE 和 STACK 映射用`key_size = 0`创建。传递`key = NULL`：`BPF_MAP_UPDATE_ELEM`添加值，`BPF_MAP_LOOKUP_ELEM`读取它，`BPF_MAP_LOOKUP_AND_DELETE_ELEM`移除它。QUEUE 产出最旧的元素，STACK 产出最新的。对于已满的映射，`BPF_ANY`标志产出`E2BIG`，`BPF_EXIST`驱逐最旧的元素。过滤器通过`bpf_map_push_elem`、`bpf_map_peek_elem`和`bpf_map_pop_elem`在同一映射上操作，在 eBPF 栈上传递缓冲区。

对于 HASH，`BPF_MAP_LOOKUP_AND_DELETE_ELEM`操作在向 POSIX 服务的单个请求中返回值并删除键。在`BPF_MAP_FREEZE`之后，映射仍可通过其任何描述符读取。通过`bpf()`修改它的尝试返回`EPERM`。已加载的程序保留写访问权限，因此即使在冻结之后，其计数器仍可增长。

`BPF_OBJ_GET_INFO_BY_FD`调用为映射返回最多40字节（类型、ID、键和值大小、容量、标志和名称）。映射名称最多包含15个 ASCII 字母、数字、点或下划线。同一调用为程序返回最多8字节（类型和 ID）。传输的字节数写入`info_len`。ID 属于对象，并在描述符复制时保留。在初始用户命名空间中使用`CAP_SYS_ADMIN`，进程可以按 ID 升序枚举对象，并用`open_flags = 0`按 ID 打开它们。

`BPF_PROG_TEST_RUN`接收长度为14字节的以太网帧。在测试`SOCKET_FILTER`中，偏移0对应以太网头之后的第一个字节，`skb->len`等于此有效载荷的长度。通过`ctx_in`和`ctx_size_in`，可以设置32位字段`skb->mark`。没有上下文时，标签为零。过滤器读取优先级（`priority`）、输入接口索引（`ingress_ifindex`）和测试设备索引（`ifindex`）。前两个字段通过`ctx_in`设置。对于测试设备，值0和1选择接口1，更大的索引产生`ENODEV`。测试还接受`tstamp`、`hwtstamp`、`wire_len`、`gso_segs`和`gso_size`。零`wire_len`产生有效载荷长度；显式值必须从该长度到并包括65536。过滤器将段数和段大小读取为16位值。段数限制为65535。在`ctx_out`中，返回原始32位`gso_size`。要获取上下文，传递缓冲区`ctx_out`及其容量到`ctx_size_out`。结果占192字节，包括标签、测试接口索引（1）和不含以太网头的`wire_len`。缓冲区较短时，调用复制可用前缀，将完整大小写入`ctx_size_out`，并返回`ENOSPC`。字段`len`、`mark`和`protocol`支持宽度为8、16和32位的对齐读取，包括符号扩展。字段`skb->protocol`包含网络字节序的协议。对于 IEEE 长度字段802.3，协议由有效载荷的前两个字节确定。在返回的帧中，前14字节被清零。输入时的字段`data_size_out`设置复制限制。如果指针已设置，零值允许将整个数据包复制到`data_out`。对于小于数据包长度的非零限制，调用返回`ENOSPC`并将完整长度写入`data_size_out`。要在不复制的情况下获知长度，在两个字段中都传递零。

要运行示例，请执行`make -C os linux-bpf-check`。该示例创建一个映射，加载一个计数器程序，并通过`BPF_PROG_TEST_RUN`运行它。对于本地消息套接字，它还通过`SO_ATTACH_BPF`安装一个过滤器，关闭原始程序描述符，并验证数据报丢弃和截断。支持的指令包括前向跳转（包括类别为`JMP32`、偏移为32位的无条件`JA`）、32位和64位算术、栈访问和包读取。函数`bpf_skb_load_bytes`将包字节复制到栈或映射值中。如果包太短，该函数会将整个请求范围清零并返回`-EFAULT`。指令`BSWAP`交换16位、32位或64位值中的字节。当宽度为16或32位时，结果的高位被清零。有符号指令`SDIV`和`SMOD`在32位和64位操作中支持寄存器和立即数除数。当除数寄存器为零时，商为零，余数等于相应宽度的被除数。指令`MOVSX`从寄存器扩展有符号值，`MEMSX`从栈或映射值加载它。支持宽度为8、16和32位的源字段以得到64位结果。对于32位`MOVSX`，允许8位和16位的字段，并且寄存器的高半部分被清零。对于对齐的32位和64位栈字和映射值，可使用原子操作ADD、OR、AND、XOR、XCHG和CMPXCHG。对于带有指令或测试包的请求，单个IPC消息中有4084字节可用。[客户机示例](../os/user/src/bin/linux-bpf-probe.rs)

<a id="проверка-в-эмуляторе"></a>

<a id="verification-in-the-emulator"></a>

## 在模拟器中验证

从仓库根目录执行`make -C os linux-check`。有用于单个接口的单独目标，例如`linux-process-check`、`linux-uring-check`和`linux-netlink-check`。每个目标将微内核、客户机程序和 POSIX 服务加载到模拟器中。网络场景还加载网络 9P 服务。客户机代码在通过公共接口观察结果后完成检查。[构建目标](../os/arch/dcpu32/build.mk)


<a id="профилирование-приложений"></a>

<a id="profiling-applications"></a>

### 分析应用程序

命令`make -C os bpfprof-check`在模拟器中运行，检查请求计数器`cat`、线程和后代配置文件、延迟以及动态库符号化。在客户机 shell 中，运行`/bin/bpfprof /bin/cat /etc/passwd`。该 shell 包含在镜像`make -C os shell`中。该命令将参数和环境传递给程序，保留其标准输出可用，并将配置文件打印到 stderr。例如，`/bin/bpfprof /bin/cat /etc/passwd >/tmp/passwd 2>/tmp/profile`分别保存结果和配置文件。

列`COUNT`显示所选进程（包括其线程）使用给定操作码调用 POSIX 服务的次数。客户机协议的数值代码在括号中给出。报告包括 exec 期间的应用程序加载请求。新的子进程有单独的观察范围。在表格之前，打印启动持续时间以及内核计入的用户和系统 CPU 时间（微秒）。总 CPU 时间包括命令设法等待的后代。

在执行之前，子进程使用DCPU-32 `DCPU_BPF_TRACE_ATTACH_SELF`命令附加一个类型为`BPF_PROG_TYPE_TRACEPOINT`的eBPF程序。属性的第一个u32包含程序fd。该服务向程序传递三个32位只读字段（PID、TID和操作码）。标识符来自内核。eBPF指令递增HASH映射中的计数器。父进程保持描述符打开，直到应用程序完成，然后读取映射。当程序的最后一个引用被关闭或有效UID/GID更改时，观察停止。[分析器](../os/programs/src/bin/bpfprof.rs) · [使用客户机应用程序进行验证](../os/tests/bpfprof.py)


<a id="выборка-cpu-и-задержки"></a>

<a id="cpu-sampling-and-latencies"></a>

### CPU 采样和延迟

要运行新程序，使用`/bin/bpfprof --cpu /bin/my-app аргумент`。对于已运行的进程，使用`/bin/bpfprof -p 123`，替换其 PID。两个命令都将报告写入 stderr。按 PID 附加时，Ctrl-C 结束观察。对于按命令启动，其退出码被保留。

| CPU 模式参数| 动作|
|---|---|
| `--follow` | 启用子进程和 exec 后的后续镜像。默认情况下，所选进程的线程被计数。|
| `--symbols /sym/my-app` | 添加带符号的本地 ELF。该参数可为多个应用程序和库重复。在文件被删除或短命子进程退出后有用。|
| `--stack-bytes 1024` | 每个样本保存最多1024字节的栈。默认256字节，最大2048，大小为四的倍数。|
| `--interval 500` | 每500毫秒客户机时间打印累积报告。默认间隔为一秒。|
| `--duration 5000` | 五秒后停止收集。启动命令时，分析器随后等待其完成。|
| `--timing` | 另外测量系统操作和调度的间隔。记录具有操作、TID 和用户栈。|

例如，`/bin/bpfprof --cpu --follow --timing /bin/my-app 2>/tmp/profile`保存程序及其后代的栈。命令`/bin/bpfprof -p 123 --interval 500 --duration 5000`生成运行中进程的一系列快照。内核在附加时及其更改时检查权限。同时支持最多四个具有独立64记录队列的收集器。读取在进程运行时进行。

POSIX 服务每次请求从微内核获取最多 16 条记录，并将每条记录传递给经过验证的 eBPF 程序。该服务将一批记录发布到 [Sysmem](../os/sysmem.zh-Hans.md) 环中，`bpfprof` 将其映射以供读取。该工具解析记录，并在读取完上一批后请求下一批。如果队列为空，它会等待 5 毫秒后再次请求。eBPF 程序维护一个 HASH 映射，按事件类型和地址或操作码记录计数与持续时间。完成后，该工具将映射的总计与聚合记录进行核对。[环客户端](../os/user/src/cpu_profile/stream.rs) · [eBPF 程序](../os/programs/src/bin/bpfprof/bytecode.rs)

在 `SELF_SAMPLES` 表中，样本指定时器中断发生时正在执行的函数。`STACK_SAMPLES` 按从最高可用帧到当前函数的调用链对样本进行分组。带有 PID 和 TID 的行区分各线程的负载。`SAMPLED_USER_US` 对以保存的中断结束的用户执行段的持续时间求和。所启动命令的完整计入时间保留在 `user_us` 和 `system_us` 行中。对于短程序，可能出现零样本。内核与读取进程通过有界缓冲区通信。`dropped` 字段显示因溢出而丢失的记录。

在 `--timing` 模式下，已完成操作表将持续时间拆分为系统 CPU 时间（包括 POSIX 服务代表该线程所做的工作）、IPC 等待、在队列中等待可运行线程以及其他阻塞。第二张表按 TID、操作和栈给出相同的类别。四个类别之和等于该操作的 `ELAPSED_US`。`[partial]` 标签表示部分区间：例如，收集开始时线程已在等待响应，或在它唤醒之前结束。该时间仅指所观察到的部分。

要显示名称，请将 `--profile-symbols` 参数传递给原生链接器 `dcpu32-ld`。要获取源代码行和嵌套内联调用，请在编译程序和库时保留调试信息。为解析名称，分析器会比较可执行段的指纹。如果没有合适的表可用，则打印地址。栈展开在可用帧数据或内存快照的边界处结束。[内核内收集](../os/kernel/src/scheduler/profile.rs) · [聚合](../os/programs/src/bin/bpfprof/cpu.rs) · [栈展开](../os/programs/src/bin/bpfprof/unwind.rs)
