English · [Русский](linux.ru.md) · [简体中文](linux.zh-Hans.md) · [日本語](linux.ja.md)

<a id="дорожная-карта-внедрения-linuxisms-в-микроядерную-ос-с-9p"></a>

# Roadmap for introducing Linuxisms into a microkernel OS with 9P

Guest programs use the ILP32 ABI of DCPU-32. The `dcpu32c` library in Rust provides C interfaces. The microkernel is responsible for IPC, address spaces, scheduling, and task permissions. The user-space POSIX service handles descriptors and accesses file systems and devices via 9P2000.L.

---

<a id="архитектурное-разделение"></a>

## Architectural separation

| System layer | What is implemented here |
| :--- | :--- |
| **Microkernel** | Futex wait and wake, task creation, address space management, permission checking, and IPC transport. |
| **User-space 9P servers** | Process files in `/proc`, controllers in `/sys/fs/cgroup`, terminals, the network stack, and access to the board's random byte source. |
| **POSIX service** | Descriptor tables and open flags, `epoll`, `eventfd`, `timerfd`, `signalfd`, `inotify` events, and data transfer via `sendfile` and `splice`. `io_uring` queues are shared with the guest via sysmem. |
| **Guest libc** | Provides the C ABI and forwards requests to the microkernel and user-space services. |

---

<a id="фаза-1-примитивы-микроядра-и-базовая-совместимость-критически-важно"></a>

## Phase 1. Microkernel primitives and basic compatibility (Critical)
*The minimal set of changes in the microkernel itself and the runtime needed to run `musl libc`, Go, Rust, and network daemons.*

<a id="11-в-микроядре-kernel-space"></a>

### 1.1. In the microkernel (Kernel-space)
- [x] **`FUTEX_WAIT`, `FUTEX_WAKE`, `FUTEX_PRIVATE_FLAG`.** The value check and the transition to waiting are performed in a single microkernel trap. The guest test checks the thread's private futex, wakeup via a shared page after `fork`, and relative timeouts of the `SYS_futex` and `SYS_futex_time64` system calls. [Guest test](../os/user/src/bin/linux-process-probe.rs)
- [x] **Process and thread creation via `clone()`.** The microkernel starts a task on the passed stack. `CLONE_VM` preserves the shared address space, `CLONE_SIGHAND` shares signal handlers, and `CLONE_THREAD` adds the task to the thread group. The POSIX service handles `CLONE_FILES` and `CLONE_FS`. [Guest ABI implementation](../os/user/src/ffi/linux_process.rs)
- [x] **`getrandom()`:** `<sys/random.h>` obtains bytes from the board's cryptographic source via a trusted 9P export of the POSIX service. No file descriptor is required. Large requests use chunks of 256 bytes and return the already copied length on a subsequent error. [Guest check](../os/user/tests/getentropy.c)
- [x] **Descriptor atomicity:** The POSIX service sets `O_CLOEXEC` and `SOCK_CLOEXEC` when allocating a table entry. `SOCK_NONBLOCK` sets the state of the open socket description. [Descriptor table](../os/user/src/descriptors.rs) · [Guest check](../os/user/src/bin/socketpair-probe.rs)

The guest check `linux-process-check` passes through POSIX and 9P. It checks futex wait, wake, and timeout, execution of a child process and thread on the passed stack, value transfer with a signal via pidfd, and descriptor readiness after process termination. A separate process with `CLONE_VM | SIGCHLD` obtains its own PID. The parent calls `waitpid`, reads the SysV segment attached by the child, and detaches it after the child exits. The same scenario checks the effect of `CLONE_SIGHAND` with shared memory. [Guest check](../os/user/src/bin/linux-process-probe.rs)

<a id="12-асинхронный-io-поверх-9p-epoll-eventfd-timerfd-signalfd"></a>

### 1.2. Asynchronous I/O over 9P (`epoll`, `eventfd`, `timerfd`, `signalfd`)
These descriptors are serviced by the POSIX service. Several descriptors after `dup` and `fork` refer to a single open description.
- [x] **`epoll_create[1]`, `epoll_ctl`, `epoll_wait`, `epoll_pwait`, and `epoll_pwait2`.** Waiting with a temporary signal mask goes through a single IPC transaction. `EPOLLET`, `EPOLLONESHOT`, `EPOLLEXCLUSIVE`, and `EPOLLRDHUP` are supported. Sets use the service's shared pool of anonymous descriptors; memory for observations is allocated as registrations occur. [Guest C ABI test](../os/user/tests/epoll.c)
- [x] **`eventfd`** supports a 64-bit counter, semaphore mode, non-blocking and vectored read and write.
- [x] **`timerfd`** returns the number of expirations and supports relative and absolute timers. For the absolute timer `CLOCK_REALTIME`, the `TFD_TIMER_CANCEL_ON_SET` flag allows detecting a wall-clock jump via `ECANCELED`.
- [x] **`signalfd`** reads pending blocked signals with data in a 128-byte structure. [Guest test of the four interfaces](../os/user/src/bin/linux-events-probe.rs)

<a id="13-procfs-как-9p-сервер-proc"></a>

### 1.3. `procfs` as a 9P server (`/proc`)
For the 9P system, `/proc` is a natural 9P server that exposes process state as virtual files (as in Plan 9, but with a Linux-compatible directory structure).
- [x] `/proc/self` — a link to the PID of the application on whose behalf the POSIX service accessed the 9P server. The guest test checks the link target after `fork` and a UID change.
- [x] `/proc/[pid]/exe` points to the executable file after a successful `execve` or `fexecve`. The image that the loader passed directly at OS startup has no associated file inode. [Guest check after execve](../os/user/src/bin/linux-proc-probe.rs)
- [x] `/proc/[pid]/fd/` lists open descriptors. The guest test reopens a regular file via a link after renaming and deletion, checks independent offsets, and checks access denial after a UID change. [Guest test](../os/user/src/bin/linux-proc-probe.rs)
- [x] `/proc/[pid]/maps` — page ranges, permissions, shared or private mapping flag, 64-bit file offset, device, inode, and path. The POSIX service retains file information after the descriptor is closed. The guest test checks splitting via `mprotect`, inheritance across `fork`, file renaming and deletion, and offsets above 4 GiB. [Guest check](../os/user/src/bin/linux-proc-probe.rs) · [Linux format](https://man7.org/linux/man-pages/man5/proc_pid_maps.5.html)
- [x] `/proc/[pid]/cmdline` — NUL-separated arguments from the process address space. Reading with an offset and the boundary between arguments and environment are checked.
- [x] `/proc/[pid]/stat` — 52 fields. The guest test compares PID, parent, group, and session with POSIX calls, checks the number of threads, memory sizes, ELF segment addresses, the initial stack, and the boundaries of argv and environment. The `PF_FORKNOEXEC` flag is set between `fork` and `exec`. The `wchan` field equals 1 for an observable blocked single-threaded process if the reader's credentials permit access. The 29–30 fields are zero for live processes: the ABI does not publish current registers via this file. Block I/O delay accounting is disabled, so the 42 field is zero. CPU time is reported in `_SC_CLK_TCK` ticks. The `minflt` field accounts for successful writeback to a resident page of a shared file mapping, `cminflt` — for child errors whose termination has already been reaped by `wait`. Pages are loaded on demand, so `majflt` and `cmajflt` are zero. Zero values are also had by the obsolete fields `itrealvalue`, `nswap`, `cnswap`, the single CPU index, nested vCPU time, and `start_brk` (the allocator uses `mmap`). [Guest check](../os/user/src/bin/archive-posix-probe.rs)
- [x] `/proc/meminfo` reports the amount of managed memory and the number of free KiB. `/proc/cpuinfo` reports the DCPU-32 processor model. [Check from a guest process via POSIX and 9P](../os/user/src/bin/archive-posix-probe.rs)

---

<a id="фаза-2-файловая-система-и-zero-copy-в-архитектуре-9p-высокий-приоритет"></a>

## Phase 2. File system and Zero-Copy in the 9P architecture (High priority)

<a id="21-мониторинг-фс-inotify-через-9p-серверы"></a>

### 2.1. FS monitoring (`inotify`) via 9P servers
Changes through the POSIX service are published after a successful operation. Names in directory-entry notifications and the common cookie of a rename pair are available through the regular descriptor, `poll` and `epoll`. Instances use a shared pool of anonymous descriptors. The watch table and queue grow with use. The queue holds 16 384 events and reserves an entry for `IN_Q_OVERFLOW`. On write and last close, the parent directory receives the name of the hard link through which the file was opened. Descriptor duplicates retain this name. [Guest test](../os/user/src/bin/linux-inotify-probe.rs)

On a Linux host, the VirtIO-9P adapter installs a native watch on a file or directory in `/mnt/host` through a descriptor pinned to an authorized 9P fid. Changes made on the host reach the guest inotify descriptor. The adapter preserves the Linux kernel cookie on rename. The event source is subject to the host's `fs.inotify` limits. [Adapter](../crates/adapters/src/virtio_9p/export/notices.rs)

The POSIX service fetches events over 9P on read and readiness check. When a process waits for them in a blocking `read`, `poll` or `epoll`, the service schedules a recheck after 10 ms by the guest's monotonic clock. `make -C os virtio-9p-check` boots the guest, modifies files on the host and checks wakeup of `epoll`, masks, names and event cookies. [End-to-end test](../os/tests/virtio-9p.py)

<a id="22-анонимная-память-и-передача-данных"></a>

### 2.2. Anonymous memory and data transfer
- [x] **`mmap(MAP_ANONYMOUS)`:** the guest libc uses the microkernel's existing virtual memory manager. [Guest checks for both profiles and cache modes](../os/tests/vm.py)
- [x] **`memfd_create()`** creates an unnamed tmpfs file. The `F_SEAL_*` limits are stored in the inode and apply through descriptor duplicates. `F_SEAL_WRITE` accounts for writable shared mappings, and `F_SEAL_FUTURE_WRITE` preserves the permissions of an existing mapping. Data pages are allocated as the file grows and freed on truncation or last close. The size depends on free memory and a contiguous range of the service's virtual addresses. [Implementation](../os/user/src/memfd.rs) · [Guest test](../os/user/src/bin/linux-file-probe.rs)
- [x] **`sendfile()` and `splice()`.** When the entire queue is moved into an empty pipe, the POSIX service hands it the buffer without copying data. On a partial transfer between pipes, the data is copied directly into the receiver. On a transfer from a pipe, the file or network adapter receives a slice of its queue. A regular file read into a pipe fills the free portion of the queue directly. The size of individual read and write operations is negotiated with the 9P transport. On a partial write, the service advances the offset and removes only the written bytes from the input pipe. [Data transfer](../os/user/src/server/file_transfer.rs)

<a id="23-современные-системные-вызовы-фс-и-процессов"></a>

### 2.3. Modern filesystem and process system calls
- [x] **`statx()`** returns the basic VFS fields, the tmpfs inode creation time (`STATX_BTIME`) and the mount ID for files opened by path. A bind mount has its own ID. An open descriptor retains it after a namespace change. A relative path and `AT_EMPTY_PATH` are supported. [Guest test](../os/user/src/bin/linux-file-probe.rs)
- [x] **`pidfd_open()` and `pidfd_send_signal()`** bind a descriptor to a PID with a generation. The guest test checks delivery of the `SI_QUEUE` value, the behavior of `dup` and `POLLHUP` after `waitpid`. [Guest test](../os/user/src/bin/linux-process-probe.rs)
- [x] **`close_range()`** closes a range of descriptors or sets `FD_CLOEXEC`. `CLOSE_RANGE_UNSHARE` detaches the calling thread's table. [Check of inheritance and visibility from a neighboring thread](../os/user/src/bin/linux-file-probe.rs)

---

<a id="фаза-3-контейнеризация-сильная-сторона-9p-архитектуры-средний-уровень"></a>

## Phase 3. Containerization: the strength of the 9P architecture (Intermediate level)
*Unlike Linux, where namespaces were bolted on top of a global filesystem tree, in 9P systems with per-process namespaces containerization is implemented natively and much more cleanly.*

<a id="31-пространства-имён-unshare-setns"></a>

### 3.1. Namespaces (`unshare`, `setns`)
- [x] **`CLONE_NEWNS` and `pivot_root`.** The POSIX service copies the mount table on `clone` and `unshare`. A descriptor for `/proc/self/ns/mnt` holds the namespace after leaving it. Through pidfd, a single `setns` call can join the mount and UTS namespaces of another process. For directories, `mount(..., MS_BIND, ...)` is available. After `pivot_root(new_root, put_old)`, the previous tree is available through `put_old`, and absolute links are resolved from the new root. The guest test checks `getcwd`, a relative path to the previous `/etc/passwd` and preservation of the parent's original root. The mount table and the list of held directories grow as mount points are added. When copying a namespace, the service creates an independent table. [Guest check](../os/user/src/bin/linux-process-probe.rs)
- [x] **`CLONE_NEWNET`.** Through POSIX, `clone`, `unshare`, `setns` and descriptors for `/proc/<pid>/ns/net` work. Each network namespace gets a separate smoltcp stack and 9P session. Private stacks are allocated as namespaces are created. Their combined limit with the original stack equals the number of task slots (32). After the last reference to a namespace is released, the network returns its resources. The private interface `lo` is initially down and is brought up through `NETLINK_ROUTE`. Open sockets retain their binding to the stack, and abstract Unix socket names are isolated. Through `/net`, an application can enumerate protocols, read interface information and open connection-clone files. An open directory retains its namespace on `openat` after `unshare`. [Guest check](../os/net/examples/network-route-probe.rs)
- [x] **`clone(CLONE_NEWPID | SIGCHLD)`.** The child becomes PID 1 in the new namespace. The parent receives its outer PID for `waitpid`. 9P directories in `/proc`, signals, pidfd, process groups and CPU clocks use the PID visible to the caller. When the local PID 1 exits, the kernel terminates the processes of the namespace and nested namespaces. The guest test checks `/proc/self`, the child PID 2 and the thread's local TID. After `unshare(CLONE_NEWPID)`, the calling process's PID is preserved. Its first child receives local PID 1. Subsequent children receive PIDs in the same namespace. After the local PID 1 exits, an attempt to create another child returns `ENOMEM`. The `setns(pidfd, CLONE_NEWPID)` call selects the current or a child PID namespace for future children. The file `/proc/<pid>/ns/pid` is available through 9P. An open descriptor retains the namespace after the process exits. The `setns(fd, 0)` call on a descriptor duplicate selects the retained namespace, including after its PID 1 has exited. [Guest check](../os/user/src/bin/linux-process-probe.rs)
- [x] **`CLONE_NEWUTS`** isolates the node name for `uname` and `sethostname`. `/proc/self/ns/uts` provides the namespace identifier and a descriptor for `setns`. An open descriptor retains the namespace after the last member exits. [Guest test](../os/user/src/bin/linux-process-probe.rs)
- [x] **User namespaces.** On `clone(CLONE_NEWUSER | SIGCHLD)`, the child starts with empty UID/GID maps. A single-threaded process through `unshare(CLONE_NEWUSER)` receives the same maps and a separate working-directory and umask context. On a shared `CLONE_NEWUSER | CLONE_NEWPID`, the caller retains its PID, and the first child receives PID 1. An unmappable ID is visible as 65534. An unprivileged owner can write its own mapping once into `/proc/<pid>/uid_map` and `gid_map` through 9P. To write its own GID map, `deny` in `setgroups` is required first. Each map accepts up to 340 non-overlapping ranges per write from offset zero. The text length must be less than a page. [Linux map write rules](https://man7.org/linux/man-pages/man7/user_namespaces.7.html) A regular `fork` inherits the maps. The owner can enter a child user namespace through `setns(pidfd, CLONE_NEWUSER)` or through a file `/proc/<pid>/ns/user` opened over 9P. A file duplicate retains the namespace and its maps after the process exits. When a user and PID namespace are selected together, a permission-check error cancels both transitions. POSIX translates identifiers when reading credentials, `stat`, changing owner and setting groups. The microkernel checks file capabilities against owner maps, and on set-ID `exec` it checks both maps and `no_new_privs`. [Guest check of creation and maps](../os/user/src/bin/linux-process-probe.rs) · [Set-ID check over 9P](../os/user/src/bin/linux-proc-probe.rs)

<a id="32-безопасность-и-ограничение-ресурсов"></a>

### 3.2. Security and resource limiting
- [x] **cgroups v2 CPU and memory controllers.** The user 9P service exports `/sys/fs/cgroup`. `cgroup.procs` moves a process between groups, `cpu.max` limits the total CPU time per period, and `memory.max` limits the physical pages of a group and its descendants. A shared page is counted once. When the limit is exhausted, allocation returns `ENOMEM`; lowering the limit below current usage returns `EBUSY`. The page owner identifier occupies one byte. The hierarchy supports all 256 values, including the root group. [Guest check](../os/user/src/bin/linux-cgroup-probe.rs) · [cgroup v2 interfaces in Linux](https://docs.kernel.org/admin-guide/cgroup-v2.html)
- [x] **Linux capability sets for supported privileges.** `capget` reads a thread's three capability sets, `capset` changes them with validation of permitted transitions. Separate bits are checked for clocks, scheduling, resource limits, signals, UTS and network administration. `CAP_DAC_READ_SEARCH` permits reading files and searching directories. For creating character and block devices, `CAP_MKNOD` is checked in the original user namespace. The guest check includes removing the clock-change privilege, inheritance on `fork` and an attempt to restore a bit removed from permitted. [Guest test](../os/user/src/bin/linux-capability-probe.rs) · [C ABI format](https://man7.org/linux/man-pages/man2/capset.2.html)
- [x] **seccomp filters for native DCPU-32 calls.** `seccomp_data.nr` receives the trap number from EX, `args` receives registers A, B, C, X, Y, Z. The microkernel validates cBPF on installation, preserves filters on `fork` and applies `TSYNC` to already running threads. `ALLOW`, `LOG`, `ERRNO`, `TRAP`, `USER_NOTIF`, `KILL_THREAD` and `KILL_PROCESS` are supported. On `TRAP`, the `SIGSYS` handler receives the call number, architecture, instruction address and filter data. Synchronous `SIGSYS` has a separate handler entry outside the guest's 32-bit asynchronous signal mask. On `KILL_THREAD`, the service releases the terminated thread's private descriptors, and the remaining threads continue running. When the entire group terminates, `waitpid` reports `SIGSYS`. For `TRACE` without an attached tracer, the call returns `ENOSYS`.
- [x] **Audit and seccomp user notifications.** The `RET_LOG` action performs the call and records its number, TID and the number of records lost on overflow in the log. The `FILTER_FLAG_LOG` installation flag also enables auditing of the selected action for all results except `ALLOW`. It can be combined with `TSYNC` or `NEW_LISTENER`. On `USER_NOTIF`, the thread waits for a decision from the owner of the descriptor created with `NEW_LISTENER`. The descriptor supports `poll` and ioctl `NOTIF_RECV`, `NOTIF_ID_VALID`, `NOTIF_SEND` and `NOTIF_ADDFD`. The response sets a value or error, and the `CONTINUE` flag allows the microkernel to perform the saved call. `ADDFD` duplicates the open file description into the waiting thread's table, supports an explicit number, `O_CLOEXEC` and an atomic response through `ADDFD_FLAG_SEND`. Closing the last reference to the listener wakes waiting calls with `ENOSYS`. [Implementation in the microkernel](../os/kernel/src/scheduler/seccomp_notify.rs), [guest test](../os/user/src/bin/linux-seccomp-probe.rs)

---

<a id="фаза-4-сетевой-стек-и-терминалы-через-9p-опционально"></a>

## Phase 4. Network stack and terminals over 9P (Optional)

- [x] **Pseudo-terminals** — opening `/dev/ptmx` creates a pair, `grantpt` and `unlockpt` open access to `/dev/pts/N`. The guest C test checks data exchange, permissions, terminal modes and closing the pair in the direct and 9P profiles. [Device server](../os/user/src/ninep/pty.rs) · [Guest test](../os/user/tests/pty.c)
- [x] **`AF_NETLINK / NETLINK_ROUTE`**. Through 9P, a guest program reads the interfaces, addresses and routes of the active stack. Changing addresses and the main routing table requires `CAP_NET_ADMIN`. A descriptor subscribes to groups of interfaces, addresses and routes through `bind` or `NETLINK_ADD_MEMBERSHIP`. Notifications of applied changes are delivered to subscribers of the same network namespace. `NETLINK_DROP_MEMBERSHIP` cancels the subscription. [Guest check](../os/net/examples/network-route-probe.rs)
- [x] **`io_uring` over sysmem.** The guest maps the SQ and CQ into its address space. The POSIX service handles `NOP`, `READ`, `WRITE`, `POLL_ADD`, `POLL_REMOVE` and `ASYNC_CANCEL`. Queue sizes are negotiated when the ring is created. The SQ holds up to 32 768 entries, the CQ up to 65 536 with support for `IORING_SETUP_CQSIZE` and `IORING_SETUP_CLAMP`. The registered-file table respects the open-descriptor limit. `ASYNC_CANCEL` supports pending read and write. For an operation that has already passed the cancellation point, `EALREADY` is returned. Verification through system calls 425–427 covers CQ overflow, inheritance on `fork` and asynchronous reading from a pipe. [Guest test](../os/user/src/bin/linux-uring-probe.rs)

---

## eBPF

The guest C ABI uses `syscall(SYS_bpf, cmd, &attr, sizeof attr)` and `<linux/bpf.h>`. The POSIX service stores HASH, ARRAY, QUEUE and STACK maps and loaded SOCKET_FILTER programs behind file descriptors. Descriptor duplicates share the data. A loaded program holds the maps referenced by its instructions `BPF_PSEUDO_MAP_FD`. The interpreter executes `map_lookup_elem`, `map_update_elem` and `map_delete_elem`. [Call from libc](../os/user/src/ffi/bpf.rs) · [Bytecode validation and interpretation](../os/user/src/ebpf_vm.rs)

QUEUE and STACK maps are created with `key_size = 0`. Pass `key = NULL`: `BPF_MAP_UPDATE_ELEM` adds a value, `BPF_MAP_LOOKUP_ELEM` reads it, and `BPF_MAP_LOOKUP_AND_DELETE_ELEM` removes it. QUEUE yields the oldest element, STACK the newest. For a full map, the `BPF_ANY` flag yields `E2BIG`, and `BPF_EXIST` evicts the oldest element. Filters operate on the same map through `bpf_map_push_elem`, `bpf_map_peek_elem` and `bpf_map_pop_elem`, passing a buffer on the eBPF stack.

For HASH, the `BPF_MAP_LOOKUP_AND_DELETE_ELEM` operation returns the value and deletes the key in a single request to the POSIX service. After `BPF_MAP_FREEZE`, the map can still be read through any of its descriptors. Attempts to modify it through `bpf()` return `EPERM`. A loaded program retains write access, so even after freezing, its counter can still grow.

The `BPF_OBJ_GET_INFO_BY_FD` call returns up to 40 bytes for a map (type, ID, key and value sizes, capacity, flags and name). A map name contains up to 15 ASCII letters, digits, dots or underscores. The same call returns up to 8 bytes for a program (type and ID). The number of bytes transferred is written to `info_len`. The ID belongs to the object and is preserved when the descriptor is duplicated. With `CAP_SYS_ADMIN` in the initial user namespace, a process can enumerate objects in ascending ID order and open them by ID with `open_flags = 0`.

`BPF_PROG_TEST_RUN` receives an Ethernet frame of length from 14 bytes. In test `SOCKET_FILTER`, offset 0 corresponds to the first byte after the Ethernet header, and `skb->len` equals the length of this payload. Via `ctx_in` and `ctx_size_in`, a 32-bit field `skb->mark` can be set. Without context, the label is zero. The filter reads the priority (`priority`), the input interface index (`ingress_ifindex`), and the test device index (`ifindex`). The first two fields are set via `ctx_in`. For the test device, the values 0 and 1 select interface 1, and a larger index yields `ENODEV`. The test also accepts `tstamp`, `hwtstamp`, `wire_len`, `gso_segs`, and `gso_size`. A zero `wire_len` yields the payload length; an explicit value must be from this length up to and including 65536. The filter reads the segment count and segment size as 16-bit values. The segment count is limited to 65535. In `ctx_out`, the original 32-bit `gso_size` is returned. To obtain the context, pass the buffer `ctx_out` and its capacity in `ctx_size_out`. The result occupies 192 bytes and includes the label, the test interface index (1), and `wire_len` without the Ethernet header. With a short buffer, the call copies the available prefix, writes the full size to `ctx_size_out`, and returns `ENOSPC`. The fields `len`, `mark`, and `protocol` support aligned reads of width 8, 16, and 32 bits, including sign extension. The field `skb->protocol` contains the protocol in network byte order. For an IEEE length field 802.3, the protocol is determined from the first two bytes of the payload. In the returned frame, the first 14 bytes are zeroed. The field `data_size_out` on input sets the copy limit. A zero value permits copying the entire packet into `data_out` if the pointer is set. For a nonzero limit less than the packet length, the call returns `ENOSPC` and writes the full length to `data_size_out`. To learn the length without copying, pass zero in both fields.

To run the example, execute `make -C os linux-bpf-check`. The example creates a map, loads a counter program, and runs it via `BPF_PROG_TEST_RUN`. For a local message socket, it also installs a filter via `SO_ATTACH_BPF`, closes the original program descriptor, and verifies datagram dropping and truncation. Supported instructions include forward jumps (including the unconditional `JA` of class `JMP32` with a 32-bit offset), 32- and 64-bit arithmetic, stack access, and packet reads. The function `bpf_skb_load_bytes` copies packet bytes into the stack or a map value. If the packet is too short, the function zeroes the entire requested range and returns `-EFAULT`. The instruction `BSWAP` swaps bytes in a 16-, 32-, or 64-bit value. With a width of 16 or 32 bits, the high bits of the result are zeroed. The signed instructions `SDIV` and `SMOD` support a register and immediate divisor in 32- and 64-bit operations. When the divisor register is zero, the quotient is zero and the remainder equals the dividend of the corresponding width. The instructions `MOVSX` extend a signed value from a register, and `MEMSX` loads it from the stack or a map value. Source fields of width 8, 16, and 32 bits are supported for a 64-bit result. For a 32-bit `MOVSX`, fields of 8 and 16 bits are allowed, and the upper half of the register is zeroed. For aligned 32- and 64-bit stack words and map values, the atomic operations ADD, OR, AND, XOR, XCHG, and CMPXCHG are available. For a request with instructions or a test packet, 4084 bytes are available in a single IPC message. [Guest example](../os/user/src/bin/linux-bpf-probe.rs)

<a id="проверка-в-эмуляторе"></a>

## Verification in the emulator

From the repository root, execute `make -C os linux-check`. Separate targets are available for a single interface, for example `linux-process-check`, `linux-uring-check`, and `linux-netlink-check`. Each loads the microkernel, the guest program, and the POSIX service into the emulator. The network scenario also loads the network 9P service. The guest code completes the check after observing the result through the public interface. [Build targets](../os/arch/dcpu32/build.mk)


<a id="профилирование-приложений"></a>

### Profiling applications

The command `make -C os bpfprof-check` runs in the emulator checks for request counters `cat`, the thread and descendant profile, latencies, and dynamic library symbolization. In the guest shell, run `/bin/bpfprof /bin/cat /etc/passwd`. The shell is included in image `make -C os shell`. The command passes arguments and the environment to the program, leaves its standard output available, and prints the profile to stderr. For example, `/bin/bpfprof /bin/cat /etc/passwd >/tmp/passwd 2>/tmp/profile` saves the result and the profile separately.

The column `COUNT` shows how many times the selected process (including its threads) called the POSIX service with the given operation code. The numeric code of the guest protocol is given in parentheses. The report includes application load requests during exec. A new child process has a separate observation scope. Before the table, the startup duration and the user and system CPU time accounted for by the kernel in microseconds are printed. The total CPU time includes descendants that the command managed to wait for.

Before exec, the child process attaches an eBPF program of type `BPF_PROG_TYPE_TRACEPOINT` with the DCPU-32 `DCPU_BPF_TRACE_ATTACH_SELF` command. The first u32 of the attribute contains the program fd. The service passes the program three 32-bit read-only fields (PID, TID, and operation code). The identifiers come from the kernel. The eBPF instruction increments a counter in a HASH map. The parent keeps the descriptors open until the application finishes and then reads the map. When the last reference to the program is closed or the effective UID/GID changes, observation stops. [Profiler](../os/programs/src/bin/bpfprof.rs) · [Verification with guest applications](../os/tests/bpfprof.py)


<a id="выборка-cpu-и-задержки"></a>

### CPU sampling and latencies

To run a new program, use `/bin/bpfprof --cpu /bin/my-app аргумент`. For an already running process, use `/bin/bpfprof -p 123`, substituting its PID. Both commands write the report to stderr. When attaching by PID, Ctrl-C ends observation. For launch by command, its exit code is preserved.

| CPU mode parameter | Action |
|---|---|
| `--follow` | Enable child processes and subsequent images after exec. Threads of the selected process are counted by default. |
| `--symbols /sym/my-app` | Add a local ELF with symbols. The parameter can be repeated for multiple applications and libraries. Useful after a file is deleted or a short-lived child exits. |
| `--stack-bytes 1024` | Save up to 1024 bytes of stack per sample. By default 256 bytes, maximum 2048, size a multiple of four. |
| `--interval 500` | Print the accumulated report every 500 ms of guest time. By default the interval is one second. |
| `--duration 5000` | Stop collection after five seconds. When launching a command, the profiler then waits for it to finish. |
| `--timing` | Additionally measure intervals of system operations and scheduling. Records have an operation, TID, and user stack. |

For example, `/bin/bpfprof --cpu --follow --timing /bin/my-app 2>/tmp/profile` saves the stacks of the program and its descendants. The command `/bin/bpfprof -p 123 --interval 500 --duration 5000` produces a series of snapshots of a running process. The kernel checks privileges on attach and on their change. Up to four collectors with separate queues of 64 records are supported simultaneously. Reading occurs while the process is running.

The POSIX service fetches up to 16 records per request from the microkernel and passes each one to a verified eBPF program. The service publishes a batch into the [Sysmem](../os/sysmem.md) ring, which `bpfprof` maps for reading. The utility parses the records and requests the next batch once it has read the previous one. If the queue is empty, it waits 5 ms before requesting again. The eBPF program maintains a HASH map with counts and durations by event type and address or operation code. On completion, the utility reconciles the map's total against the aggregated records. [Ring client](../os/user/src/cpu_profile/stream.rs) · [eBPF program](../os/programs/src/bin/bpfprof/bytecode.rs)

In the `SELF_SAMPLES` table, a sample refers to the function that was executing when the timer interrupt occurred. `STACK_SAMPLES` groups samples by the chain from the highest available frame down to the current function. Rows with PID and TID separate the load of threads. `SAMPLED_USER_US` sums the durations of user-execution segments that ended with saved interrupts. The full accounted time of the launched command remains in the `user_us` and `system_us` rows. For a short program, zero samples are possible. The kernel and the reading process communicate through a bounded buffer. The `dropped` field shows records lost to overflow.

In `--timing` mode, the completed-operations table splits the duration into system CPU time (including the work of the POSIX service on behalf of the thread), IPC wait, waiting for a runnable thread in the queue, and other blocking. The second table gives the same categories by TID, operation, and stack. The sum of the four categories equals the `ELAPSED_US` of the operation. The `[partial]` label indicates a partial interval: for example, collection began while the thread was already waiting for a response, or ended before it woke up. The time refers only to the observed portion.

To show names, pass the `--profile-symbols` parameter to the native linker `dcpu32-ld`. To get source lines and nested inline calls, retain debug information when compiling the program and libraries. To resolve names, the profiler compares the fingerprint of the executable segment. If no suitable table is available, an address is printed. Stack unwinding ends at the boundary of available frame data or a memory snapshot. [In-kernel collection](../os/kernel/src/scheduler/profile.rs) · [Aggregation](../os/programs/src/bin/bpfprof/cpu.rs) · [Stack unwinding](../os/programs/src/bin/bpfprof/unwind.rs)
