English · [Русский](README.ru.md) · [简体中文](README.zh-Hans.md) · [日本語](README.ja.md)

<a id="гостевая-ос-dcpu-32"></a>

# Microkernel and operating system

ARM64 is the primary development target. Start with `make -C os` to build the QEMU image or `make -C os arm64-check` to test and boot it. [ARM64 setup and checks](arch/arm64/README.md) · [Kernel, adapters and services](architecture.md)

## DCPU-32 emulator

This is where the microkernel and the programs it launches live. The emulator executes DCPU-32 instructions. On the developer machine, a separate utility assembles the ELF of the kernel, applications, and services into a boot image. The processor starts at physical address 0 and transfers control to the guest kernel.

9P2000.L was chosen as the basis of the OS file space. The stock command `make -C os shell` launches the shell with an isolated file server. The POSIX service mounts the archive root `/` and the mutable `/tmp` via 9P. `shell-9p` launches the same profile. [9P-based OS architecture](9p.md)

The `make -C os exfat-image` profile mounts an exFAT root. `make -C os exfat-check` checks guest POSIX operations, image persistence, and reading after a restart. [Booting with an exFAT volume](9p.md#корень-exfat)

The `make -C os graphics` command launches a guest GDI example with an amber Hercules SDL3 monitor. The application draws into memory and sends the frame via POSIX and 9P to a separate video driver. [API, boot profile, and pixel verification](gdi.md)

The `make -C os user-window` command launches a USER window subsystem example on top of the same GDI and Hercules. [Window management and input verification](win-user.md)

<a id="первый-запуск"></a>

## First launch

First build the native compiler according to the [rustc instructions for DCPU-32](../tools/rustc-dcpu32/README.md). Building the image requires the same LLVM 23.1.6, GNU Make, Cargo, and the LLVM module built in the repository. From the project root, run

```sh
export LLVM_CONFIG=llvm-config-23
make -C os shell
```

At the shell prompt, create a temporary file and read it with the archive program `cat`.

```sh
printf '%s\n' ready >/tmp/status
cat /tmp/status
exit
```

Cargo stores guest artifacts in `target/os`. A normal build selects only the needed POSIX commands and servers. For graphical clients and the Hercules server, Make invokes the Cargo function `graphics` in a separate call. For `bc`, `compress`, `uncompress`, and `zcat`, Make invokes `text-extras` in a separate call. The exFAT server and formatter use `exfat`. For the host emulator, the SDL3 cache is stored in `target/sdl3`, and the terminal profile uses `target`.

The finished shell files remain in `target/os`. To run again, use

```sh
target/release/dcpu32 run target/os/shell-9p.bin 18446744073709551615 --ram-mib 16 \
    --console --disk-ro target/os/shell.ustar
```

`make -C os shell-direct` launches a comparison profile with direct archive reading. `make -C os run` launches a separate microkernel check. It outputs `microkernel: init`, `EBADF ok`, and `console: stopped` and saves the image `target/os/system.bin`.

The stock `shell.ustar` contains the files `/etc/passwd` and `/etc/group` with the entry `root` for UID and GID 0. In the shell, `id` shows the name. The launch profile passes `HOME=/root`, so `cd` and `cd ~root` open `/root`. The archive root is available for reading. For writing, use `/tmp`. `make -C os shell-check` builds the emulator, both images, and the archive, boots each shell, and compares the output of the guest commands. This check is also part of `make -C os check`. [Source files](rootfs/etc) · [End-to-end check](tests/shell-root.py)

In the guest shell, `man ctags` shows a command description, and `man -k 'source|terminal'` searches the short descriptions. The reference is read from `/usr/share/man/commands.tsv` using ordinary POSIX file calls. When outputting to the terminal, pages pass through the `PAGER` command or through `/bin/more`. The directory contains the first set of pages. [Command directory](rootfs/usr/share/man/commands.tsv) · [man program](programs/src/bin/man.rs) · [Guest check](tests/man.py)

<a id="как-найти-нужный-код"></a>

## How to find the right code

| Directory | What to change in it |
|---|---|
| [image/](image/src/main.rs) | Preparation of the boot image on the host. The utility uses a shared ELF loader and places the kernel, page tables, stacks, and initial task descriptors in RAM. |
| [abi/](abi/src/lib.rs) | Boot block format and shared constants for the kernel, image, and user server. |
| [arch/dcpu32/](arch/dcpu32/entry.s) | The first instructions after reset, trap entry, and return from it. This is where hardware registers are switched, including the page table root. |
| [kernel/](kernel/src/scheduler.rs) | Task states, scheduling, message passing, and wake conditions. [Rust entry points](kernel/src/dcpu32/main.rs) connect these rules to the processor code. |
| [user/](user/src/lib.rs) | Client functions, request format, terminal discipline, and file reading. The [interface for Rust and C](user/README.md) describes the headers, static library, and disk mounting. The runnable processes are in [bin/](user/src/bin). |
| [user/src/filesystem.rs](user/src/filesystem.rs) | File namespace. The archive root is served by [archive.rs](user/src/archive.rs), and changes in `/tmp` are performed by [tmpfs.rs](user/src/tmpfs.rs). |
| [user/src/ninep/](user/src/ninep.rs) | 9P2000.L frames, session state, and archive export. The host test calls the handler directly. |
| [programs/](programs/README.md) | The shell and utilities launched as ordinary processes. This is where `sh`, `cat`, `wc`, and `unlink`, their entry points, and command verification through a channel are located. |
| [rootfs/](rootfs/etc) | Source files of `/etc` for the stock shell disk. The packaging rules are in the [Makefile](Makefile). |
| [tests/](tests/boot.py) | End-to-end checks of the finished images and user isolation on the real emulator execution path. |
| [net/](net/src/ethernet.rs) | PIO Ethernet adapter for the user TCP/IP stack. |

<a id="гостевой-tcp"></a>

## Guest TCP

`make -C os tcp-check` builds a separate [network process](net/examples/tcp-echo.rs) and launches it via `os-image --network DRIVER.elf`. The builder maps the Ethernet page only to this process with read and write permissions. The process polls the device by the monotonic clock and services IPv4/TCP on `10.77.0.2:8080`. The guest client goes through 9P2000.L messages in the same task and returns data over TCP. The [end-to-end test](tests/tcp.py) checks session access rights, ARP, checksums, and two TCP connections accepted by a single listener. Both streams continue working after the listener is closed.

The [TCP export](net/src/ninep.rs) allocates a session when `tcp/clone` is opened and returns its number when the control fid is read. The `bind IPv4!PORT` command in `tcp/N/ctl` reserves a local address and port. The address `0.0.0.0` leaves the choice to the interface, and port `0` allocates a free ephemeral port. `tcp/N/local` and `tcp/N/remote` return six bytes each. The first four contain the IPv4 address, the last two contain the port in network order. For an accepted connection, the local address is concrete even after the listener is bound to `0.0.0.0`. The remote address before connection establishment returns `ENOTCONN`. For an outgoing connection, write `connect IPv4!PORT` to `tcp/N/ctl`. To accept connections, write `listen PORT BACKLOG`. Opening `tcp/N/accept` with `O_RDWR` extracts the oldest connection and returns the control fid of the new session. If the queue is empty, the operation returns `EAGAIN`. The listener state in `tcp/N/status` changes from `listen` to `listen-ready` when there is a connection to accept. `tcp/N/data` transfers the stream, and the `hangup` command terminates it. Closing the listener's last fid frees the queue. Already accepted connections retain their own fids.

The pool holds four TCP sockets in total, including listeners, pending and accepted connections. The queue depth is limited to the range from one to three and by the available sockets. `announce PORT` preserves single-connection mode. The stock POSIX service opens streaming `AF_INET` sockets through this export when booting with `--network-service`. Applications can bind a socket, enable listening, accept an incoming connection, and obtain its addresses. A blocking `accept()` waits without holding a request to the network service. If copying the address fails, the connection remains available to the next call. [Connection acceptance check](tests/network-accept.py) An outgoing `connect()` waits for the TCP handshake or returns `EINPROGRESS` for a non-blocking socket. After a failure, `SO_ERROR` returns an error once. The file `tcp/N/connect-result` returns a single errno code in `u32` little-endian format. `ENOTCONN` means there has been no outgoing connection yet, `EINPROGRESS` means waiting for the handshake, and zero means a successful connection. Other values preserve the reason for the failure. IPv4 descriptors transfer data via `read()`, `write()`, `readv()`, `writev()`, `send()`, and `recv()`. The POSIX service keeps one `data`-fid open for the shared socket description. If copying data into the application's memory fails, the data is preserved for the next read. `poll()` and `select()` obtain the current state via `tcp/N/events` as a 16-bit little-endian mask. The POSIX service also accounts for saved bytes and connections left over after a copy failure. An incoming FIN makes the read ready for EOF, leaving the opposite write direction open. `shutdown()` writes `shutdown read`, `shutdown write`, or `shutdown both` to `tcp/N/ctl`. Closing the read discards the saved data in the POSIX service and the TCP session, and subsequent reads return EOF. Closing the write sends FIN after the bytes already accepted for sending and leaves reading available. The state applies to all descriptors of the same socket. `sendmsg()` and `recvmsg()` transfer TCP bytes through the same `data`-fid. The microkernel checks the list of `iovec`, and the POSIX service preserves a single timeout at `MSG_WAITALL`. The reserved control data buffer is compatible with receiving bytes; sending `SCM_RIGHTS` over IPv4 returns `EOPNOTSUPP`. [Guest data exchange check](tests/network-stream.py) [Guest outgoing TCP check](tests/network-connect.py) [Guest POSIX API check](tests/network-posix.py) [Ethernet PIO](../docs/platform.md#ethernet-pio) · [Division of responsibility in 9P](9p.md#диалект-и-границы)

`os-image --network-service network-server` launches the [9P network service](net/src/bin/network-server.rs) with its own address space and private mappings of Ethernet and the random number source. When starting the emulator, enable the device with the `--ethernet LOCAL_ADDR PEER_ADDR` parameter. The service receives frames from the POSIX intermediary via IPC and services the network device when the monotonic timeout expires. The [IPC check](tests/network-ipc.py) loads a separate application and a test POSIX intermediary, opens a TCP session via 9P, and verifies denial of direct access by the application.

One cycle of the network service processes up to eight incoming frames and performs up to eight passes of outgoing processing. The service alternates which direction it starts the cycle with. With a single transmit slot, this gives a turn both to immediate responses to incoming frames and to data already queued. After a batch of frames, the service updates the TCP session states and returns to receiving 9P requests. [Polling implementation](net/src/ninep.rs)

<a id="гостевой-udp"></a>

## Guest UDP

The network service with `--network-service` publishes UDP alongside TCP in the same 9P tree. Opening `udp/clone` with `O_RDWR` allocates one of the four sessions and returns the control fid. The session number is read from it. The `bind IPv4!PORT` command in `udp/N/ctl` binds an address and port. The address `0.0.0.0` accepts frames for any local address, and a zero port is chosen from the ephemeral range. The first send from an unbound session also allocates an ephemeral port. `udp/N/local` returns four bytes of address and two bytes of port in network order. `udp/N/events` returns a 16-bit little-endian readiness mask.

An operation with zero offset in `udp/N/data` transmits a single packet. The first six bytes contain the destination address on write and the sender address on read. The remaining bytes contain from 0 to 1472 bytes of payload. An empty queue returns `EAGAIN`. A read buffer that is too short returns `EMSGSIZE` and preserves the packet in the queue. The POSIX service receives the whole packet via 9P and holds it until it is successfully copied. Guest applications have access to `AF_INET/SOCK_DGRAM` sockets with `bind()`, `sendto()`, `recvfrom()`, `sendmsg()`, `recvmsg()`, and `poll()`/`select()`. An empty datagram preserves the sender address. `MSG_PEEK` preserves the whole packet, and `MSG_TRUNC` allows requesting the original length. In Rust, use `sendto_ipv4()`, `recvfrom_ipv4()`, `sendmsg_to_ipv4()`, and `recvmsg_from_ipv4()`. The POSIX intermediary services up to four open network descriptions in total for TCP and UDP.

UDP `connect()` writes `connect IPv4!PORT` to `udp/N/ctl`, allocating a local port if necessary and choosing the source address. `udp/N/remote` returns the selected peer. Regular `send()`, `write()`, `writev()` and `sendmsg()` use this address. An explicit assignment in `sendto()` applies to only one send. The network service admits only datagrams from the selected address and port on receive. When the peer changes, a packet from the previous address saved after `MSG_PEEK` is discarded. `connect(AF_UNSPEC)` sends `disconnect` and removes the filter while keeping the local binding. [POSIX UDP guest check](tests/network-udp.py) [TCP and UDP end-to-end test over IPC](tests/network-ipc.py)

<a id="ipv6-в-сетевой-службе"></a>

### IPv6 in the network service

The `tcp6` export serves POSIX `AF_INET6` stream sockets. It uses the same pool of four TCP sessions as `tcp`, with independent port binding in each family. The files `local` and `remote` return 16 bytes of the IPv6 address and two bytes of the port in network order. The sockets support incoming and outgoing connections on the configured Ethernet interface. [TCP IPv6 guest check](tests/network-tcp6.py)

The file `reuseaddr` in sessions `tcp`, `tcp6`, `udp` and `udp6` contains one byte with the value `SO_REUSEADDR`. The default value is zero. For TCP, the server checks for binding overlap at `bind` and again at `listen`, and an accepted session inherits the listener's setting. For UDP, rebinding is taken into account when delivering datagrams. [UDP recipient selection](user/README.md#датаграммы-ipv6)

The standard network service assigns the interface `eth0` the static addresses `fd77::2/64` and `fe80::2/64` and index 1. It responds to neighbor discovery requests for both addresses. An IPv6 TCP listener bound to `::` with default settings accepts connections on both IPv6 addresses through a single queue and can operate simultaneously with an IPv4 listener on the same port. When zero is written to `tcp6/N/v6only` before binding, this listener also accepts connections on the IPv4 address `10.77.0.2` through the same queue. The file contains one byte, 0 or 1. The 9P file `interfaces` contains a four-byte little-endian index and 16 bytes of the name with a terminating NUL. The POSIX service uses this file to enumerate and validate interface indices.

The `udp6` export uses the same pool of four sessions as `udp`. A session is opened via `udp6/clone`, and the commands `bind ::!8081` and `connect fd77::1!32000` use the `адрес!порт` syntax. The session identifier is available only in its family's tree.

The files `udp6/N/local`, `remote` and `data` use a 18-byte prefix. It contains 16 bytes of the IPv6 address and two bytes of the port in network order. After the prefix, `data` contains up to 1452 bytes for IPv6 or up to 1472 bytes for IPv4, represented by the address `::ffff:a.b.c.d`. The file `udp6/N/v6only` yields one byte, 0 or 1. The default value is 1. Writing zero before binding enables IPv4 and IPv6 in a single session. The network service distributes datagrams among queues taking into account the family, address and destination port. The file `broadcast` in sessions `udp` and `udp6` contains one byte with the value `SO_BROADCAST`. Writing one enables sending to broadcast IPv4 addresses. [POSIX datagram sockets](user/README.md#датаграммы-ipv6) · [9P guest check](tests/network-ipc.py)

<a id="каталог-процессов-proc"></a>

## Process directory /proc

Run `make -C os shell` and execute `ps`, then `cat /proc/1/status`. The number 1 denotes the PID of the shell of the standard image. The exFAT profile also mounts `/proc`, including when the disk is mounted below the root.

The directory contains numeric PIDs visible to the calling application. In each PID directory, the file `status` is available read-only. It yields the lines `Name`, `State`, `Pid`, `PPid`, `Pgid`, `Sid`, `Uid`, `Gid` and `Nice`. `Uid` and `Gid` each contain two numbers, the real and effective identifiers. The state is encoded as `R` for a runnable process, `S` for a waiting one, `T` for a stopped one and `Z` for a zombie. Control and non-ASCII bytes in the name are conveyed by the `?` sign.

The POSIX service sends a 9P request to the file server. The [process export](user/src/ninep/boot/proc.rs) forms text from a [microkernel snapshot](kernel/src/scheduler/process.rs). The visibility rule matches `ps`: UID 0 sees all user processes, other users see processes with a matching real or effective UID. An open descriptor is re-checked on read and metadata request. After a process terminates and is reaped, its file can no longer be opened, and operations through the remaining descriptor return `ENOENT`. Each read takes a new snapshot, so values may change when reading in parts.

`make -C os check` runs a [guest check](user/src/bin/archive-posix-probe.rs) via the standard IPC and 9P. It checks reading and listing, changing the UID with open descriptors, and the invalidity of an old PID after a task slot is reused.

<a id="как-строка-попадает-на-экран"></a>

## How a line reaches the screen

1. [init](user/src/bin/init.rs) calls `write(1, bytes)`. The number 1 denotes the process's standard output.
2. The client library packs the descriptor and bytes into registers and executes `SYS`. On a system call, the processor enters kernel mode.
3. The kernel saves the client's registers, delivers the request to the server and blocks the client until the response. The server has its own stack and its own page table.
4. The [POSIX service](user/src/bin/platform/posix.rs) validates the descriptor and sends `Twrite` to the local 9P terminal export. That passes the bytes to the virtual UART. The application receives the number of bytes written or an error code.

To check, run `make -C os check`. A separate test process attempts to write a byte directly to the UART. The test checks the hardware exception code, the device address and the subsequent execution of the server. The main image terminates the client normally. A separate check delivers hardware ticks, preempts both tasks and verifies the restored registers and address spaces. The timer quantum is 10 ms of model time.

<a id="как-запускается-новая-программа"></a>

## How a new program is started

The [guest example](user/src/bin/spawn-probe.rs) calls `posix_spawnp` from the [user library](user/src/spawn.rs). The child applies the attributes and descriptor actions, then passes the path via `execve` to the POSIX service. In the 9P profile, the service resolves the path and reads the ELF from the 9P server. The microkernel prepares the new image in new physical pages, then switches the process to it. On error, the current image continues to run. `make -C os check` runs this scenario on both profiles. [Rust example and C rules](user/README.md#запуск-дочернего-процесса) · [Program lookup and script launch](user/README.md#поиск-программы-и-запуск-сценария) · [C program entry](user/README.md#запуск-c-программы)

<a id="несколько-приложений-в-образе"></a>

## Multiple applications in one image

The `os-image KERNEL.elf CLIENT.elf SERVER.elf OUTPUT.bin [CLIENT.elf ...]` utility accepts up to seven applications and one POSIX server. Additional ELFs are specified after the output file. Each process has its own stack and page table. The server creates for each client a descriptor table with the standard streams 0, 1 and 2.

After the profile parameters and before the additional ELFs, `--arg VALUE` and `--env NAME=VALUE` can be repeated. The utility forms `argv[0]` from the name of the first client ELF and places its arguments and explicitly specified environment into a private startup block. The microkernel passes the block address in register A of the first client. For a launch without these parameters, the protocol uses A = 0. [Startup block format](../docs/abi.md#6-начало-исполнения) · [Image utility](image/src/main.rs) · [Environment inheritance check](tests/boot-arguments.py)

The end-to-end test loads two instances of the same ELF. Both close stdout in their own tables. One receives an exception for accessing a disk page, after which the other continues running. The server handles one request at a time. While it waits for input on the current request, the other clients' requests sit in the queue. [Two-client test](tests/multi-client.py)

<a id="как-приложение-запускает-другую-программу"></a>

## How an application launches another program

The [client example](user/src/bin/exec-probe.rs) calls `execve` with a file name, arguments and environment. The [POSIX server](user/src/server.rs) finds the file and checks the execute permission. The [kernel loader](kernel/src/dcpu32/exec.rs) validates the ELF and assembles the launch block. The [scheduler](kernel/src/scheduler.rs) switches the address space after the server's successful response, and the [new program](user/src/bin/exec-target.rs) reads the launch block. `make -C os check` builds both programs for DCPU-32 and runs this scenario on the emulator.

<a id="как-процессы-передают-данные-через-канал"></a>

## How processes pass data through a pipe

The [pipe example](user/src/bin/pipe-probe.rs) calls `pipe`, creates child processes and redirects their stdout through `dup2`. The [descriptor table](user/src/descriptors.rs) stores references to both ends. The [pipe queue](user/src/pipe.rs) stores the bytes, and the [request handler](user/src/server/pipe_io.rs) assembles a record from IPC messages and resumes a deferred read or write. The kernel manages waiting for the response and notifies the server when the process terminates. [Emulator check](tests/pipe.py)

<a id="как-процесс-ждёт-по-таймеру"></a>

## How a process waits on a timer

The [example](user/src/bin/clock-probe.rs) calls `nanosleep` via the [library](user/src/time.rs). The [board driver](kernel/src/dcpu32/interrupts.rs) reads the microsecond counter, and the [scheduler](kernel/src/scheduler/clock.rs) removes the process from execution until the specified deadline. If there is nothing left to run, the kernel waits for an interrupt in `WFI`. The timer wakes it at the nearest deadline. A caught signal can move a sleeping process to ready earlier. `make -C os check` checks this scenario in the emulator with both file profiles. [Rust and C interface](user/README.md#часы-posix-и-ожидание)

<a id="abi-загрузочного-образа"></a>

## Boot image ABI

In physical RAM at address `0x1000` there are records of three 32-bit little-endian words each. The record fields are the page table root, the entry address and the top of the user stack. The number of records is stored at address `0x1060`, the first free physical address at `0x1064`, and the set of boot services at `0x1068`. Starting at `0x106c`, the names of the input ELF files are stored, 32 bytes per record. The first record belongs to the client with PID 1, the second to the POSIX service with PID 2. With a zero set of services, it receives the UART and PIO disk pages, and additional clients receive PIDs from 3 to 8. Bit 0 of the service set allocates PID 3 to the archive server and passes it the PIO disk page. Each ELF receives its own physical frames. The kernel stack occupies `[0x300000, 0x310000)`. [Shared ABI constants](abi/src/lib.rs) · [ISA and MMU](../docs/isa.md) · [Platform](../docs/platform.md)

| EX on SYS | Operation | Registers |
|---|---|---|
| 0 | Terminate the current process | A contains the exit status. The microkernel removes all tasks of the process and reports a single status to the parent by PID. |
| 1 | Call a server and wait for a response | A specifies the endpoint. B, C, X, Y contain the four request words. |
| 2 | Receive a request | The kernel returns the sender ID in A and the message in B, C, X, Y. |
| 3 | Reply to a waiting client | A specifies the recipient. B, C, X, Y contain the response. |
| 4 | Wait for a UART interrupt | Available to the server while handling a request. The kernel enables the UART line for the duration of the wait. |
| 5 | Prepare a child | The server specifies the client PID of the current request in A. The kernel stores the result in B. The child is allowed to execute after the server's successful response. |
| 6 | Wait for a child | A selects a PID, a group or all children according to the rules of `waitpid`. B specifies the combination of `WNOHANG`, `WUNTRACED` and `WCONTINUED`. On success, B contains the PID and C the status. On error, B contains the error code. |
| 7 | Prepare a new client image | Available to the POSIX server for the current request. A contains the client PID. B and C specify the address and length of the ELF, X and Y the address and length of the string block in the server's memory. |
| 8 | Defer the response | The POSIX server specifies the client PID of the current request in A. The kernel leaves the client blocked and allows the server to receive the next request. Flag 1 in B specifies interruption by a signal handler regardless of `SA_RESTART`. |
| 9 | Receive a request or kernel event | Analogous to operation 2 with kernel events. In the response with A = 0, register B contains the PID and C specifies the event. 0 means process termination, 1 cancellation of a deferred IPC due to a signal, 2 UART readiness. In the request, bit 0 in B enables the UART IRQ for the duration of the wait. Bit 1 specifies an absolute monotonic deadline in C/X with response 4. Bit 4 adds an absolute deadline by `CLOCK_REALTIME` in Y/A with response 8. Deadlines are measured in microseconds. The network service has available a monotonic deadline wait with B = 2 and A/Y = 0. If a deadline coincides with a queue, the request is issued first. |
| 10 | Call a server with a buffer for writing | A contains the server PID. B and C are passed as request words, X specifies the destination address in the client's memory, Y the size from 1 to 4096. The server receives Y and zero instead of X. |
| 11 | Write to the client's buffer | For the current request with write permission and for a deferred request in the POSIX service with the same permission. A passes the client PID, B the source address at the server, C the number of bytes. The kernel validates all affected pages before the first write. After one successful transfer, the server replies in the usual way. |
| 12 | Call a server with a buffer for reading | A contains the server PID. B and C are passed as request words, X specifies the source address in the client's memory, Y the size from 1 to 4096. The server receives Y and zero instead of X. |
| 13 | Read the client's buffer | Only for the current request with operation 12. A passes the client PID, B the destination address at the server, C the number of bytes. The kernel validates reading the source and writing the destination. |
| 14 | Get PGID | A passes the process PID or 0 for the current process. The PGID is returned in B. |
| 15 | Change PGID | A contains the PID, B the PGID. Zeros select the current process and the PID of the selected process respectively. |
| 16 | Get SID | A passes the process PID or 0 for the current process. The SID is returned in B. |
| 17 | Create a session | The SID of the new session is returned in B. |
| 18 | Get parent PID | The parent PID is returned in B. |
| 19 | Get or set a handler | A contains the signal number. B specifies the action or `0xffffffff` for reading. C contains the mask, X the flags, Y the return address from the handler. The previous setting is returned in B, C, X. |
| 20 | Read or change the mask | A specifies the operation on the mask, B — the signal set, C — the change flag. The previous mask is returned in B. |
| 21 | Get pending signals | The set of blocked pending signals is returned in B. |
| 22 | Send a signal to self | The signal number is passed in A. |
| 23 | Return from handler | The kernel restores the saved registers and mask of the current process. |
| 24 | Reply to client with a signal | Available to the POSIX server for the current or a deferred request. A specifies the client PID. B, C and X carry the reply, Y specifies the signal. The kernel queues the signal before the client returns. |
| 25 | Exchange request and reply in a single buffer | For the application, A contains the PID of the POSIX service, B — the operation, C — the length of the request prefix. For a file server call by the POSIX service, A contains the PID of the file server, B — the request length. X contains the address hidden from the service, Y — the capacity. The capacity limit for communication between the POSIX service and the file server is 4120 bytes, for other calls — 4096 bytes. The server reads the exact request length once via operation 13, then may write the reply once via operation 11. In the reply of operation 3, B contains the error code, C — the result size. Address `0x80000000` is permitted only to the POSIX service and selects the network server from the boot profile. On delivery, the kernel substitutes into C the client PID of the active POSIX request or zero. If the POSIX service passed the value `0xffffffff` in C, the kernel uses the PID of the service itself. This allows serving a 9P fid shared by several descriptors or processes. |
| 26 | Send a signal to processes | A contains a signed PID or group selector. B contains the signal number. When B = 0, the kernel checks existence and permissions. |
| 106 | Send a signal to the other processes of its group | B contains the signal number. The kernel applies the same permission checks as in operation 26 and excludes the process of the calling thread. |
| 27 | Reply to client with UID | Only for the current request to the POSIX server. A specifies the client PID. B, C and X pass the real, effective and saved UID, Y is reserved with the value 0. The kernel updates the UID before the client returns or the prepared image starts. |
| 28 | Confirm cancellation | The POSIX server calls after cancelling a deferred operation without new side effects. A contains the client PID. The kernel wakes the client to deliver a signal or terminate the thread on the cancellation request. |
| 29 | Read or change the console foreground group | Only the POSIX server for the current request. A contains the client PID, B specifies 0 for reading or the target PGID. The kernel verifies the session. On read, B returns the PGID, and C — the SID of the controlling console. |
| 30 | Send a signal from the console | Only the POSIX server. Register B specifies `SIGINT`, `SIGQUIT`, `SIGTSTP` or `SIGWINCH`. Zero means `SIGINT`. The kernel sends the signal to the foreground group of the controlling session. |
| 33 | Read the monotonic clock | The low and high words of the microsecond count (64 bits) are returned in B and C. |
| 34 | Suspend the process until a deadline | A specifies the mode (0 for a duration, 1 for a monotonic deadline, 2 for a calendar deadline). B and C specify the low and high words of the microsecond count. On interruption, B contains `EINTR`, C and X contain the remainder of the relative wait. |
| 35 | Read the calendar clock | The low and high words of the Unix microsecond count are returned in B and C. |
| 36 | Set the calendar clock | B and C accept the low and high words of the Unix microsecond count. Effective UID 0 is required. The scheduler recalculates absolute calendar waits. |
| 37 | Wait for a signal handler | A equals 0 to wait with the current mask or 1 for a temporary mask in B. Returning from the handler restores the original mask and ends the wait with `EINTR`. |
| 38 | Accept a blocked signal | A contains the set. Returns the signal number in B and removes it from the pending set. The library repeats the call after a foreign handler. |
| 39 | Schedule `SIGALRM` | A specifies the duration in seconds. Zero cancels the deadline. B returns the previous remaining time, rounded up to a second. |
| 40 | Interruptible exchange with the POSIX service | Like the buffer exchange with the POSIX service, with a temporary signal mask in A. The original mask is restored on return. If a signal handler is running under the temporary mask, the exchange ends with `EINTR`. |
| 41 | Request with write by buffer list | A equals the PID of the POSIX service. B and C pass the request. X points to an array of pairs `(адрес, длина)` of two 32-bit words. Y contains the number of pairs from 1 to 16. The service receives the total length in Y. |
| 42 | Request with read by buffer list | Same format. The kernel permits copying toward the POSIX service. For both operations, bit 31 of register Y selects the form with an explicit offset. X then points to 12 bytes with a 64-bit offset and a 32-bit address of the pair array in little-endian. Bit 30 adds one pair at the start of the array beyond the specified number of main pairs. The prefix is included in the total length and is checked together with the other buffers. |
| 43 | Map anonymous memory | A specifies the address or hint, B — the length in bytes, C — the permissions, X — the flags. On success, B contains the mapping address. |
| 44 | Unmap | A and B specify the start and length. |
| 45 | Change mapping permissions | A and B specify the start and length, C contains the new permissions. |
| 46 | Get processor time | A contains the number of ticks since boot. B and C return the user and system time of the calling process, X and Y — the accumulated time of the children. |
| 47 | Get a child process event | A contains the ID, B — the flags, C — the selector type `waitid`. On success, B, C, X and Y contain the PID, the code `CLD_*`, the full status and the real UID. With `WNOHANG` and no event, all four registers are zero. On error, B contains the error code. |
| 48 | Read or set the alternate signal stack | A equals 0 to query or 1 to change. B, C and X specify the address, size and flags. On success, these registers contain the previous state. |
| 49 | Accept a blocked signal with data | A contains the mask, B and C — the relative timeout in microseconds, X — the mode (0 without timeout, 1 with timeout, 2 invalid timeout). On success, B, C, X, Y return the signal number, the reason code, the PID and the real UID, A — the child status or the value for `SI_QUEUE`. |
| 50 | Queue a signal to a process | A contains the PID, B — the signal number, C — 32 bits of `union sigval`. A zero number checks the existence of the process and permissions. |
| 51 | Create a process timer | A specifies the clock, B — the notification method, C — the signal number and X — the notification value. B returns the identifier. |
| 52–56 | Manage a timer | A contains the identifier. 52 deletes the timer. 53 reads the remaining time and interval. 54 and 55 set a relative or absolute deadline, accepting the deadline in B/C and the interval in X/Y and returning the previous values. 56 returns the number of missed expirations in B. Time is passed in microseconds. |
| 57 | Get state for `setjmp` | B returns the handler stack depth, C — the current signal mask. |
| 58 | Restore state for `longjmp` | A points to a buffer of 11 words. B contains the result of the resumed call, zero is replaced by one. The kernel restores the registers and handler state until the next signal delivery. [Buffer format](user/src/ffi/jump.s) |
| 59 | Get precise processor time | A equals 0 for the current process or −1 for terminated children whose status has already been collected. B/C and X/Y return the user and system time in microseconds, low word first. |
| 60–61 | Read or change the CPU limit | B and C contain the soft and hard limits in seconds. The number `0xffffffff` denotes no limit. |
| 62–63 | Read or change the address space limit | B and C contain the soft and hard limits in bytes. The number `0xffffffff` denotes no limit. |
| 64–66 | Read or change the nice value | In 64 and 65, register A contains the selector `PRIO_*`, B — the identifier. In 65, register C contains the new value. In 66, register B contains the increment for the current process. Operations 64 and 66 return the signed result in B. |
| 67 | Change the nice value of each selected process by the given amount | A contains the selector `PRIO_*`, B — the explicit identifier, C — the signed increment. `PRIO_USER` selects by saved UID. |
| 68 | Snapshot the state of visible processes | A points to a writable buffer, B specifies the capacity in records, up to 32. Input C selects the format. Format 0 occupies 80 bytes. Format 1 adds the real and effective GIDs and occupies 88 bytes. To format 1, format 2 adds the virtual memory size in KiB (92 bytes), and format 3 — the process creation time in microseconds since the Unix epoch (96 bytes). Format 4 extends format 3 with the memory size in KiB, flags and wait code (104 bytes). On success, B contains the number of records, and C contains the record size for formats 1–4. If the capacity is insufficient, the buffer is preserved and `EOVERFLOW` is returned. [Record format](abi/src/process.rs) |
| 69 | Reply to client with UID and GID | Only for the current request to the POSIX server. A specifies the client PID, B points to five 32-bit little-endian words in the server's memory. The words contain the real, effective and saved UID, then the real and effective GID. The kernel updates the identifiers upon confirmation of the call or start of the prepared image. |
| 70 | Read the original program arguments | A contains the PID, B — the buffer address, C — its size. B returns the number of bytes written, at most 256. The arguments are separated by NUL, the last argument may be truncated. The environment is not included in the buffer. |
| 79 | Read the file range pending writeback | Only the POSIX server. B contains the mapping reference number, C, X and Y equal zero. The reply B/C contains the aligned file offsets of the start and the excluded end. The request does not confirm preservation. [Mapping ABI](abi/src/vm.rs) |
| 80 | Read the offset of the current vector request | Only the POSIX server. A contains the PID of the current client, B equals 1 for writing to the client's buffers or 0 for reading from them. C, X and Y equal zero. The reply B/C contains the low and high halves of the saved offset. |
| 83 | Read the identifier of the running system | A points to 325 bytes in the calling process's memory. The kernel returns five strings of 65 bytes, including terminating NULs and zero padding, in the order `sysname`, `nodename`, `release`, `version`, `machine`. If any part of the buffer is not writable, the call returns `EFAULT` without modifying the buffer. [Record format](abi/src/utsname.rs) |
| 84 | Check a memory usage hint | A contains the aligned address, B — the length in bytes, C — the value `POSIX_MADV_*`. The kernel checks the calling process's mappings. An empty range is allowed. A missing mapping or a range overflow yields `ENOMEM`. [Mapping ABI](abi/src/vm.rs) |
| 85 | Read the CPU clock of a process | A contains the full PID with the slot generation or zero for the caller. B/C return the low and high words of the sum of user and system microseconds, X — the full PID. The kernel checks the caller's right to read information about the process. [CPU accounting](kernel/src/scheduler/accounting.rs) |
| 86 | Map shared anonymous pages | Only the POSIX server for the current client. A specifies the client PID, B — the address of the pages in the server's memory, C — the length, a multiple of the page size, X — the destination address or zero for the kernel to choose, Y — `PROT_READ` or `PROT_READ \| PROT_WRITE`. The destination range must be free. |
| 87 | Unmap shared anonymous pages | Only the POSIX server for the current client. A specifies the client PID, B — the address, C — the length, a multiple of the page size. X and Y equal zero. The kernel checks each page of the range before unmapping. |
| 90 | Reserve or deliver a service signal | Only the POSIX server. A contains the recipient PID. B = 0 reserves a slot for the signal, B = 0xffffffff cancels the reservation. When the signal number is passed in B, registers C, X and Y contain `sigval`, the PID and the real UID of the sender. The kernel uses the reservation and queues the signal with code `SI_MESGQ` to the recipient. |
| 91 | Get the current task identifier | B returns the task identifier together with the slot generation. Mutexes `ERRORCHECK` and `RECURSIVE` use it to verify the owner. |
| 92 | Release a word and wake waiters | A contains the address of an aligned word in writable memory, B — the expected value. The kernel compares the value, writes zero and wakes tasks waiting on the same physical word via the shared operations 81 and 93. On mismatch, it returns `EAGAIN` without writing or waking. |
| 93 | Release a word and begin waiting | A points to six words in the client's memory. They contain the address of the wait word, the address and expected value of the word to release, the clock and the timeout in microseconds as two 32-bit words. The clock selector matches operation 81. B = 1 enables cancellation for a condition variable. In this mode, a zero release address preserves the recursive mutex acquisition. `EINTR`, `ETIMEDOUT` and `ECANCELED` mean that the requested release has already occurred. |
| 94 | Get the PID of the current process | No input arguments. B contains the PID of the calling task's process. This call is served by `getpid()` in Rust and C. [Process ABI](abi/src/process.rs) |
| 95 | Receive a request with the sender's PID | The arguments and kernel events match the 9 operation. For a request, EX contains the process PID, A is the task identifier for the reply, B/C/X/Y is the message. For an event, EX and A are zero. An error is returned in EX = −1. POSIX server only. [Process ABI](abi/src/process.rs) |
| 96 | Send a signal to a thread | A contains the task identifier of its own process, B is the signal number. Zero checks whether the task exists. |
| 97 | Create a task in the client's process | POSIX service with an active request only. A specifies the calling task's identifier, B is the entry address in U mode, C is the stack upper bound aligned to 16, X is the argument, in Y bit 0 specifies a detached thread. Bits 8–15 contain the number of pages the kernel frees on exit, including the guard page. The mapping ends at the page boundary obtained by rounding C up. Zero leaves the stack at the application's disposal. The remaining bits are reserved. The kernel zeroes the initial argument area and TCB in the client's writable memory. On success the client receives a reply with the task identifier in C. On error the service retains the request to reply to the client. |
| 98 | Terminate the worker thread | The POSIX service passes the sender identifier of the active request in A and the thread result in B. The process's other tasks continue running. If there are no live neighbors, the kernel returns `EXIT_LAST_THREAD` to the client in C. The library calls `exit(0)` on the last thread's stack. When the initial thread exits, the remaining threads retain the process PID, address space and timers. The exit value of the initial thread is available via `pthread_join`. |
| 99 | Wait for a thread | A specifies the identifier of a thread in its own process. B returns its 32-bit result to one waiter. A repeated request to a freed worker thread slot yields `ESRCH`, to a retained initial thread record — `EINVAL`. |
| 100 | Detach a thread | A specifies the identifier of a thread in its own process. The result of a terminated thread is freed immediately, of a running one — on exit. If the result is already awaited or the thread was previously detached, `EINVAL` is returned. |
| 107 | Wait for a semaphore token | A contains the address of the semaphore word to be written. C, X and Y specify the clock and absolute deadline as in the 81 operation. If the word's state changed before the wait was registered, the call returns `EAGAIN`. A successful return means one token was acquired. |
| 108 | Post a semaphore token | A contains the address of the word, B — the expected value with the `SEM_CONTENDED` flag. The kernel compares the word and in the same trap passes the token to one waiter or increments the counter. On mismatch `EAGAIN` is returned. [Synchronization ABI](abi/src/sync.rs) |
| 109 | Manage deferred thread cancellation | B selects a cancellation request for a thread in its own process, a state change, or an explicit cancellation point. A specifies the TID, the new state, or zero respectively. The kernel returns `ECANCELED` at the cancellation point so that libc performs the thread cleanup. [Process ABI](abi/src/process.rs) |
| 116 | Send a POSIX request with a temporary signal mask | A specifies the temporary mask, B/C/X/Y pass the ordinary request to the POSIX service. The kernel applies the mask before the service processes the request and restores the previous one after the wait. If the service has already completed the operation, the client receives its result. The shell uses this call for reads interrupted by Ctrl+C. [Request ABI](abi/src/lib.rs) |
| 117 | Read the last calendar clock change | A returns 1 if a change is present, B/C and X/Y contain the previous and new values in Unix microseconds, low word first. Before the first change all five registers are zero. |

`ps -o args` shows the prefix of the original `argv` saved at `exec`. The request sees the image of the specified PID as of the time of reading. The arguments are available to the process itself, to the superuser, and to processes with the same effective UID, if the target's real, effective, and saved UIDs match at startup and at read time, and its real and effective GIDs are equal. If there are no arguments or no access, `ps` shows the command name in square brackets. [POSIX ps](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ps.html)

On entry to the signal handler, A contains the signal number, and L — the address of the return procedure from the 19 operation. With the `SA_SIGINFO` flag, B and C additionally point to `siginfo_t` and `ucontext_t` in the user stack. The objects occupy 32 and 88 bytes respectively and lie immediately after the 16 bytes reserved for arguments. The kernel keeps its own copy of the context for the 23 operation. [Calling convention](../docs/abi.md#3-аргументы-результат-и-переменное-число-параметров)

For a synchronous exception, the input adapter passes `CAUSE`, `BADADDR` and the saved PC. On a page fault, the memory adapter checks for a mapping, including pages with `PROT_NONE`. The scheduler passes the exception type to the existing signal delivery mechanism for the current process. [Kernel entry](arch/dcpu32/entry.s) · [Exception causes](../docs/isa.md#6-точный-шаг-и-вход-в-ядро)

Anonymous private pages are allocated from the shared RAM pool and belong to the process page table. The `[0x40000000, 0x60000000)` range is reserved for them both on cold boot and on `exec`. The kernel checks permissions and page presence before modifying the tables, updates translations and invalidates the code cache. On `fork` the child receives a copy of the mappings, and `exec` switches the process to the new table root. On exit or confirmed `exec`, the scheduler removes the reference to the old root from the task context. When the last reference disappears, the memory adapter returns the dynamic pages to the pool. On a load error, the kernel frees the pages of the incomplete image. [ABI contract](abi/src/vm.rs) · [User page adapter](kernel/src/dcpu32/memory/anonymous.rs)

On return from IPC, register EX is zero on success and `0xffffffff` on a kernel error. The kernel issues requests in arrival order and accepts a reply for the client of the current or a deferred request. The PID is checked together with the slot generation. The 9 operation issues accumulated exit events before requests. When a server terminates, the kernel wakes all waiting clients with an error. When the clients have terminated and notifications have been issued, the receive operation returns an error. Within a successful reply, the server passes its error code and result. Short messages carry data in registers. For large replies, the buffer length is passed to the server, while its address remains in the kernel. One-shot transfer uses one copy grant. A vector grant copies consecutive blocks up to 4 KiB, validates the entire next block before the first write, and is held until the request completes. A deferred read from a channel uses a write right into the calling process's buffer list. [Vector IPC rights](kernel/src/scheduler/vectors.rs) · [Page validation and copying](kernel/src/dcpu32/memory.rs)

<a id="ввод-вывод-и-очереди"></a>

## I/O and queues

Guest applications use `readv`, `writev`, `preadv` and `pwritev` via IPC. The microkernel checks access rights to the client's pages and holds the buffer transfer grant until the reply. In the 9P profile, the POSIX service checks descriptors and performs file operations via the file server. [Vector IPC](kernel/src/scheduler/vectors.rs) · [Rust interface](user/src/uio.rs)

Deferred cancellation `pthread_cancel` is supported in guest `read` and `readv`. The POSIX service withdraws the pending read and confirms to the kernel that the buffer request has been released. After confirmation, the thread runs the cleanup handlers. An already completed read may return data, retaining the cancellation request until the next point. [Scheduler](kernel/src/scheduler/cancellation.rs) · [Read validation](user/tests/pthread-cancel-read.c)

If `write` or `writev` has already transferred part of the data, cancelling the wait returns the number of bytes written. The cancellation request remains active until the next point. On cancellation before the first write, the POSIX service discards the pending request before cleaning up the thread. [Write validation](user/tests/pthread-cancel-write.c)

The waits `poll`, `ppoll`, `select` and `pselect` belong to the calling thread. They read the process's shared descriptor table. On cancellation, the POSIX service withdraws only this thread's wait. For `ppoll` and `pselect`, the microkernel restores the original signal mask before the cleanup handlers. [Readiness wait](user/src/server/poll.rs) · [Guest validation](user/tests/pthread-cancel-poll.c)

Guest `open`, `openat` and `creat` check for deferred cancellation on entry. If opening a FIFO waits for the second end, the POSIX service releases the held reference before terminating the thread. The descriptor number appears in the process's shared table only after a successful open. [Open cancellation validation](user/tests/pthread-cancel-open.c)

The pending requests `fcntl(F_SETLKW)`, `fcntl(F_OFD_SETLKW)` and `lockf(F_LOCK)` belong to the calling thread and hold a reference to the open file. Cancellation withdraws the request and releases the reference. The owner of an established lock remains the process or the open file description. [Range locks](user/src/server/locks.rs) · [Guest validation](user/tests/pthread-cancel-lock.c)

Guest `mq_send`, `mq_receive` and their variants with an absolute deadline support deferred cancellation. The queue descriptor is shared by the process. The wait, buffer and deadline belong to the calling thread. On cancellation, the POSIX service withdraws only its request and releases the reference to the queue. [Queue service](user/src/server/named_queues.rs) · [Guest validation](user/tests/pthread-cancel-mqueue.c)

When a message appears in a POSIX queue or space for sending appears, the microkernel determines the group of waiters with the highest current priority. The POSIX service selects from it the thread that has waited the longest. The priority of messages within the queue is set separately. [Waiter priority validation](user/tests/pthread-mq-priority.c)

Guest `msgsnd` and `msgrcv` support deferred cancellation. In System V, the wait request belongs to the thread, while the access rights and PID in the queue statistics belong to the process. On cancellation, the POSIX service withdraws the request before changing the queue contents. [System V queue service](user/src/server/message_queues.rs) · [Guest validation](user/tests/pthread-cancel-sysv.c)

Robust mutexes `PTHREAD_MUTEX_ROBUST` work between threads and in process shared memory. The microkernel checks the owner by thread identifier with slot generation and wakes the waiters after its termination. The next owner receives `EOWNERDEAD`, restores the data and calls `pthread_mutex_consistent`. If the mutex is released without restoration, future acquisitions return `ENOTRECOVERABLE`. [Mutex implementation](user/src/pthread.rs) · [Guest validation](user/tests/pthread-robust.c)

For background work with an ordinary file, the guest Rust code places a request in the `aio::submit` queue. The application thread takes the request and contacts the POSIX service via the same vector IPC. The service holds a reference to the open file until the request completes, and in the standard profile the operation goes through 9P. The emulator example writes a file, closes the descriptor, calls `aio::wait` and retrieves the result via `aio::take`. It can be run in a guest image with the `file-probe` program and a ustar volume. [Worker thread](user/src/aio/worker.rs) · [Example](user/src/bin/file-probe.rs) · [Launch script](tests/file-io.py)

The PIO disk device completes commands sequentially. On `FLUSH`, the image adapter groups adjacent modified sectors, then syncs the file and releases the write buffer. Linux `io_uring` is worth evaluating for workloads with several independent requests in flight. For the guest queue, it will be necessary to verify the gain in throughput and latency, as well as descriptor rights, buffer lifetimes, cancellation and completion ordering. [Host disk adapter](../crates/adapters/src/disk.rs) · [Linux io_uring](https://man7.org/linux/man-pages/man7/io_uring.7.html)

## Curses

The guest libc provides `<curses.h>` for a text interface on the VT510. The example calls `initscr()`, writes to `stdscr` and an additional window, merges them via `wnoutrefresh()`, then calls `doupdate()`. The update sends the changed cells via POSIX TTY. `getch()` reads a key, and `endwin()` restores the original `termios` settings. [C example](user/tests/curses.c) · [Cell model](user/src/curses/screen.rs) · [libc adapter](user/src/curses/tty.rs)

`make -C os curses-check` builds the example from C into a guest ELF, runs it with the POSIX service in the 9P profile, and verifies terminfo loading via 9P, window update, VT510 keyboard input and terminal restoration. For a manual run after building, execute `target/release/dcpu32 run target/os/curses.bin 18446744073709551615 --ram-mib 16 --disk-ro target/os/curses.ustar --vt510` and press `q` when `READY` appears. For display in a VT510 window, build `make -C os emulator-sdl` and specify `target/sdl3/release/dcpu32` with the `--sdl3` parameter instead of `--vt510`.

The current API supports printable ASCII, basic VT510 attributes and separate windows. In `keypad()` mode, input reads arrows, navigation keys and F0–F63 from the terminfo file description. The built-in VT510 profile supports its normal and application codes, including F1–F20. With a common prefix, the longest match wins, and anything read beyond it remains in the input queue. Unknown sequences are returned byte by byte. `wtimeout()` sets the timeout for the first byte. Continuation of an escape sequence is awaited for up to 100 ms per byte, and `notimeout()` removes this limit. `ungetch()` returns the value to the shared screen queue. To cover X/Open Curses, wide characters and some window and screen interfaces remain. Calls with a single screen must be executed sequentially.

`scrollok()` enables window scrolling. `wsetscrreg()` sets the top and bottom lines of the region inclusively. A wrap or newline at the bottom boundary shifts its contents up. `wscrl()` shifts the lines by the given number of positions in either direction, fills the vacated lines with spaces and preserves the cursor position. The position and contents of lines outside the region are preserved. The result becomes visible on screen refresh. [Window model](user/src/curses/screen.rs) · [Guest validation](tests/curses.py)

The wide Curses functions work in the guest POSIX locale. `setcchar()` and `getcchar()` convert a character with attributes, `wadd_wch()` and `waddnwstr()` write to the same window as ordinary text, and `win_wch()` returns the cell under the cursor. `wget_wch()` returns `OK` for a character and `KEY_CODE_YES` for a function key. Wide and narrow input use a shared queue. Output is limited to printable ASCII and control characters of the guest locale. Multi-column characters and combining marks require support for multibyte locales and a corresponding cell model. [C interface](user/include/curses.h) · [libc adapter](user/src/curses/tty/wide.rs)

The low-level interface `<term.h>` loads compiled terminfo records with 16- or 32-bit numbers. `setupterm()` looks up the record by the name from the argument or `TERM`, checks its bounds, and publishes `cur_term`. `tigetflag()`, `tigetnum()`, and `tigetstr()` read the standard capabilities of the record. The directories `TERMINFO`, `$HOME/.terminfo`, `TERMINFO_DIRS`, `/usr/share/terminfo`, and `/lib/terminfo` are supported. For VT510 there is a built-in description in case the file is missing. The system looks up the directory by the first character of the name and by its hexadecimal code. The pointer returned by `tigetstr()` belongs to the description and is valid until `del_curterm()`. For now this interface returns the sizes from the record. The size of the active Curses window is determined via POSIX TTY. Named ncurses extensions and hash-indexed databases remain outside the current loader. The guest test checks both formats, switching descriptions, and failure on a corrupted record. [C interface](user/include/term.h) · [Reading via POSIX](user/src/curses/terminfo/ffi.rs)

`tparm()` and `tiparm()` expand numbers and strings. `%s` substitutes a string taking width and precision into account, and `%l` returns its length in bytes. For `pfkey`, `pfloc`, `pfx`, `pln`, and `pfxl` from the loaded descriptions, the types are determined by the capability contract. For a format specified by the application, the string argument is determined by direct reference, for example `%p2%s` or `%p2%l`. Static terminfo variables store numbers, while dynamic ones can also store strings until the end of the call.

`tputs()` sends bytes via a callback and applies delays `$<…>` via the guest clock. `putp()` outputs a string to stdout. The guest C test takes `cup` and `pfx` from the record on 9P, checks argument substitution and the mandatory pause. [Guest check](user/tests/curses.c) · [Formatting](user/src/curses/terminfo/parameter.rs)

`initscr()` loads the description by `TERM` and stores it together with the screen. Rendering uses `clear`, `cup`, and the available attributes from this description, and keyboard mode switching uses `smkx` and `rmkx`. The screen size is taken from the POSIX TTY. A load error or the absence of `clear` or `cup` returns `NULL` before changing the terminal mode. Changing the low-level `cur_term` leaves the description selected by the screen available. The guest test verifies the drawing commands and non-standard keyboard sequences from the 9P archive. [Rendering adapter](user/src/curses/tty.rs) · [Command check](tests/curses.py)

<a id="цель-совместимости"></a>

## Compatibility goal

The project's goal is POSIX.1-2024 and Single UNIX Specification Version 5, including the C language and XSI interfaces, the process environment, the shell, the standard utilities, and X/Open Curses. Completeness of compatibility has so far been verified only partially.

The guest libc headers expose **86 of 86 headers** and **1,243 of 1,243 interface names** in the Open Group Issue 8 indices when compiled together as C11 with the XSI profile. The guest libc archive defines symbols for **1,181 of 1,181 external declarations** identified by that check. Function-like macros and static definitions are covered by the header count where applicable. Signature verification, guest behavior, and shell and utility conformance need separate tests. The supported thread cancellation points are listed in the [libc documentation](user/README.md#создание-процесса-и-ожидание).

To update the numbers, download the [header index](https://pubs.opengroup.org/onlinepubs/9799919799/idx/head.html) and the [interface index](https://pubs.opengroup.org/onlinepubs/9799919799/idx/functions.html). From the repository root, run `python3 scripts/posix-api-coverage.py head.html functions.html`. The index retains some historical names: for example, [`asctime_r` was removed in Issue 8](https://pubs.opengroup.org/onlinepubs/9799919799/functions/asctime_r.html). Use `--clang` to set the path to Clang. Add `--archive /path/to/libdcpu32c.a --nm /path/to/llvm-nm` to check archive exports. With `--missing`, the script lists absent names and symbols. Missing archive exports produce a nonzero exit status.

A client can create a child process via `fork`, replace its program via `execve`, and obtain the status via `waitpid`. The kernel allocates a separate address space for the child. The POSIX server checks file access by effective UID and GID. On `execve`, the kernel verifies the new ELF and prepares a new space, keeping the old one until the server confirms. Before transferring control, the translations for the new image are updated. [Credentials and file permissions](user/README.md#учётные-данные-и-права-файлов) · [Image replacement test](tests/exec.py)

Also available are `getpid`, process groups and sessions, pipes `pipe` and `pipe2`, deferred input waiting with interruption by a signal, and job control in the interactive shell. The terminal supports line-by-line input, queue management, and configuration of thresholds and timers for byte-by-byte reading. Each process has its own working directory with the interfaces `chdir`, `fchdir`, and `getcwd`. The shell runs static programs in pipelines. [Rust and C interfaces](user/README.md) · [Launching the shell](programs/README.md)

The boot profiles support the `ustar` archive for reading, temporary writing to `/tmp`, and persistent writing to exFAT via 9P. The full profile still requires a dynamic loader, threads, the `termios` extension, C libraries, shells, and a command set. [9P boot profiles](9p.md)
