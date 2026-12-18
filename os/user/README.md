English · [Русский](README.ru.md) · [简体中文](README.zh-Hans.md) · [日本語](README.ja.md)

<a id="интерфейс-гостевого-процесса"></a>

# Guest process interface

A Rust application calls `dcpu32_user::write(fd, bytes)` and `dcpu32_user::getpid()`. A short write passes up to eight bytes in registers. For larger writes, the console and regular files accept up to 4096 bytes per call through the IPC buffer. If part of the data has already been transferred and the next operation fails, the client returns the number of bytes transferred. The operation numbers and word order are described in the [IPC protocol](src/protocol.rs).

`getpid()` obtains the process PID directly from the microkernel. The ID of the scheduled task, which is used in IPC and to verify the mutex owner, is returned by a separate call `CURRENT_TASK_ID`. The client stores the path through the POSIX server for images with older kernels. [Process ABI](../abi/src/process.rs)

The server keeps a separate table of 32 descriptors for each boot client. Slot 0 is open for reading from the UART, and slots 1 and 2 refer to the same open console for writing. `dup` returns the lowest free number, `dup2` reassigns the specified slot, and `close` releases one reference. Duplicates of the same open file share the position, and each new `open` starts from zero. The table is in [descriptors.rs](src/descriptors.rs).

`posix_close(fd, 0)` releases the descriptor under the same rules as `close(fd)`. Both calls complete the close before delivering to the signal handler, so `POSIX_CLOSE_RESTART` equals 0. With nonzero flags, a valid descriptor is closed, after which the call returns `EINVAL`. [C header](include/unistd.h) · [POSIX close and posix_close](https://pubs.opengroup.org/onlinepubs/9799919799/functions/posix_close.html)

In C, the calls `close` and `posix_close` check for pending cancellation before sending the descriptor-close request. When a thread terminates, the library disables cancellation before cleanup handlers and thread-data destructors. These functions may close descriptors even if termination began after the cancellation request. [Guest check](tests/pthread-cancel-close.c)

For short reads, the terminal passes up to eight bytes in registers. Longer reads and `readv` use the IPC buffer. A zero request does not wait for input. For an invalid descriptor or an incorrect access mode, `EBADF` is returned. When the UART is empty, the server enables the device interrupt and waits for a kernel notification. [UART driver](src/bin/posix-server.rs) · [Idle and wakeup check](../tests/console-read.py)

By default, `read` waits for end of line. DEL erases the last byte, Ctrl-U clears the line, Ctrl-D terminates the current line or returns zero on an empty line. Enter is converted from CR to LF. Each call to `read` or `readv` returns at most one line. The part of the line that did not fit in the application buffer remains for the next call. A line holds up to 255 bytes of data plus the terminating byte. If the kernel rejected the write to the buffer, the line remains available for reading. [Terminal discipline](src/terminal.rs) · [Emulator check](../tests/terminal.py)

`tcgetattr` and `tcsetattr` are available through Rust and [termios.h](include/termios.h). In canonical mode, `ECHONL` outputs a line feed even when `ECHO` is off, and the combination of `ECHO` and `ECHOK` adds a line feed after erasing the line with the `VKILL` character. To switch to byte-by-byte mode without input conversions, zero out `c_iflag` and `c_lflag`. `TCSAFLUSH` resets the saved line and the UART receive queue.

`tcsendbreak(fd, duration)` checks the terminal descriptor and applies the `SIGTTOU` rules for background processes. The standard console transmits a byte stream, so the call completes without sending BREAK for any `duration`. [POSIX tcsendbreak](https://man7.org/linux/man-pages/man3/tcsendbreak.3p.html)

`cfsetispeed`, `cfsetospeed`, and `cfsetspeed` modify the local `termios` structure. A successful `tcsetattr` applies it to the shared virtual console. For example, `cfsetispeed(&attrs, B0)` with output speed `B9600` sets the input speed to 9600 baud. By default, both speeds are 38400 baud; values from `termios.h` to 230400 baud are available. The virtual UART transmits bytes immediately and, at output `B0`, preserves the exchange. The new fields are encoded in `c_cflag` of the existing 32-byte ABI. Requests from old applications preserve the already-set speeds. [Rust API](src/termios/speeds.rs) · [UART DCPU-32](../../docs/platform.md#консоль-uart) · [Guest check](src/bin/termios-speed-probe.rs)

With `ICANON` and `IEXTEN` enabled, the `VWERASE` character (Ctrl+W by default) erases trailing spaces and tabs, then the last word. Zero in `c_cc[VWERASE]` disables this command. A backslash before ERASE, KILL, or EOF allows the corresponding byte to be passed to the application. Both flags are enabled at boot. `stty -iexten` and `stty werase '^W'` are available in the shell. [POSIX General Terminal Interface](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html) · [Terminal discipline](src/terminal.rs)

In the same mode, `VLNEXT` (Ctrl+V by default) enters the next byte literally. This allows inserting Ctrl+C, Ctrl+S, CR, or LF into the current line. The next byte passes through `ISTRIP`, and the remaining conversions, signals, flow control, and end-of-line recognition are skipped for it. Input reset cancels the pending `VLNEXT` action. It can be reassigned via `stty lnext '^V'` or disabled via `stty lnext undef`. [Linux N_TTY](https://raw.githubusercontent.com/torvalds/linux/v6.12/drivers/tty/n_tty.c) · [Guest test](src/bin/terminal-timing-probe.rs)

With `ECHO` and `ECHOCTL` enabled, control ASCII bytes received as data are displayed as `^C`, `^[`, or `^?`. Tab and ordinary line feed are displayed directly, while a literal LF is displayed as `^J`. `ECHOE` erases both characters of such echo. `ECHOCTL` is enabled at boot, and `stty -echoctl` restores byte-by-byte echo. The setting affects the display of input. [Terminal discipline](src/terminal.rs) · [Guest test](src/bin/terminal-timing-probe.rs)

With `ISIG`, the `VQUIT` character sends `SIGQUIT` to the entire foreground group of the controlling terminal. By default, this is Ctrl+\ (byte `0x1c`). A program can change the character or disable it by writing 0 to `c_cc[VQUIT]`. As with `VINTR` and `VSUSP`, the `NOFLSH` flag preserves accumulated input when the signal is delivered. [Guest job control test](src/bin/foreground-probe.rs)

`isatty(fd)` determines whether the descriptor is associated with a terminal. In Rust, an open file or pipe gives `Ok(false)`, and a closed descriptor gives `EBADF`. In C, `isatty` returns 0 and sets `errno` to `ENOTTY` or `EBADF` respectively. `tcgetsid(fd)` returns the SID of the session to which the process's controlling terminal belongs. After `setsid()`, the inherited console descriptor remains a terminal, and `tcgetsid` returns `ENOTTY`. [POSIX isatty](https://pubs.opengroup.org/onlinepubs/9799919799/functions/isatty.html) · [POSIX tcgetsid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcgetsid.html)

`ctermid` returns the path of the controlling terminal of the current session, even if stdin is redirected. If there is no controlling terminal, Rust returns `Err(ENOTTY)`, and C receives an empty string. In Rust, `ttyname(fd, &mut buffer)` writes the path of the open device, for example `/dev/console` or `/dev/pts/1`. In C, `ttyname_r` is intended for the caller's buffer, and it returns the error code directly. After `setsid()`, the name of the open descriptor is preserved, and a new open of `/dev/tty` depends on the current session. The sizes of `L_ctermid` and `TTY_NAME_MAX` include the terminating NUL. [POSIX ctermid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ctermid.html) · [POSIX ttyname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ttyname.html)

`getlogin()` and `getlogin_r()` return the login name through the controlling terminal. For the initial console (SID 1), the guest library reads the file `/etc/console-login` through the file service. The file is owned by UID 0, is closed for writing to group and others, and contains one name made of ASCII letters, digits, dot, hyphen, or underscore. For a PTY, the library opens `/dev/tty` and matches the slave device name and SID against the record `USER_PROCESS` in the `utmpx` database. The login program with effective UID 0 writes the SID to `ut_pid` and the device name `pts/N` to `ut_line`. On read, `/dev/pts/N` is also accepted. The lookup does not move the `getutxent()` cursor. Changing the UID and redirecting the standard descriptors preserve the session name. Without a controlling terminal, the call returns `ENXIO`; without a login record, `ENOENT`. In C, `getlogin_r` returns the error code directly and requires space for the NUL. This size is available through `sysconf(_SC_LOGIN_NAME_MAX)`. In Rust, use `dcpu32_user::login::getlogin(&mut buffer)`. [Implementation](src/login.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getlogin.html)

`open()` and `openat()` accept `O_NOCTTY`. A session leader can open a free PTY slave without this flag and obtain a controlling terminal. Subsequent opens of `/dev/tty` in this session access the same slave stream through 9P. With `O_NOCTTY`, the open preserves the current binding. Without a controlling terminal, `open("/dev/tty", …)` returns `ENXIO`. For a regular file, the flag is ignored. [Guest PTY check](tests/pty.c) · [POSIX open](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open.html)

For the controlling PTY, background reading checks `SIGTTIN`, background writing with `TOSTOP` and settings control check `SIGTTOU`. When a deferred read, write, or settings control is resumed, the microkernel rechecks the group state. [Rules and 9P route](../9p.md#экспорт-псевдотерминалов)

On the PTY slave, `tcdrain`, `TCSADRAIN`, and `TCSAFLUSH` wait for the held echo to be transmitted to the master side. Bytes already available for reading are considered delivered. The wait is bound to the original open PTY. In `TCSAFLUSH` mode, unread input is discarded after the echo is transmitted and before the attributes are changed. [Guest check](tests/pthread-pty-drain.c)

`tcgetwinsize` and `tcsetwinsize` read and set the logical console size in rows and columns. The initial value corresponds to a VT510 screen with 24 rows and 80 columns. A change is immediately visible through other descriptors of this console and sends `SIGWINCH` to the foreground group. Setting the same size again passes without a signal. A change from a background group is subject to the `SIGTTOU` rules. The logical size is stored in the guest OS. The physical window size is controlled separately by the emulator frontend. [POSIX tcgetwinsize](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcgetwinsize.html) · [POSIX tcsetwinsize](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcsetwinsize.html)

In C, `posix_devctl(fd, command, data, size, NULL)` controls the terminal through the same POSIX service operations. Commands `DCPU32_DCMD_TCGETATTR` and `DCPU32_DCMD_TCSETATTR` use `struct termios`, and `DCPU32_DCMD_TCGETWINSIZE` and `DCPU32_DCMD_TCSETWINSIZE` use `struct winsize`. Setting attributes takes effect immediately (`TCSANOW`). Pass a size no smaller than the structure size. The function returns the error code directly and preserves `errno`. The output parameter `device_info` is not used for these commands. [Header](include/devctl.h) · [Guest check](tests/devctl.c) Support can be checked via `sysconf(_SC_DEVICE_CONTROL)`.

On input, `ISTRIP` clears the most significant bit. `IGNCR` discards CR and takes priority over `ICRNL`, which converts CR to LF. `INLCR` converts a received LF to CR. Already processed bytes enter the read queue. A change of attributes affects subsequent reception.

With `OPOST`, the `ONLCR` flag outputs CR LF instead of LF, `OCRNL` outputs LF instead of CR, `ONOCR` skips CR in column zero, and `ONLRET` resets the column on LF. Each replacement is applied once. Terminal `write`, `writev`, and echo of typed characters use these rules. By default, `OPOST` is off. The conversions apply to the output of the guest UART. When connected to a real TTY, `--console` preserves the host's own output settings. [Terminal discipline](src/terminal.rs) · [POSIX General Terminal Interface](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html)

In noncanonical mode, `VMIN` sets the byte threshold, and `VTIME` sets the interval in tenths of a second. When both are zero, a read immediately returns the available data. With `VMIN` zero, the timer starts at the beginning of the read, and when the interval expires without input, 0 is returned. With a positive `VMIN`, the read waits for the threshold, limited by the size of the user buffer. If `VTIME` is also positive, the first byte starts the timer, and subsequent bytes restart it. When the interval expires, the accumulated bytes are returned. `O_NONBLOCK` takes priority and, when the queue is empty, returns `EAGAIN`.

`tcflush(fd, TCIFLUSH)` discards unread input, including the rest of the line and the UART queue. `TCOFLUSH` discards pending output, and `TCIOFLUSH` clears both queues. The virtual UART completes transmission on a write to the register. `tcdrain(fd)`, `TCSADRAIN` and `TCSAFLUSH` wait until the received output has been transmitted or discarded. `tcdrain` supports deferred cancellation. A call that is already waiting for system console output completes after transmission even if another thread closes and reuses the descriptor number. Calls from threads of the same process wait independently, so cancelling one thread does not release the other waits. When reading from the console, a waiting thread holds the open description until the call completes, even if another thread closed or reused its number. [Reading from worker threads](tests/pthread-cancel-console-read.c) When output stops, the worker thread waits with the saved portion of bytes and the original open description. Cancellation releases its wait without writing that portion. [Writing from worker threads](tests/pthread-cancel-console-write.c) [Guest check](tests/pthread-cancel-terminal.c) Queue management from a background group uses `SIGTTOU` under the same rules as `tcsetattr`. If the group went into the background while waiting for system console output, the microkernel repeats the check before completing `tcdrain`, changing attributes and writing. For the write, the current value of `TOSTOP` is used. [Guest check](tests/console-job.c) Worker threads can read and change attributes, change the window size and call `tcflow`, `tcflush` and `tcsendbreak`. In `TCSADRAIN` and `TCSAFLUSH` modes, the service saves the checked attributes at call time and applies them to the original terminal after output, even if another thread reused the descriptor number. `TCSAFLUSH` clears unread input before applying. [Deferred attribute change](tests/pthread-terminal-attrs.c) [Control from a worker thread](tests/pthread-terminal-controls.c) [C header](include/termios.h) · [POSIX tcflush](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcflush.html) · [POSIX tcdrain](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcdrain.html)

`tcflow(fd, TCOOFF)` suspends output, and `TCOON` resumes it. When `IXON` is enabled, the input `VSTOP` and `VSTART` (by default Ctrl+S and Ctrl+Q) stop and resume output. `IXANY` allows an ordinary input byte to release the pause from `VSTOP`. The application's pause is released by `TCOON`. `TCIOFF` and `TCION` immediately send the configured bytes `VSTOP` and `VSTART` to the UART. During a pause, an ordinary write waits, `O_NONBLOCK` returns `EAGAIN`, and `poll` releases `POLLOUT`. Echo is accumulated separately, up to 1024 bytes. [POSIX tcflow](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcflow.html)

When `IXOFF` is enabled, the terminal automatically sends `VSTOP` when 768 bytes accumulate in the input queue, and `VSTART` when 256 bytes or fewer remain in it. Control bytes pass directly through the UART even during a pause of ordinary output. In canonical mode, the editor first processes the available characters so that an unfinished line can receive a delimiter. When the mode is disabled, the terminal sends the saved `VSTART` if it previously stopped the sender. Flow control assumes that the sender responds to the transmitted bytes. [Terminal discipline](src/terminal.rs) · [POSIX General Terminal Interface](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html)

The POSIX service accepts the UART and timeouts in a single event loop. The attribute buffer occupies 29 bytes. The size of the C structure `termios`, including alignment, is 32 bytes. When building a C application, use the header and library of the same version. The server accepts previous buffer lengths and short requests, preserving the fields that are absent from them. In buffer requests, `ECHOCTL` is available to a client that sets bit 31 of the header. [Protocol](src/protocol.rs) · [Terminal handler](src/server/terminal_io.rs)

<a id="файлы-на-диске"></a>

## Files on disk

Build a volume from a directory containing regular files and attach it to the application's boot image.

```sh
tar --format=ustar -C root-files -cf target/os/files.ustar .
target/release/dcpu32 run target/os/system.bin 500000 --ram-mib 16 --disk-ro target/os/files.ustar
```

The application opens a file via `open(path, O_RDONLY)` and calls `read` or `lseek`. An absolute path starts from the root of the volume, a relative one from the process's working directory. To traverse nested directories in the archive, entries for those directories are required. File positions are 64-bit. At EOF, a read returns zero. The root volume `ustar` is available for reading. [Volume format](src/archive.rs)

When reading a regular file of 9 bytes or more, the library transfers data in blocks of up to 4096 bytes. The client allows the kernel to write the response into the chosen buffer only for the duration of the request. The kernel checks addresses, permissions and page boundaries, and the server advances the file position by the number of successfully written bytes. Short reads use register responses. [Read client](src/client.rs) · [End-to-end buffer test](../tests/file-io.py)

<a id="запись-в-tmp"></a>

## Writing to /tmp

`/tmp` is a RAM volume available even without an attached disk. It occupies the path `/tmp`, even if the archive contains an entry with that name. In Rust, open the file via `open_mode(b"/tmp/note", O_CREAT | O_RDWR, 0o640)`, then call `write(fd, b"hello")`, `lseek(fd, 0, SEEK_SET)` and `read`. In C, the creation mode is passed as the third argument to `open` from `<fcntl.h>`.

`creat(path, mode)` from `<fcntl.h>` opens a file for writing only, creates it subject to `umask`, or truncates an existing file to zero. A symbolic link is resolved by ordinary path lookup. In Rust, the same operation is performed via `open_mode(path, O_WRONLY | O_CREAT | O_TRUNC, mode)`. [Guest check](src/bin/tmpfs-probe.rs) · [POSIX creat](https://pubs.opengroup.org/onlinepubs/9799919799/functions/creat.html)

`O_EXCL` with `O_CREAT` checks for existence on creation, `O_TRUNC` sets the length to zero when opened for writing, `O_APPEND` selects the end of the file on each write. The `O_APPEND` flag is stored in the open description and is changed via `fcntl`. Writing past the end of the file fills the gap with zeros.

A single write to a regular file transfers up to 4096 bytes. With a larger buffer, continue from the byte following the returned count. The kernel reads data from the address space of the blocked client with permission for one request, and the server changes the data after a successful copy.

`ftruncate(fd, length)` changes the size of a file opened for writing, preserving its position. When the size is increased, the new bytes read as zeros. `unlink(path)` removes the file name. An already open descriptor retains access to the data. After the last name is removed, `fstat` returns `st_nlink = 0`. The name can be created again if there is space on the volume. A file slot without names becomes available after the last descriptors are closed and reading of the file at `execve` completes. In Rust the functions are provided by `dcpu32_user`, in C they are declared in `<unistd.h>`.

`fsync(fd)` and `fdatasync(fd)` pass the request to the file server. For exFAT, `Tfsync` flushes buffered sectors to the medium. The operation acts on both kinds of data, since writing a cluster and its metadata forms a single persistence sequence. [exFAT guest check](../9p.md#корень-exfat)

`link(old, new)` adds a name to an existing file. Its names share a common `st_ino`, and `st_nlink` shows their count. `unlink` decrements this counter. On rename, `rename(old, new)` replaces an existing destination name atomically. If both names already point to the same file, they are preserved. An open descriptor of the replaced file continues to read its data. Operations on regular files between `/tmp` and the root volume return `EXDEV`. In C, `link` is declared in `<unistd.h>`, and `rename` in `<stdio.h>`.

`mkdir(path, mode)` creates an empty directory. `rmdir(path)` removes an empty directory. After removal, metadata with `st_nlink = 0` is available to an open descriptor, and enumeration immediately returns the end of the directory. `rename` can move a subtree and replace an empty directory. An attempt to move a directory into itself, replace a non-empty directory, or make a descendant path longer than the limit fails before any names are changed. In C, `mkdir` is declared in `<sys/stat.h>`, and `rmdir` in `<unistd.h>`.

The volume holds 64 names and 16 directories besides the root `/tmp`. A file can have at most 32 hard links. Regular files and symbolic links share 16 slots, each 64 KiB in size. Objects without names count toward the limit while they are in use by descriptors, working directories or preparation of `execve`. The data disappears on reboot. [Guest example](src/bin/tmpfs-probe.rs) · [Internal volume](src/tmpfs.rs)

`statvfs("/tmp")` and `fstatvfs` for an open file or directory show the state of the shared tmpfs pool, including the exports `shm` and `sem`. One block corresponds to a slot in 64 KiB. Directories consume an inode, and files consume an inode and a block. In the 9P profile, the POSIX service requests these counters from the pool owner via `Tstatfs`.

For `/dev`, its devices and the standard terminal descriptors `statvfs` and `fstatvfs` request `Tstatfs` from the device export. The `f_files` field includes the root and the published devices. The export reports zero storage capacity and `ST_RDONLY | ST_NOSUID` flags. Access to character devices is still determined by the permissions of each device.

For ustar, `statvfs` and `fstatvfs` show the block device capacity in sectors of 512 bytes, zero free blocks and the `ST_RDONLY` flag. The file count is zero, since the statistics do not scan the archive. Both boot profiles use the same calculation, and the 9P profile receives the response via `Tstatfs`.

If exFAT is mounted at `/storage/data`, the virtual directories `/` and `/storage` report zero capacity and `ST_RDONLY`. Their `f_files` counts only the directories of the namespace itself. A request to `/storage/data` or its contents returns the statistics of the exFAT volume.

To determine the write mode of the root of a mounted volume, the POSIX service requests only the Qid, access mode, UID and GID via `Tgetattr`. The permissions and identifier can be read even if the length from the 9P response does not fit in `off_t`. An ordinary `stat()` checks the representability of the length and the other requested fields. [Attribute decoding](src/ninep/attributes.rs)

`ftok(path, id)` from `<sys/ipc.h>` builds a key from the device identifier, the inode and the low byte of `id`. A symbolic and a hard link to the same file yield the same key. Keys of different files may coincide. DCPU-32 returns `EINVAL` if the low byte of `id` is zero. Over 9P, the call uses selective attributes, so a large file size by itself does not prevent obtaining the key. In Rust, the call is available as `dcpu32_user::stat::ftok`. [POSIX ftok](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ftok.html)

The Rust function `mount_points` returns a list of absolute mount points of the boot namespace. Each path ends with NUL. For a buffer for the full list, use `statvfs::MOUNT_POINTS_MAX`. If the buffer is shorter than the list, the call returns `ERANGE`. For the boot file server, the POSIX service requests the volume path and the presence of `/proc` via a local 9P extension. The request `Tbootmount` (218) accepts the root `fid[4]`, the response `Rbootmount` (219) returns the `proc[1]` flag and the path relative to the root as a 9P string. An empty string denotes the volume at `/`.

After the archive task completes, `mount_points` returns the points known to the POSIX service. The utility `df` can show a running `/dev` and reports errors from requests to unavailable volumes.

<a id="перечисление-каталога"></a>

## Directory enumeration

Open the directory via `open(path, O_RDONLY | O_DIRECTORY)`. In Rust, pass a slice of entries to `read_dir(fd, &mut entries, 0)`. The function returns the number of filled entries. In C, the function `posix_getdents` from `<dirent.h>` returns the number of bytes. An entry occupies 784 bytes, the `d_reclen` field contains its size, and `d_name` contains the name with a terminating zero. The buffer must hold at least one entry. Zero means the end of the directory.

After `.` and `..` come the immediate child files and directories. Archive entries come in the order of the `ustar` headers. The volume must contain unique paths. In the root, after the archive entries, the mount point `tmp` is emitted. The `d_ino` and `d_type` fields correspond to the metadata of these entries, including with the `DT_FORCE_TYPE` flag. Threads of the same process share the position of the open directory, including through duplicate descriptors. It is also preserved across `fork`. The call `lseek(fd, 0, SEEK_CUR)` returns the position, and `lseek(fd, pos, SEEK_SET)` accepts zero or the saved position of the same open directory. An ordinary read of the directory via `read` returns `EISDIR`. [Rust example](src/bin/file-probe.rs) · [C header](include/dirent.h)

<a id="метаданные-файлов"></a>

## File metadata

`stat(path)` in Rust and `stat(path, &info)` in C return the metadata of regular files and directories without opening a new descriptor. `fstat` accepts an open descriptor and also works for the console and pipes. For an archive file, `st_ino` is determined by the position of the header on the volume, and `st_mode`, owner, group and modification time are read from `ustar`. The access and status change times are substituted from the file's modification time in the archive with one-second precision. The root, console and anonymous pipes receive synthetic identifiers and metadata.

Hard links can be created to `/tmp`. In an immutable volume, `ustar` hard link entries to previously written regular files or symbolic links use the same inode, attributes and data. `st_nlink` includes all valid names of the object in the archive. In the 9P profile, these names have a single Qid, and `LINK_MAX` reports an upper bound based on the number of sectors of the volume. [POSIX ustar format](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pax.html) · [Guest check](../tests/file-io.py)

The result is passed through a kernel-checked buffer. The structure `stat` occupies 104 bytes and uses 64-bit size, file number and seconds. A check on the emulator compares the results of `stat` and `fstat` and repeats `stat` with an exhausted descriptor table. [Rust structure](src/stat.rs) · [C header](include/sys/stat.h) · [Call example](src/bin/file-probe.rs)

<a id="временные-метки-файлов"></a>

## File timestamps

`utimes(path, times)` accepts `struct timeval[2]` in C from `<sys/time.h>` or `Option<[Timeval; 2]>` in Rust. The call follows the symbolic link and converts microseconds to nanoseconds for the existing operation `utimensat`. Values of `tv_usec` outside the range 0–999999 yield `EINVAL` without changing the timestamps. `NULL` or `None` set both timestamps to the current time with a write permission check. [Client implementation](src/client.rs) · [POSIX utimes](https://pubs.opengroup.org/onlinepubs/9799919799/functions/utimes.html)

`lseek(fd, offset, SEEK_DATA)` seeks the nearest data position, and `SEEK_HOLE` seeks the nearest region readable as zeros. In C, these constants are declared in `<unistd.h>`. The offset is specified from the start of the file. A request from the end of the file or beyond returns `ENXIO`. The same code is returned if there is no data after the specified position for `SEEK_DATA`. An error preserves the previous position of the open description. On tmpfs and in the archive, the virtual hole begins at the end of the file. On exFAT, the server also recognizes an uninitialized tail. [POSIX lseek](https://pubs.opengroup.org/onlinepubs/9799919799/functions/lseek.html) · [9P protocol](../9p.md)

`futimens(fd, times)` updates the access and modification times of an open file. `utimensat(dirfd, path, times, flags)` resolves the path relative to the directory `dirfd`. With the `AT_SYMLINK_NOFOLLOW` flag, the call changes the timestamps of the symbolic link itself. In Rust, pass `Some([atime, mtime])`, in C, an array of two `struct timespec` from `<sys/stat.h>`. An explicit timestamp supports signed 64-bit seconds and nanoseconds. A worker pthread can call both functions with the descriptors and permissions of its process.

`None` in Rust and `NULL` in C set both timestamps to the current time. For an individual timestamp, use `UTIME_NOW` or `UTIME_OMIT` in `tv_nsec`. The owner and a privileged process can set arbitrary values. Write permission is sufficient to set both timestamps to the current time. If both timestamps are marked `UTIME_OMIT`, the change is skipped after resolving the path or descriptor.

On `/tmp`, a successful change updates `st_ctim` according to `CLOCK_REALTIME`. In the 9P profile, the tmpfs server performs the update according to `Tsetattr` and returns labels via `Tgetattr`. The archive root is read-only. tmpfs exposes three labels when creating a file, directory, or link. Reading updates the access time. Writing and truncation update the modification and status change times. Changing permissions, owner, and link count updates the status change time, and name changes are also marked on parent directories. [9P architecture](../9p.md) · [Guest example](src/bin/tmpfs-probe.rs)

<a id="рабочий-каталог"></a>

## Working directory

The POSIX service stores the directory and descriptors by PID. Path parts for `stat` and `chdir` are bound to the task identifier with a slot generation. This allows interleaving requests to the shared namespace and returning the result to the buffer of a specific task. [POSIX service dispatcher](src/server.rs)

A blocking FIFO open waits for the second end on behalf of the calling task. The service adds the descriptor to the shared table when the open completes. If the table is full by that time, the open returns `EMFILE`. Cancellation releases the waiting FIFO end. [Descriptor table](src/descriptors.rs)

Deferred reading and writing of a pipe, including writing via multiple IPC messages, holds a reference to the original open description. Closing or reusing the descriptor number in another task does not redirect an operation already started. [Stream I/O handling](src/server/pipe_io.rs)

In `/tmp`, the working directory is determined by the object identifier. After a directory is moved, `getcwd` returns the new path. After the working directory is deleted, `getcwd` and relative path lookup return `ENOENT`. Absolute `chdir` and `cd` allow escaping the deleted directory.

At startup, the process working directory is `/`. In Rust, call `chdir(b"/bin")` to change the directory by path or `fchdir(fd)` to change it by an open directory descriptor. `getcwd(&mut [0; CWD_MAX])` returns the bytes of the absolute path. A zero byte is written in the buffer after the path. In C, the same functions are declared in `<unistd.h>`, and `getcwd(buf, size)` returns `buf` on success. A zero size yields `EINVAL`, and insufficient space together with the terminator yields `ERANGE`.

`fork` passes a copy of the directory to the child, `execve` preserves it. The relative `open`, `stat`, and `execve` use a single [resolver](src/pathname.rs). It checks intermediate components before processing `..`. A directory change error leaves the previous value. The input `PATH_MAX` and buffer `CWD_MAX` make up 1024 bytes including the leading `/` and the terminator. [Guest example](src/bin/file-probe.rs) · [C ABI](include/unistd.h)

<a id="пути-относительно-дескриптора"></a>

## Paths relative to a descriptor

In Rust and C, `openat`, `fstatat`, `mkdirat`, `unlinkat`, `renameat`, and `linkat` are available. For a relative path, pass the descriptor of an open directory or `AT_FDCWD` to start the lookup from the working directory. For an absolute path, the descriptor is ignored. In `renameat` and `linkat`, this rule applies separately to each path.

```rust
let dir = open(b"/tmp", O_RDONLY | O_DIRECTORY)?;
let fd = openat(dir, b"report", O_CREAT | O_RDWR, 0o640)?;
let info = fstatat(dir, b"report", 0)?;
close(fd)?;
close(dir)?;
```

Renaming preserves the binding of an open descriptor to the directory. After the directory is deleted, lookup relative to its descriptor returns `ENOENT`, including after a new directory with the same name is created. `unlinkat` with `AT_REMOVEDIR` removes an empty directory.

In C, `openat` is declared in [fcntl.h](include/fcntl.h) and accepts the creation mode at `O_CREAT`. `mkdirat` and `fstatat` are declared in [sys/stat.h](include/sys/stat.h), `renameat` in [stdio.h](include/stdio.h), `linkat` and `unlinkat` in [unistd.h](include/unistd.h). A complete scenario with two directories is in [tmpfs-probe.rs](src/bin/tmpfs-probe.rs).

<a id="символьные-ссылки"></a>

## Symbolic links

A worker pthread can create directories, rename and delete entries, create hard and symbolic links, and read the target of a symbolic link. The `*at` variants accept descriptors from the process shared table. Deleting the last name preserves access to the contents through an open descriptor. [Guest check](src/bin/semaphore-probe.rs)

`symlink(b"report", b"/tmp/latest")` in Rust creates a link in `/tmp`. In C, the same call looks like `symlink("report", "/tmp/latest")`. A relative target is resolved from the link's directory, so `open(b"/tmp/latest", O_RDONLY)` will open `/tmp/report`. `symlinkat(target, dirfd, path)` selects the creation directory by descriptor. Symbolic links from the `ustar` disk are also resolved during lookup and are available for reading.

`readlink` and `readlinkat` write the bytes of the target and return their count. With a short buffer, the initial part of the target is returned. No zero terminator is added. A call with a zero-length buffer returns 0 and updates the access time of the link itself on the writable file system. `lstat` and `fstatat` with `AT_SYMLINK_NOFOLLOW` return type `S_IFLNK` and the target length. In a directory listing, the link has type `DT_LNK`.

`open` with `O_NOFOLLOW` returns `ELOOP` if the last component names a link. `O_CREAT | O_EXCL` returns `EEXIST` even for a link to a missing file. `rename`, `unlink`, and `linkat` without `AT_SYMLINK_FOLLOW` operate on the link itself. For an intermediate component, lookup always follows the link. The limit is 40 traversals per lookup and 257 bytes per target in `/tmp`. An empty target is stored as a string and yields `ENOENT` on traversal. [Path lookup](src/pathname.rs) · [Guest test](src/bin/tmpfs-probe.rs)

`mkfifo(path, mode)` and `mkfifoat(dirfd, path, mode)` are available in Rust and in C via `<sys/stat.h>`. They create a FIFO on tmpfs and exFAT, taking into account `umask` and the permissions of the parent directory. `stat` shows type `S_IFIFO`, and `read_dir` and `posix_getdents` — `DT_FIFO`.

The XSI calls `mknod(path, S_IFIFO | mode, 0)` and `mknodat(dirfd, path, S_IFIFO | mode, 0)` use the same creation path. For a relative path, `mknodat` resolves the name from `dirfd`. The implementation accepts the portable form for FIFO and applies the access permission mask `0777`. In `/tmp` and on writable exFAT, a privileged process can also create `S_IFCHR` or `S_IFBLK`. The `st_rdev` field stores major in the upper 16 bits and minor in the lower 16. A node in `/tmp` or on exFAT with type `S_IFCHR` and number `/dev/null`, `/dev/urandom`, or `/dev/tty` accesses the corresponding device via 9P. A node with number `/dev/tty` opens the controlling terminal of the current session and returns `ENXIO` if the session has no terminal. `fstat` and `fchmod` access the node's inode in its file system. For other numbers and block nodes, opening returns `ENXIO`. For `S_IFDIR` and `S_IFREG`, `EPERM` is returned. [POSIX mknod and mknodat](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mknod.html)

`open` and `openat` wait for the opposite end to open. With `O_NONBLOCK`, the reader opens immediately, while the writer receives `ENXIO` if there is no reader. `O_RDWR` for a FIFO returns `EINVAL`. The `O_NONBLOCK` state belongs to the open file description and is preserved across `dup` and `fork`. FIFOs support `read`, `write`, `readv`, `writev`, `poll`, and `select`. `lseek` returns `ESPIPE`. The end-to-end test is run via `make -C os check` with direct and 9P access to `/tmp`. [Guest client](src/client.rs) · [FIFO test](src/bin/fifo-probe.rs) · [9P profile](../9p.md#загрузочное-пространство-имён)

<a id="учётные-данные-и-права-файлов"></a>

## Credentials and file permissions

`setreuid` and `setregid` change the real and effective IDs, accepting `-1` to skip a field. If the real ID is passed explicitly or the explicitly set effective ID differs from the original real ID, the saved ID becomes the new effective ID. Therefore, switching only the effective ID to the real one preserves the ability to return to the saved one. Explicitly setting both IDs equal to the real one removes this ability. An unprivileged process can change the real UID to the current effective UID, and the real GID to the current saved GID. Supplementary groups are preserved. [Authority model](src/credentials.rs) · [POSIX setreuid](https://man7.org/linux/man-pages/man3/setreuid.3p.html) · [POSIX setregid](https://man7.org/linux/man-pages/man3/setregid.3p.html)

`getresuid` and `getresgid` return the real, effective, and saved IDs in a single IPC request. `setresuid` and `setresgid` check all three values before changing credentials. The value `(uid_t)-1` or `(gid_t)-1` preserves the corresponding field. An unprivileged process can use only values from its original triple, and the `EPERM` error leaves it entirely unchanged. Effective IDs are used when checking permissions and creating files through the POSIX service, including in the 9P profile. The C interface is declared in `<unistd.h>`, and the Rust getters return `[u32; 3]`. [Authority model](src/credentials.rs) · [Guest check](src/bin/tmpfs-probe.rs) · [XSI UID/GID calls](https://man.openbsd.org/setresuid.2)

Worker threads can read the real, effective, and saved UIDs and GIDs of their process, as well as its supplementary groups via `getgroups`. For `chmod`, `chown`, and their descriptor-based and directory-relative variants from a worker thread, the POSIX service checks the effective permissions of the same process. The file or parent directory descriptor is taken from the process shared descriptor table.

Boot applications start with UID and GID 0 and creation mask 0000. `getuid` and `getgid` return the real identifiers, `geteuid` and `getegid` — the effective ones. `setuid` and `setgid` in a privileged process change the real, effective, and saved identifiers. `seteuid` and `setegid` change the effective ones. When the effective UID differs from 0, only the real or saved identifier may be selected. `fork` inherits the credentials and mask. On a successful `execve`, the effective identifiers are copied to the saved ones.

Directory search, read, write, and execute permissions are checked against the effective identifiers. Group permission checks take into account the effective GID and supplementary groups. A new file receives the process effective UID and GID and a mode that takes `umask` into account. In a directory with `S_ISGID`, new entries inherit the directory GID, and subdirectories also inherit the `S_ISGID` bit. Adding, deleting, and renaming names requires write permission on the parent directory. In a directory with `S_ISVTX`, the entry owner, the directory owner, and a privileged process can delete and replace an entry.

In `/tmp`, the owner and a privileged process can change the mode via `chmod`, `fchmod`, and `fchmodat`. An already open file retains the access mode permitted at open time after `chmod` and an identifier change. The `O_SEARCH` descriptor permits `*at` operations from an open directory and `fchdir` after its permissions change. Listing the directory through such a descriptor yields `EBADF`.

A privileged process sets up to eight supplementary groups via `setgroups`. `getgroups` returns this list, and `getegid` separately reports the effective GID. In Rust, `getgroups(&mut [])` returns the required array size. In C, the same request looks like `getgroups(0, NULL)`. `fork` and `execve` preserve the group list.

In `/tmp`, a file's UID is changed by a privileged process. The file owner can change its group to their effective GID or one of the supplementary groups. `chown` follows a symbolic link, `lchown` changes the owner of the link itself. `fchown` accepts an open descriptor, and `fchownat` resolves a path from a directory descriptor and supports `AT_SYMLINK_NOFOLLOW`. The value `u32::MAX` in Rust or `(uid_t)-1` and `(gid_t)-1` in C preserves the corresponding identifier.

`access(path, R_OK | W_OK)` checks permissions at the time of the call. To check existence, pass `F_OK`. `access` and `faccessat` without flags use the real UIDs and GIDs for the entire path. `faccessat` with `AT_EACCESS` uses the effective identifiers. The same rules apply when called from a worker pthread.

In Rust, the functions are exported by `dcpu32_user`. In C, working with identifiers and `access` is declared in [unistd.h](include/unistd.h), `setgroups` in [grp.h](include/grp.h), file modes and `umask` in [sys/stat.h](include/sys/stat.h), and `O_SEARCH` and `AT_EACCESS` in [fcntl.h](include/fcntl.h). `fchmodat(dirfd, path, mode, AT_SYMLINK_NOFOLLOW)` changes the mode and `ctime` of the symbolic link itself on tmpfs and writable exFAT. Permissions are checked against the link owner, and the target metadata is preserved. The link mode is visible via `lstat()` and does not affect traversal to the target. [Access rules](src/credentials.rs) · [Guest checks](src/bin/tmpfs-probe.rs)

<a id="денежное-форматирование"></a>

### Monetary formatting

Include `<monetary.h>` and call `strfmon(buffer, sizeof buffer, "%(n", amount)`. In the C/POSIX locale, both forms, `%n` and `%i`, output the number without a currency symbol and without group separators. By default, two digits after the decimal point are output. In `ru_RU.UTF-8`, `%n` outputs the amount with the `₽` sign, and `%i` uses the `RUB` code. The monetary separator is a comma, and groups of three digits are separated by a U+00A0 space. The `^` flag disables grouping, and `!` removes the currency symbol. `strfmon_l` accepts a locale descriptor, for example from `newlocale(LC_MONETARY_MASK, "ru_RU.UTF-8", NULL)`. If the buffer is insufficient, the function returns `-1` with `E2BIG`. [Header](include/monetary.h) · [Guest check](tests/monetary.c)

<a id="расширение-слов-оболочки"></a>

### Shell word expansion

`wordexp()` from [<wordexp.h>](include/wordexp.h) parses a list of words, applies quoting, variable substitution, and arithmetic rules, and expands file patterns from the current directory. Before parsing, set `WRDE_NOCMD` if command substitution must be disabled. `WRDE_DOOFFS` reserves null pointers at the start of the result, `WRDE_APPEND` adds words, and `wordfree()` frees the entire result.

Deferred cancellation takes effect when reading output and waiting for the shell. The library closes its end of the pipe, frees the temporary buffer, and terminates its own shell while waiting for its status, if the signal is delivered. The result of the previous call at `WRDE_REUSE` remains available until the new expansion completes. [Guest check](tests/pthread-cancel-wordexp.c)

The guest `/bin/sh` must be installed in the image. libc passes the source text as a separate argument. The shell checks the entire list before performing substitutions, and then uses the same word parsing as the `for` loop. The shell limits apply: 128 words and 4096 bytes of result text, as well as `ARG_MAX`. [libc adapter](src/ffi/wordexp.rs) · [Guest check](tests/wordexp.c) · [POSIX wordexp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wordexp.html)

<a id="базы-ключзначение-ndbm"></a>

### ndbm key–value databases

In C, include `<ndbm.h>`, create a database via `dbm_open(path, O_CREAT | O_RDWR, 0600)`, and pass keys and values as pointer and length pairs `datum`. `dbm_store` inserts or replaces an entry, `dbm_fetch` returns a value, and `dbm_firstkey` and `dbm_nextkey` iterate over keys. Keys and values may contain zero bytes. The result pointer is borrowed until the next operation with a result on this descriptor. The maximum combined size of a key and value is 4096 bytes.

The database is stored in a single `path.db` file in its own DCPU-32 format. New entries are appended to the end. When reopened, an incomplete last record is ignored, and opening for writing removes its tail. The file size grows on updates and deletions. For shared writing by multiple processes, the application must synchronize opening and updating the database. The file is opened by ordinary POSIX calls in the process namespace. [libc adapter](src/ffi/ndbm.rs) · [Record format](src/ndbm.rs) · [Guest check](tests/ndbm.c) · [POSIX ndbm](https://pubs.opengroup.org/onlinepubs/9799919799/functions/dbm_open.html)

<a id="учёт-сеансов-utmpx"></a>

### utmpx session accounting

The effective UID 0 can publish events via `pututxline()` from [<utmpx.h>](include/utmpx.h). `getutxent()` reads records in order, `getutxid()` searches from the current position by event type or process identifier, and `getutxline()` searches for records `LOGIN_PROCESS` and `USER_PROCESS` by terminal name. To search the entire database, first call `setutxent()`. Records are published by programs that have registered an event. The returned pointer is valid until the next result.

The current database is located in `/tmp/.dcpu32-accounting/utmpx`. On the first write, the directory is created by root, and access modes take `umask` into account. The directory and file are checked by owner, type and permissions; symlinks are forbidden when opening. POSIX locks coordinate processes. When updating an existing record, the new version is written separately and becomes visible after a successful write. [Database access](src/utmpx/database.rs) · [libc adapter](src/ffi/utmpx.rs) · [Record format](src/utmpx.rs) · [Guest check](tests/utmpx.c) · [POSIX utmpx](https://pubs.opengroup.org/onlinepubs/9799919799/functions/pututxline.html)

<a id="каталоги-сообщений"></a>

### Message catalogs

Build the catalog in the guest with the command `gencat /tmp/app.cat /app.msg` and connect `<nl_types.h>`. GNU gencat catalogs are also supported. Open the file via `catopen("/tmp/app.cat", NL_CAT_LOCALE)`, get a string via `catgets(catalog, NL_SETD, id, "default")` and close via `catclose`. The catalog is read through the regular file service. Strings remain available until the catalog is closed. [Command and source format](../programs/README.md) · [Guest check from generation to reading](../tests/gencat.py)

A name with `/` is opened as a path. For a simple name, the search takes `NLSPATH` into account and then checks `/usr/share/locale/<locale>/LC_MESSAGES` with the fallback `C`. The flag `NL_CAT_LOCALE` selects the current category `LC_MESSAGES`, the flag `0` — `LANG`. [Header](include/nl_types.h) · [Guest check](tests/catgets.c)

<a id="системный-журнал"></a>

### System log

In C, include `<syslog.h>` and call `syslog(LOG_NOTICE, "задача %d завершилась", number)`. The system log uses the console through the POSIX service and the 9P device export. A record contains the priority, UTC time, tag and, with `LOG_PID`, the process number. `%m` substitutes the message for `errno` at the time of the call. `setlogmask` filters messages for the whole process. Sending uses a POSIX service connection, so `openlog` and `closelog` work with the settings and do not allocate an application descriptor.

One line contains up to 1024 bytes including the terminating newline. Bytes outside printable ASCII are transmitted as `\xNN`. Records are output to the console without persistent storage. [Header](include/syslog.h) · [Guest check](tests/syslog.c)

<a id="случайные-байты"></a>

### Random bytes

For a cryptographic initial state, call `getentropy(buffer, length)` from `<unistd.h>`. The limit of a single request is set by `GETENTROPY_MAX` from `<limits.h>` and equals 256 bytes. The POSIX service reads the trusted 9P device export and copies the result into the buffer only after a complete read. The same source is available through `/dev/urandom` for reading. If the source fails, `getentropy` returns `-1` with `ENOSYS`. [Guest check](tests/getentropy.c)

<a id="поиск-учётной-записи"></a>

### Account lookup

`getpwnam` and `getpwuid` read the guest `/etc/passwd` through the process namespace. A record contains the name, password field, UID, GID, GECOS, home directory and shell. The first matching record with valid identifiers is returned. A missing file or record yields an empty result. Access and read errors are returned to the caller. The same streaming parser is used by utilities and the shell. The shell's standard disk includes the user and group records `root`. [Source files](../rootfs/etc) · [Rust parser](src/accounts.rs) · [POSIX getpwnam](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getpwnam.html)

In Rust, the functions from `dcpu32_user::accounts` return a record with strings from the caller's buffer. In C, the variants `getpwnam_r` and `getpwuid_r` fill the caller's structure and buffer and return the error code directly. If there is no record, they return 0 and write `NULL` into `result`. On `ERANGE`, enlarge the buffer and repeat the call. The variants without `_r` return a pointer to library memory that the next lookup may replace. [C header](include/pwd.h) · [Guest ABI check](tests/passwd.s)

The C functions `getpwent` and `getgrent` sequentially read the same databases through the process namespace. `setpwent` and `setgrent` restart the iteration, and `endpwent` and `endgrent` close the corresponding descriptor. At the end of the database, NULL is returned while preserving `errno`. The result uses the same library memory as lookup by name or ID. [Database cursor](src/accounts/database.rs) · [C ABI check](tests/check-c-abi.sh) · [POSIX getpwent](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getpwent.html) · [POSIX getgrent](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getgrent.html)

`getgrnam` and `getgrgid` look up a group in the guest `/etc/group` by name or GID. The Rust method `Group::members()` iterates over names from the caller's buffer. In C, the variants `getgrnam_r` and `getgrgid_r` store there as well an aligned array `gr_mem` with a terminating `NULL`, including for an empty list. Errors, a missing record and memory lifetime are handled the same way as in user lookup. [C header](include/grp.h) · [Guest ABI check](tests/group.s) · [POSIX getgrnam](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getgrnam.html)

<a id="форматированные-диагностики"></a>

## Formatted diagnostics

`fmtmsg` from `<fmtmsg.h>` outputs diagnostics with standard severity levels. `MM_PRINT` writes to the stream `stderr` and selects its components by `MSGVERB`. `MM_CONSOLE` outputs the full message to `/dev/console` through the file service. If a record succeeded in only one of the two destinations, the call reports which destination is unavailable. [Guest check](tests/fmtmsg.c)

<a id="именованные-очереди-posix"></a>

## POSIX named queues

The [queue domain](src/named_message_queue.rs) services open descriptions, messages and notifications. The oldest message of the highest priority is delivered first. The receive buffer must accommodate the maximum message size set for that queue. A change to `O_NONBLOCK` is visible through an inherited open description. After the name is removed, the queue lives until the last description is closed.

The domain supports eight queues, up to 16 messages per queue and 32 messages in total. The eight queue names have reserved tmpfs inode slots that remain available when `/tmp` and `shm` fill their pool. On creation, space is reserved for the specified capacity. Priorities range from 0 to 31. By default, a queue holds four messages of up to 1024 bytes each. A notification is one-shot and is retained if a new message finds a reader already waiting.

The [Rust API](src/mqueue.rs) and [`<mqueue.h>`](include/mqueue.h) provide `mq_open`, `mq_close`, `mq_unlink`, `mq_getattr`, `mq_setattr`, `mq_send` and `mq_receive`. Create a queue with the name `/jobs` and the flags `O_CREAT | O_RDWR`. Writing the name goes through the [9P export `mqueue`](../9p.md#изменяемый-экспорт-в-ram), and blocked senders and readers wait through the microkernel. The [guest check](src/bin/probes/named_queues.rs) runs in the direct and 9P profiles. `mq_timedsend` and `mq_timedreceive` use an absolute deadline based on `CLOCK_REALTIME` if the operation must wait. When the deadline expires, the call returns `ETIMEDOUT`. With `O_NONBLOCK`, an unavailable operation immediately returns `EAGAIN`. `mq_notify` supports `SIGEV_SIGNAL`, `SIGEV_NONE` and deregistration. Only one process per queue can register for an event. On the transition from an empty queue to a non-empty one, the service delivers the message to a reader already waiting. If a reader's request is cancelled and the message remains in the queue, the service delivers a notification with the code `SI_MESGQ`, the value `sigval`, the PID and the real UID of the sender. Space for the signal is reserved at registration; when the limit is exhausted, the call returns `EAGAIN`. [POSIX mq_receive](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mq_receive.html) · [POSIX mq_notify](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mq_notify.html)

`mq_notify(SIGEV_THREAD)` calls `sigev_notify_function` with the passed `sigev_value` in a separate detached thread. In C, the attributes are set by `sigev_notify_attributes`. In Rust, use `mqueue::mq_notify_thread`. The thread is reserved at registration and waits for a one-shot response from the POSIX service via microkernel IPC. Delivery uses the same transition of the queue from empty to non-empty. Deregistration, closing the registered descriptor, `exec` and process exit release the wait. [Guest check](tests/pthread-mq-notify.c)

<a id="очереди-сообщений-system-v"></a>

## System V message queues

The [Rust API](src/sysv_message.rs) and [`<sys/msg.h>`](include/sys/msg.h) give guest programs System V queues. Start with `msgget(IPC_PRIVATE, 0600)`. `msgsnd` sends a body with a positive type, `msgrcv` selects a message by type, and `msgctl` reads information (`IPC_STAT`), changes the owner, mode and quota (`IPC_SET`) or removes the queue (`IPC_RMID`). For a shared key, use `ftok` with a path in the 9P namespace.

The user POSIX service stores eight queues and up to 16 messages in total, including empty ones. One body holds up to 4088 bytes, and the initial queue quota is 16 KiB. Blocking operations wait through microkernel IPC. A caught signal interrupts the wait with `EINTR`, and removing the queue terminates waiters with `EIDRM`.

The call path goes through the [IPC adapter](src/server/message_queues.rs) into the [queue domain](src/message_queue.rs). With a negative type, `MessageQueues::receive` takes the first message with the lowest matching type. If copying fails, the message remains in the queue. `make -C os check` runs the [guest check](src/bin/probes/message_queues.rs) in both profiles. [POSIX msgrcv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/msgrcv.html)

<a id="наборы-семафоров-system-v"></a>

## System V semaphore sets

The [Rust API](src/sysv_semaphore.rs) and [`<sys/sem.h>`](include/sys/sem.h) provide `semget`, `semop` and the operations `semctl`. For a trial run, create a set via `semget(IPC_PRIVATE, 1, 0600)` and increment the zeroth semaphore by one using `semop`. For a shared key, use `ftok` with a path in the 9P namespace.

In a C program, declare `union semun { int val; struct semid_ds *buf; unsigned short *array; };`. Pass `val` for `SETVAL`, `buf` for `IPC_STAT` and `IPC_SET` or `array` for `GETALL` and `SETALL`.

The [set domain](src/semaphore_set.rs) supports eight sets, up to 16 semaphores per set and up to 32 operations in the array. Operations are executed in order and published together. On blocking, a record of the wait for the first unexecutable operation is retained. `SEM_UNDO` stores adjustments by PID, `SETVAL` and `SETALL` clear the corresponding adjustments, and process exit applies the remaining adjustments within the permissible counter range.

The [IPC adapter](src/server/semaphore_sets.rs) retains the operation array for the duration of the wait. A caught signal terminates `semop` with `EINTR` or restarts it on `SA_RESTART`. Removing the set terminates waiters with `EIDRM`. The [guest check](src/bin/probes/semaphore_sets.rs) runs in both profiles as part of `make -C os check`. [POSIX semop](https://pubs.opengroup.org/onlinepubs/9799919799/functions/semop.html) · [POSIX semctl](https://pubs.opengroup.org/onlinepubs/9799919799/functions/semctl.html)

<a id="общая-память-system-v"></a>

## System V shared memory

The [Rust API](src/sysv_shared_memory.rs) and [`<sys/shm.h>`](include/sys/shm.h) provide `shmget`, `shmat`, `shmdt` and `shmctl`. For a first run, create a segment via `shmget(IPC_PRIVATE, 4096, 0600)` and attach it via `shmat(id, NULL, 0)`. For a shared key, use `ftok` with a path in the 9P namespace.

The [segment domain](src/shared_memory.rs) stores keys, permissions, timestamps and attachments by PID. `IPC_RMID` releases the key immediately, while the memory remains accessible to previous attachments until the last detach. A new segment with the same key gets a new identifier. The profile supports eight segments of up to 1 MiB each and eight attachments per process.

The [IPC adapter](src/server/shared_memory.rs) has the microkernel map the shared pages. `SHM_RND` rounds the address down to `SHMLBA`, and `SHM_RDONLY` forbids writing. An attachment is rejected if the range is already occupied. Detaching uses the initial address of the attachment and the call `shmdt`. With `fork`, the child inherits the attachments. A successful `exec` and process exit remove them, while on failure of `exec` the previous attachments remain. The [guest check](src/bin/shm-probe.rs) runs in both profiles as part of `make -C os check`. [POSIX shmat](https://pubs.opengroup.org/onlinepubs/9799919799/functions/shmat.html) · [POSIX shmctl](https://pubs.opengroup.org/onlinepubs/9799919799/functions/shmctl.html)

<a id="динамическая-загрузка"></a>

## Dynamic loading

Guest Rust loads DCPU-32 ELF32 libraries via `dcpu32_user::dynamic::Library`. `Library::open` opens the file through the POSIX service and obtains its data via 9P in the standard profile. `Library::open_with` additionally accepts a function for resolving import names. It must return a consistent address for each name, and the import objects must live as long as the library can access them. `Library::symbol` returns the address of an exported symbol. The address is valid while the library is loaded. To call a symbol, Rust code needs its exact signature and calling convention.

The [ELF and relocation check](src/dynamic/elf.rs) works with bytes and does not access devices. The [mapping adapter](src/dynamic/mapping.rs) places the object in private pages, applies relocations and sets the final permissions through the microkernel. A load failure releases temporary mappings. The Rust API loads a single object and resolves its imports through a search passed by the process. The C API loads the entire graph `DT_NEEDED` via 9P. Dependency names containing a slash are used as paths, while simple names are searched in `/lib` and `/usr/lib`. On error, only the mappings opened by the current operation are removed. [Library format](../../docs/abi.md#51-разделяемый-объект)

In C, include `<dlfcn.h>` and call `dlopen("/libexample.so", RTLD_NOW | RTLD_LOCAL)`. Obtain the export via `dlsym`, address information via `dladdr`, then close the descriptor via `dlclose`. `dlerror` returns and resets the last error of the current thread. Both modes `RTLD_NOW` and `RTLD_LAZY` perform relocations at load time. Names without directories are resolved relative to the working directory. Reopening the same inode reuses the mapping. `RTLD_GLOBAL` publishes exports for subsequent loads. A dependency remains mapped while it is reachable from an open descriptor via `DT_NEEDED` links or resolved imports. The cycle is unloaded when the last such descriptor disappears. The process registry holds 32 libraries at the same time.

`dlopen(NULL, …)` opens the shared lookup scope of the current process. First the exported symbols of the main program are searched, then the symbols of globally loaded libraries. The same order applies to relocations of a plugin with normal symbol visibility, even when the plugin has a definition with the same name. Libraries with `DT_SYMBOLIC` and definitions with `STV_PROTECTED` retain their own binding. To export a specific symbol, pass `--export-dynamic-symbol=NAME` to the linker, for example via Rust `-C link-arg=--export-dynamic-symbol=NAME`. `-E` exports all suitable global and weak definitions of the program. `dladdr` describes the addresses of mapped libraries. [Process registry](src/dynamic/registry.rs) · [POSIX dlopen](https://pubs.opengroup.org/onlinepubs/9799919799/functions/dlopen.html)

Rustc selects `dcpu32-ld` from the sysroot. If the sysroot was built before `--export-dynamic-symbol` appeared, update the installed linker from the project root.

```sh
cargo build --locked --release -p dcpu32-rust --bin dcpu32-ld
host=$("$RUSTC" -vV | sed -n 's/^host: //p')
sysroot=$("$RUSTC" --print sysroot)
install -m 755 target/release/dcpu32-ld "$sysroot/lib/rustlib/$host/bin/dcpu32-ld"
```

Run `make -C os dynamic-loader-check`. The [guest program](src/bin/dynamic-loader-probe.rs) loads a library from the archive, checks BSS and code write protection, resolves an import to an export of the main program and unloads the object. [End-to-end run via 9P](../tests/dynamic-loader.py)

<a id="создание-процесса-и-ожидание"></a>

## Process creation and waiting

`fork()` returns the PID of the new process to the parent and zero to the child. The kernel copies the process pages, and the server creates a separate descriptor table. Inherited references to an open file share its position. Closing a descriptor in one process preserves the other process's reference. An unfinished file name transfer in the child starts over. [Rust example](src/bin/fork-probe.rs)

`pthread_atfork(prepare, parent, child)` from `<pthread.h>` registers process creation handlers. `fork()` in C and Rust calls `prepare` in reverse registration order. Then each process calls its own `parent` or `child` handlers in forward order. On a creation error, the parent handlers run, and the C call returns the original error in `errno`. A null pointer skips the corresponding handler.

In C, the function `pthread_sigmask()` from `<signal.h>` changes the calling thread's mask or reads it when `set == NULL`. The error code is returned directly, and the value `errno` is preserved.

In C, the function `pthread_self()` returns the identifier of the current thread of type `pthread_t`. Compare identifiers of live threads of the same process via `pthread_equal(a, b)`. In Rust, use `pthread::thread_self()`.

In C, the call `pthread_create(&thread, NULL, start, arg)` creates a joinable thread with a stack of 64 KiB and a guard page. Set the stack size via `pthread_attr_setstacksize`, the guard area size via `pthread_attr_setguardsize`. Zero disables the guard area. Libc rounds it up to whole pages, and `pthread_attr_getguardsize` returns the original value. The minimum stack size is 16 KiB (`PTHREAD_STACK_MIN`); the entire range allocated by libc must fit within 255 pages, including the guard and startup data. The microkernel frees this mapping when the thread exits.

`pthread_attr_setstack` takes the lower address and size of an application range available for reading and writing. Both bounds must be aligned to 16 bytes. `pthread_attr_getstack` returns the given range. The application is responsible for protecting and freeing this stack and may reuse it after `pthread_join`. Use `pthread_attr_init` to initialize the attributes and `pthread_attr_setdetachstate` to select mode `PTHREAD_CREATE_DETACHED`. Guest C programs with `pthread_attr_t` must be rebuilt after the structure changes. [Guest check](tests/pthread-stack.c)

`pthread_rwlock_t` allows multiple readers or a single writer. When the lock is held, a waiting thread uses the microkernel wait queue. The last reader or writer wakes the waiters upon release. Readers may join active readers while a writer is waiting. Variants `timed*` use `CLOCK_REALTIME`; variants `clock*` also accept `CLOCK_MONOTONIC`. For `PTHREAD_PROCESS_SHARED`, place the object in shared memory. [Lock state](src/pthread/rwlock.rs) · [Guest check](tests/pthread-rwlock.c)

The header `<threads.h>` provides ISO C threads, mutexes, conditions, one-time initialization, and `tss_*` keys. The start function `thrd_create` returns a signed `int`, which `thrd_join` receives. The implementation uses the same microkernel scheduler and wait queue as pthread. `tss_*` keys store per-thread values and call registered destructors on exit. The `thread_local` declarations require TLS relocation support in the compiler and linker, which is not yet available. [C ABI](src/ffi/threads.rs) · [Guest check](tests/pthread-c11.c)

`pthread_getcpuclockid` returns the live thread clock of the current process. `CLOCK_THREAD_CPUTIME_ID` selects the calling thread. `clock_gettime` and `clock_getres` use one-microsecond resolution. The microkernel accounts for thread execution and for the work of servers on its requests. `_POSIX_THREAD_CPUTIME` and `sysconf(_SC_THREAD_CPUTIME)` report version `202405`. `clock_nanosleep` on the current thread's clock returns `EINVAL` for both kinds of identifier. After a thread terminates, its clock identifier ceases to be valid. `timer_create` accepts both kinds of thread clock identifiers. A timer belongs to the process and is disarmed when the thread whose clock it measures exits. After that, the timer remains available for querying state and deletion, and an attempt to restart it returns `EINVAL`. [Guest check](tests/pthread-cpu-clock.c)

`<sched.h>` and pthread support system contention (`PTHREAD_SCOPE_SYSTEM`), the normal policy `SCHED_OTHER` with priority 0, and the real-time policies `SCHED_FIFO` and `SCHED_RR` with priorities 1–32. Assigning a real-time policy requires effective UID 0. Calls with a PID address the process's initial thread; with a TID, a specific thread. `nice` controls the quantum of `SCHED_OTHER`; for `SCHED_RR` the quantum is 10 ms. A thread `SCHED_FIFO` yields to an equal priority on `sched_yield` or when blocking. Synchronous IPC temporarily raises the priority of the POSIX service and the 9P backend serving it to the priority of the waiting client. The priority also applies when handling a deferred reply, for example on timeout `poll`. The header `<unistd.h>` and `sysconf` report version `202405` for process and thread scheduling. By default, new threads inherit the policy, and `PTHREAD_EXPLICIT_SCHED` selects it from the attributes. Support for `PTHREAD_SCOPE_PROCESS` is not yet available. [Guest check](tests/pthread-scheduling.c)

`pthread_join(thread, &result)` waits for termination and writes the pointer returned by the thread function. Pass `NULL` to skip the write. `pthread_detach(thread)` marks the thread as detached. For a worker thread, the kernel frees the slot on termination, or immediately if the thread has already terminated. The initial thread's record stores the PID until the process terminates. The application memory pointed to by the result remains at the application's disposal. Both functions return an error code directly and preserve `errno`.

`pthread_exit(value)` terminates the calling thread. A neighboring thread can obtain `value` via `pthread_join`, including when the initial thread exits. When the last thread terminates, the library calls `exit(0)`: the `atexit` handlers run, and the parent receives a zero status via `waitpid`.

The macros `pthread_cleanup_push(routine, arg)` and `pthread_cleanup_pop(execute)` form a pair within a single C lexical scope. A call to `pop(0)` removes the top handler. A nonzero argument additionally calls it. On an explicit `pthread_exit`, the library calls the remaining handlers of the current thread from the last registered to the first.

`pthread_spin_lock` acquires a free lock with an atomic operation. When the lock is held, the thread yields the processor to the scheduler before retrying. `pthread_spin_trylock` immediately returns `EBUSY`. To use it after `fork`, place the object in shared memory and pass `PTHREAD_PROCESS_SHARED` at initialization. In Rust, `pthread::SpinLock` is available.

`pthread_barrier_init` accepts a participant count from 1 to 2147483647. In each round, `pthread_barrier_wait` returns `PTHREAD_BARRIER_SERIAL_THREAD` to one participant and 0 to the others. To synchronize processes, set `PTHREAD_PROCESS_SHARED` in the attribute and place the barrier in shared memory. In Rust, the same contract is provided by `pthread::Barrier`, where `Ok(true)` is received by one participant of the round.

`pthread_once(&control, initialize)` performs initialization once. Declare `static pthread_once_t control = PTHREAD_ONCE_INIT`. All calls for this object return after the result is published. If the initializer called `pthread_exit`, another thread may retry. In a child process after `fork`, completed initializations are preserved and the calling thread's initialization continues.

`pthread_key_create` allocates a process-wide key. Each thread stores its own value for `pthread_getspecific` and `pthread_setspecific`. On exit, after the cleanup handlers, the library zeroes the value before calling its destructor. The destructor may set the value again. The limits are available as `PTHREAD_KEYS_MAX` and `PTHREAD_DESTRUCTOR_ITERATIONS` in `<limits.h>` and via `sysconf`. Deletion frees the slot without calling destructors. The next key in the same slot receives a different generation. In DCPU-32, accessing a deleted key yields `NULL` from `pthread_getspecific` or `EINVAL` from `pthread_setspecific` and `pthread_key_delete`. [Guest check](tests/pthread-keys.c)

For static guest C programs using `_Thread_local`, pass `-emulated-tls` to the DCPU-32 LLVM backend and link `libdcpu32c.a`. The library initializes each variable on first access, keeps its storage live through pthread key destructors, and releases it on thread exit. Run `make -C os pthread-emutls-check` to exercise C thread-local storage in the direct and 9P boot profiles. [Guest check](tests/pthread-emutls.c)

For a shared object, add `-code-model=large` so imported calls reach the whole guest address space. The `dlopen` loader resolves the object's `__emutls_get_address` import to the process runtime. To share an executable TLS variable named `name` with that object, link the executable with `--export-dynamic-symbol=__emutls_v.name`. Closing and reopening the object gives its own variables fresh values. Storage created by the old instance is released when the accessing thread exits. [9P guest check](tests/pthread-emutls-dynamic.c)

`pthread_cancel` requests deferred cancellation of a thread in its own process. It works in `pthread_testcancel`, `pthread_join`, waits on condition variables and semaphores, `wait`, `waitpid`, `waitid`, `sleep`, `nanosleep`, `clock_nanosleep`, `thrd_sleep`, `sigwait`, `sigwaitinfo`, `sigtimedwait`, `sigsuspend`, and `pause`. An already blocked call can also be cancelled. On cancellation, libc calls the cleanup handlers in reverse order, then the key destructors. A successful `pthread_join` writes `PTHREAD_CANCELED` to the output parameter. Cancelling a waiter preserves the target thread's result or the child process status for the next call. [Guest sleep and wait check](tests/pthread-cancel-process.c)

New threads start with deferred cancellation. A thread can select `PTHREAD_CANCEL_ASYNCHRONOUS` to accept a pending request when the microkernel resumes user code, including in a loop without system calls. A blocked POSIX file operation uses the usual cancellation protocol with the POSIX server before the thread runs its cleanup handlers. A pending request stays queued while cancellation is disabled. [Guest check](tests/pthread-cancel.c) · [Microkernel implementation](../kernel/src/scheduler/cancellation.rs)

`pread`, `pwrite`, `preadv`, and `pwritev` check the thread's pending cancellation before forwarding the request to the POSIX service. If cancellation is enabled and already requested, the function terminates the thread with `PTHREAD_CANCELED` before reading or writing. [Guest check](tests/pthread-cancel-positioned.c)

In Rust, use `pthread::create`, `pthread::thread_join`, and `pthread::thread_detach`. For a custom stack, pass its start, length, C start function, argument, and detach flag to `unsafe pthread::create_on_stack`. The stack must remain available until the thread exits. The low-level `pthread::start_on_stack` takes an entry point that itself calls `pthread::exit_worker`.

A worker thread can read and write an ordinary file via a descriptor opened by another thread of the process. After `read` and `write`, both threads see the same position. The calls `pread` and `pwrite` preserve it.

`pthread_mutex_*` support normal, error-checking, and recursive mutexes. In C, use `PTHREAD_MUTEX_INITIALIZER` or `pthread_mutex_init`. The functions return an error code directly and preserve `errno`. In Rust, `pthread::Mutex` and `pthread::MutexAttr` are available. For `PTHREAD_PROCESS_SHARED`, place the object in a writable `MAP_SHARED` mapping. The guest test creates it in POSIX shared memory via a 9P export and blocks a process using a different virtual address of the same word.

An uncontended normal mutex is acquired and released via CAS. Under contention, the microkernel checks the word's state before blocking, and on release clears the word and wakes the waiters in a single trap. `pthread_mutex_timedlock` accepts an absolute deadline per `CLOCK_REALTIME`; `pthread_mutex_clocklock` also accepts `CLOCK_MONOTONIC`. A robust mutex returns `EOWNERDEAD` to the next owner after the termination of the thread that held the lock. [Rust mutexes](src/pthread.rs) · [Guest test](src/bin/probes/pthread_mutex.rs)

`PTHREAD_PRIO_NONE` is the default mutex protocol. With `PTHREAD_PRIO_INHERIT`, waiting threads pass their priority to the mutex owner, including along the wait chain. The microkernel accounts for the base priority separately. For a mutex in shared memory, it checks the mapping of the same physical word at the owner. The protocol applies to normal and robust mutexes. `PTHREAD_PRIO_PROTECT` raises the owner's effective priority to the highest ceiling of the held mutexes. Set the ceiling via `pthread_mutexattr_setprioceiling` or change it while holding the lock via `pthread_mutex_setprioceiling`. The range matches `SCHED_FIFO`; the default value is 1. Raising above the base priority requires effective UID 0. When waiting on a condition variable, the ceiling is removed together with the mutex release and applied on reacquisition. [Guest C ABI check](tests/pthread-mutex-protocol.c)

Condition variables are available in C via `pthread_cond_*` and in Rust via `pthread::Condvar`. The application checks the condition in a loop under the mutex. Waiting releases the mutex and registers in a single trap. Before returning after a wakeup, process signal, or timeout, the library reacquires the mutex. A recursive mutex with a depth greater than one remains held. `signal` wakes one waiter, `broadcast` wakes all.

`pthread_condattr_setclock` selects `CLOCK_REALTIME` or `CLOCK_MONOTONIC` for `pthread_cond_timedwait`. `pthread_cond_clockwait` takes the clock explicitly. Mode `PTHREAD_PROCESS_SHARED` works in a writable `MAP_SHARED`. When a wait is cancelled, libc reacquires the mutex and only then runs the cleanup handlers. The microkernel removes the cancelled thread from the queue so that the next `pthread_cond_signal` can wake another waiter. [Rust condition variables](src/pthread/condition.rs) · [Shared memory test](src/bin/probes/pthread_condition.rs) · [Cancellation test](tests/pthread-cancel-waits.c)

`_POSIX_THREAD_PROCESS_SHARED` and `sysconf(_SC_THREAD_PROCESS_SHARED)` return `202405`. Two processes can open the same `shm_open` object, map it at different virtual addresses, and synchronize via a mutex and condition variable placed in it. In the 9P profile, the name is resolved by the file service, and waiting and wakeup are bound to the shared page by the microkernel. [C ABI check](tests/sysconf-options.c)

`_Fork()` from `<unistd.h>` creates a process without calling handlers and is available from a signal handler. In Rust this corresponds to `fork_without_handlers()`. `posix_spawn()` also uses this path. The call is available from a worker thread. In the child process, only a copy of the calling thread runs, and open descriptions, named queues, and System V segments are inherited from the process. [Implementation](src/atfork.rs) · [Guest check](src/bin/fork-probe.rs) · [POSIX fork](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fork.html)

The Rust call `waitpid(pid, options)` returns a pair of PID and encoded status. A positive PID selects a specific child, `-1` selects any, 0 selects a child from the calling process's group, and a value less than `-1` selects a child from the group numbered `-pid`. If a matching child is still running, `WNOHANG` returns `(0, 0)`. If there are no matching children, the call returns `ECHILD`. In C, use `waitpid(pid, &status, options)` or `wait(&status)` and the macros from `<sys/wait.h>`. On a result of 0 and on error, the variable `status` retains its previous value.

In Rust, the call `waitid(idtype, id, options)` returns `Ok(Some(WaitInfo))` with the PID, real UID, event code, and status. In C, the call `waitid(P_PID, child, &info, WEXITED | WNOWAIT)` returns 0 and fills in `siginfo_t`. `P_PID` selects a child, `P_PGID` selects a group, `P_ALL` selects all children. Specify at least one event from `WEXITED`, `WSTOPPED`, and `WCONTINUED`. For `CLD_EXITED`, the `si_status` field contains the full 32-bit exit code. For other events, it contains the signal number. With `WNOWAIT`, the event remains available for the next `waitid` or `waitpid`. If matching children exist but the desired event is not yet available, `WNOHANG` returns `Ok(None)` in Rust and zeroes `si_pid` and `si_signo` in C. [POSIX waitid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/waitid.html) · [Guest check](src/bin/fork-probe.rs)

<a id="группы-процессов-и-сеансы"></a>

### Process groups and sessions

Boot applications start in the session and group 1. `getppid` returns the parent's PID or 0 for a process without a parent. `getpgrp()` returns the current process's PGID. `getpgid(pid)` and `getsid(pid)` query the group and session of the specified process. A PID of 0 selects the current process.

`setpgid(pid, pgid)` changes the group of the current process or of its child in the same session. For example, `setpgid(child, 0)` creates a group with the child's PID. The parent may call this function only before the child's successful `execve` or `fexecve`. `setsid()` creates a session and a group with the calling process's PID, if its PID is free as a group number. `fork` inherits the group and session, and starting a new image preserves them. Controlling terminals and job control signals are not yet available. [Scheduler policy](../kernel/src/scheduler/process.rs) · [Guest example](src/bin/fork-probe.rs) · [C ABI](include/unistd.h)

<a id="сетевой-порядок-байтов"></a>

### Network byte order

In C, the header `<arpa/inet.h>` provides `htons` and `htonl` for writing 16- and 32-bit numbers in network byte order and `ntohs` and `ntohl` for the reverse conversion. The functions `inet_pton` and `inet_ntop` convert IPv4 and IPv6 addresses between text and network bytes in process memory. For legacy applications, `inet_addr` accepts one to four components in decimal, octal, or hexadecimal notation: for example, `127.1` means `127.0.0.1`. A parse error and the broadcast address yield the same value. `inet_ntoa` returns the decimal IPv4 notation in a shared buffer that is overwritten on the next call. For an address with a port, use `struct sockaddr_in` or `struct sockaddr_in6`; for the result of `getsockname` of an unknown family, use `struct sockaddr_storage`. The guest transport supports local sockets `AF_UNIX`.

In `<netdb.h>`, lookup of a protocol by name, alias, or number and sequential iteration over records are available. For example, `getprotobyname("tcp")->p_proto` in the standard image equals 6. Before dereferencing the result, the application checks it for NULL. Records are read from `/etc/protocols` in the process's namespace. `setprotoent(1)` rewinds the directory and keeps the descriptor open between lookups; `endprotoent()` closes it. [Directory format](../rootfs/etc/protocols) · [Guest test](tests/protocol-db.c)

The same header provides `getservbyname`, `getservbyport`, `getservent`, `setservent` and `endservent`. They read `/etc/services` through the guest file namespace. For example, `getservbyname("www", "tcp")` in the standard image returns an HTTP record, and `ntohs(entry->s_port)` gives 80. When searching by port, pass `htons(port)`. A null protocol pointer allows any transport. The functions use shared storage for the service lookup result, while the protocol database has its own cursor and result. [Service reference](../rootfs/etc/services) · [Guest test](tests/protocol-db.c)

`gai_strerror(code)` returns an immutable message for each code `EAI_*` from `<netdb.h>`. For `EAI_SYSTEM`, the specific reason can be found from the saved `errno`. For an unknown code, including 0, the function returns the string `Unknown address lookup error`.

`getnameinfo` converts an IPv4 or IPv6 address into a host and service name. Host names are first looked up in `/etc/hosts`. If there is no record, the resolver requests PTR through the same DNS server as `getaddrinfo()`. For IPv4, `in-addr.arpa` is used; for IPv6, `ip6.arpa`; and for IPv6 with an embedded IPv4 address, the embedded address zone. `NI_NUMERICHOST` skips the host name lookup. Service names are taken from `/etc/services` in the process namespace. For TCP and UDP, different names can be assigned to the same port. If there is no record, the function returns the numeric address or port, and with `NI_NAMEREQD` returns `EAI_NONAME` for an unknown host. A temporary DNS failure returns `EAI_AGAIN`. For a known local zone, `getnameinfo()` returns `%eth0`, and with `NI_NUMERICSCOPE` returns `%1`. `getaddrinfo()` accepts both variants for a link-local address. Each call independently reads the directories and saves the enumeration position `getservent`. [Guest check](tests/nameinfo.c)

`getaddrinfo` performs a forward lookup through the same directories. For example, `getaddrinfo("localhost", "http", &hints, &list)` with `SOCK_STREAM` gives addresses for port 80. With `AF_INET6`, the `AI_V4MAPPED` option allows IPv4 addresses to be returned, and `AI_ALL` together with it enables both families. The list belongs to the calling code: `freeaddrinfo` frees it or a detached tail. After a lookup in `/etc/hosts`, the resolver reads the current `/etc/resolv.conf` through the process namespace. It uses up to three `nameserver` records with numeric IPv4 or IPv6 addresses in the order they are declared. For example, `nameserver fd77::1` selects an IPv6 server at the other end of the guest Ethernet. In the standard profile, `nameserver fe80::1%eth0` contacts a DNS server on the same channel from the local address `fe80::2`. The zone can be specified by interface name or its index, for example `%1`. A, AAAA and PTR queries follow the address family of the selected server. On a temporary error, the resolver tries the next server. The resolver chooses a random identifier and source UDP port for the query. For a truncated UDP response, the resolver repeats the query over TCP to the same server. `AI_ADDRCONFIG` takes into account the families available in the guest network service. A TCP response is limited to 4096 bytes; up to 16 addresses are stored for each record type. [Guest check](tests/addrinfo.c)

The `search` directive sets up to six suffixes, and `domain` sets one. The last of these directives takes effect. By default, names with one or more dots are first checked as absolute. `options ndots:N` sets a different threshold from 0 to 15. For a name with a trailing dot, no suffixes are added. If there are no addresses for the current name, the resolver checks the next one, and a temporary failure stops the search.

By default, the resolver gives each attempt 750 ms, and the entire search three seconds. `options timeout:N` sets the time per attempt in whole seconds. Positive values are limited to 30 seconds. The overall limit for all name variants and address types is the greater of three seconds and the time of two passes over the configured servers. A truncated response and the TCP retry use the deadline of the same attempt. [Guest DNS check](../tests/network-dns.py)

When the network service is enabled, `if_nameindex()` from `<net/if.h>` returns `eth0` with index 1 and a terminating record. `if_nametoindex()` and `if_indextoname()` use the same data. Free the list via `if_freenameindex()`. Without the network service, only the terminating record is available. A lookup of an unknown interface reports `ENXIO`. In Rust, the same interface returns `socket::network_interface()`. [Check with network](../net/examples/network-dns-probe.rs) · [Check without network](tests/host-identity.c)

The IPv4 network directory is available through `getnetent`, `getnetbyname` and `getnetbyaddr`. In `/etc/networks`, each record contains a name, one to four decimal octets, and optional aliases. The `n_net` field contains the network number in host byte order; for example, `172.16` gives `0xac10`. The application copies the needed fields before the next access to the directory and synchronizes calls from multiple threads. `setnetent` restarts the iteration, and `endnetent` frees resources. [Guest check](tests/protocol-db.c)

`gethostent()` sequentially returns `/etc/hosts` records, including the canonical name, aliases, and the address in network byte order. At the end of the file, the function returns NULL. `sethostent(1)` rewinds the directory and holds the descriptor with `FD_CLOEXEC`. A call to `endhostent()` closes it. For enumeration from multiple threads, the application synchronizes accesses and copies the needed fields before the next call. [Guest check](tests/addrinfo.c)

When `inet_ntoa` is called, the native DCPU-32 ABI passes the address of a copy of `struct in_addr`. For C code that the project builds with the intermediate ARM frontend of Clang, the header selects an entry point that passes the same IPv4 address as a single 32-bit word. Both entry points use the same formatter. [ABI guest test](tests/network-order.c)

<a id="потоковые-сокеты-ipv6"></a>

### IPv6 stream sockets

Opening `socket(AF_INET6, SOCK_STREAM, IPPROTO_TCP)` allocates a session in the `tcp6` export of the 9P network service. The client uses `connect` for an outgoing connection or `bind`, `listen` and `accept4` for an incoming one. In Rust, `bind_ipv6`, `connect_ipv6` and `accept4_ipv6` are available for these addresses. Incoming EOF and `shutdown(SHUT_WR)` close only the corresponding direction of the stream. [TCP IPv6 guest check](../tests/network-tcp6.py)

Binding to `::` accepts TCP connections on `fd77::2` and on the channel-local `fe80::2`. For an accepted connection, `getsockname` reports the destination address, and for `fe80::/64` addresses the local and remote name contain the index `eth0` in `sin6_scope_id`. For an outgoing connection to a neighbor, an address from `getaddrinfo("fe80::1%eth0", …)` can be passed.

For a `AF_INET6` stream socket, `IPV6_V6ONLY=0` can be set before binding. Binding to `::` in this mode reserves the port for both families. A single `accept4` accepts connections from the shared queue, and IPv4 addresses are returned as `::ffff:a.b.c.d`. The same addresses can be passed to `bind` and `connect`. By default, `IPV6_V6ONLY` equals 1.

To restart a TCP listener, set `SO_REUSEADDR` at the `SOL_SOCKET` level before `bind` on the old and new sockets. Accepted connections inherit the option. After the old listener is closed, the new one can take the port while previous connections are still open or are in `TIME_WAIT`. Two listeners on overlapping addresses and ports at the same time are prohibited. [Restart guest check](../tests/network-accept.py)

With `bind` with port 0, as well as with `connect` or `listen` of an unbound TCP socket, the network service starts searching for a free port from a random position in the range 49152–65535. It skips ports with overlapping addresses, including still-active TCP bindings after the descriptor is closed. The application obtains the assigned port via `getsockname`. [Outgoing TCP check](../tests/network-connect.py)

For short TCP writes, enable `<netinet/tcp.h>` and set `setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &enabled, sizeof enabled)`. A nonzero value disables the Nagle algorithm, zero restores it. The current value is returned by `getsockopt()`. The option is shared by descriptor duplicates, and accepted connections inherit the listener's setting. In Rust, `dcpu32_user::socket::{getsockopt, setsockopt, TCP_NODELAY}` are used. The service reads and writes one byte 0 or 1 in `tcp/N/nodelay` or `tcp6/N/nodelay` via 9P. [TCP over Ethernet check](../tests/network-tcp6.py)

For TCP, empty `send` and `sendmsg` check the write state via 9P. On a socket that has not yet established a connection, they return `ENOTCONN`; on a connection with an open write side, zero; after `shutdown(SHUT_WR)` or `shutdown(SHUT_RDWR)`, `EPIPE`. The `MSG_NOSIGNAL` flag suppresses `SIGPIPE`. [Guest check](../tests/network-connect.py)

After a FIN from the remote side, `poll` reports readiness to read the remaining data and EOF. While the local write side is open, the socket can still report `POLLOUT`. When both directions are closed, `POLLHUP` is available even before the local FIN is acknowledged. In this state, `POLLIN` allows the data to be read to the end and EOF to be obtained. [Guest check](../tests/network-tcp6.py)

A reset of an established TCP connection creates a pending error `ECONNRESET`. Until it is retrieved, `poll` reports `POLLERR` together with `POLLHUP`. Previously received data remains available. The error is taken by the first write operation, a read after the data is exhausted, or `getsockopt(SOL_SOCKET, SO_ERROR)`. Descriptor duplicates share this error. The POSIX service reads it via `tcp/N/error` or `tcp6/N/error`. A single 9P request reads four bytes from offset zero and resets the value. `connect-result` still stores the outcome of the connection attempt. [Guest check](../tests/network-connect.py)

In C, a call to `sendto` on `SOCK_STREAM` or `SOCK_SEQPACKET` sends data to the connected peer regardless of the address passed. On `SOCK_STREAM`, a call to `recvfrom` reads the stream according to the rules of `recv` and, on success, sets the address length to zero. With `NULL`, instead of the address, both functions immediately call `send` or `recv`. The other calls first request `SO_TYPE`. [Guest check](../tests/network-connect.py)

<a id="датаграммы-ipv6"></a>

### IPv6 datagrams

Guest applications open `socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP)` and pass `struct sockaddr_in6` to `bind`, `connect`, `sendto` and `sendmsg`. `recvfrom` and `recvmsg` return the sender's address. `getsockname` and `getpeername` report the local and remote addresses. In Rust, `bind_ipv6`, `connect_ipv6`, `sendto_ipv6`, `recvfrom_ipv6` and their variants with I/O vectors are available. The operations use the [`udp6` export of the 9P network service](../README.md#ipv6-в-сетевой-службе).

By default, `IPV6_V6ONLY` equals 1. In this mode, IPv4 and IPv6 UDP sockets can use the same port number, including when binding to `0.0.0.0` and `::`. For a UDP socket `AF_INET6`, `IPV6_V6ONLY=0` can be set before binding. Binding such a socket to `::` reserves the port in both families. The address `::ffff:0.0.0.0` reserves the port only for IPv4, while a specific address restricts the binding to its family. IPv4 datagrams are visible to the application as `::ffff:a.b.c.d` and can contain up to 1472 bytes.

A null `sin6_scope_id` selects the default interface. The index `eth0` explicitly selects the same interface, and an unknown index returns `ENODEV`. For a received link-local address, libc returns the Ethernet interface index. The `sin6_flowinfo` field is zeroed when the address is returned. [Guest check of C ABI and Rust API](../tests/network-udp.py)

To send UDP to `255.255.255.255` or the subnet broadcast address, enable `SO_BROADCAST` at the `SOL_SOCKET` level. The network service checks the option at `connect` and on every send. When the option is disabled, these operations return `EACCES`. The rule applies to IPv4-mapped addresses. Descriptor duplicates use a single option value. [Guest check](../tests/network-udp.py)

`SO_REUSEADDR` allows overlapping UDP bindings if the option is enabled on every socket with such a binding. A unicast datagram has one recipient. The service first considers a match with the connected peer address, then an exact local address, a match between the socket family and the packet family, and the time of a successful `bind`. When conditions are equal, the socket bound last receives it. A broadcast datagram is delivered to all matching queues. [Rebind guest check](../tests/network-udp.py)

With `bind` with port 0 or the first operation `connect` or `sendto` on an unbound UDP internet socket, the network service selects a free port in the range 49152–65535. It starts the search from a random position obtained from the guest entropy device and skips ports occupied by overlapping bindings. The assigned port is available via `getsockname` and is preserved when the UDP socket is disconnected from the remote address. [Ephemeral port selection](https://www.rfc-editor.org/rfc/rfc6056.html#section-3.3.1)

To receive IPv6 multicast, bind a UDP socket to a port on the group address or on `::`. In C, pass `struct ipv6_mreq` from `<netinet/in.h>` to `setsockopt` with level `IPPROTO_IPV6` and option `IPV6_JOIN_GROUP` or `IPV6_LEAVE_GROUP`. In Rust, use `join_ipv6_group` and `leave_ipv6_group`. The index 0 selects `eth0`. Descriptor duplicates share membership, and closing the last reference to the socket removes its subscriptions. Via `udp6/N/ctl`, the POSIX service passes the commands `join АДРЕС` and `leave АДРЕС` to the 9P server. The server stores up to four groups per socket and subscribes the Ethernet interface until the last member leaves. [Multicast guest check](../tests/network-udp.py)

For connected UDP sockets, `shutdown` closes reading, writing, or both directions via `udp/N/ctl` or `udp6/N/ctl`. `SHUT_RD` preserves the queue of already received datagrams and stops receiving new ones. After the queue is exhausted, `recv` returns zero, and the C call `recvfrom` also sets the address length to zero. Rust wrappers that return a mandatory sender address return `ENOTCONN` in this case. `SHUT_WR` prohibits further sending with error `EPIPE`. After both directions are closed, `poll` reports `POLLHUP`. Descriptor duplicates share state. A socket without an assigned peer responds to `shutdown` with error `ENOTCONN`. [Guest check](../tests/network-udp.py)

### IPv4 multicast

To receive IPv4 multicast, bind the UDP socket `AF_INET` to a port on the group address or on `0.0.0.0`. In C, pass `struct ip_mreq` from `<netinet/in.h>` to `setsockopt` with level `IPPROTO_IP` and option `IP_ADD_MEMBERSHIP` or `IP_DROP_MEMBERSHIP`. The `imr_multiaddr` field specifies the group, and `imr_interface` specifies `0.0.0.0` to select the default interface or the address of the guest `eth0` (`10.77.0.2`). In Rust, `join_ipv4_group` and `leave_ipv4_group` are available.

The POSIX service writes `join группа интерфейс` or `leave группа интерфейс` to `udp/N/ctl` via 9P. Descriptors after `dup` use the membership of a single socket. Each receiving socket joins the group separately, and closing the last socket with a given membership removes the interface subscription. [Rust API](src/socket.rs) · [Guest check](../tests/network-udp.py)

<a id="локальные-потоковые-сокеты"></a>

### Local stream sockets

`sockatmark(fd)` returns 0 for local sockets, since their queues lack out-of-band data marks. The check preserves the receive queue. For an open descriptor of another type, error `ENOTTY` is returned; for an invalid one, `EBADF`.

`socketpair(AF_UNIX, SOCK_STREAM, 0)` creates two connected descriptors. Both directions transfer bytes via `read` and `write`, including buffered IPC calls. `SOCK_NONBLOCK`, `SOCK_CLOEXEC` and `SOCK_CLOFORK` are set at creation. `dup` and `fork` share the state of the socket end. `shutdown(SHUT_WR)` stops writing, and the other end reads the queue to the end and receives EOF. `SHUT_RD` stops reading and frees the receive queue. Readiness is reflected in `poll` and `select`, and `fstat` reports the socket type. The Rust API is in `dcpu32_user::socket`, the C API in `<sys/socket.h>`. [Guest example](src/bin/socketpair-probe.rs) · [POSIX socketpair](https://pubs.opengroup.org/onlinepubs/9799919799/functions/socketpair.html)

`send` and `recv` use the same buffered exchange. `MSG_NOSIGNAL` returns `EPIPE` without a signal. `MSG_PEEK` copies the available bytes, keeping them in the queue. `MSG_WAITALL` continues reading across IPC buffer boundaries up to the specified length and returns the part read on EOF, interruption, or non-blocking wait. When combined with `MSG_PEEK | MSG_WAITALL`, the available bytes are returned. Unsupported flags give `EOPNOTSUPP`. [POSIX send](https://pubs.opengroup.org/onlinepubs/9799919799/functions/send.html) · [POSIX recv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/recv.html)

`sendmsg` and `recvmsg` transfer data over a connected stream socket through a list of 1–16 buffers. In Rust, the functions accept buffer slices; in C, `struct msghdr` is used. The microkernel validates the list and transfers data in the order of `iovec`. Partial results and the flags `MSG_PEEK`, `MSG_WAITALL`, and `MSG_NOSIGNAL` are supported. [Guest check](src/bin/socketpair-probe.rs) · [POSIX sendmsg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sendmsg.html) · [POSIX recvmsg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/recvmsg.html)

For `SCM_RIGHTS`, use `sendmsg_with_rights` and `recvmsg_with_rights` in Rust, or `msg_control` with `SOL_SOCKET` and `SCM_RIGHTS` in C. Together with at least one byte of data, up to 32 descriptors can be sent. The receiver obtains new descriptor numbers that share the original open descriptions, including offsets and status flags. `MSG_CMSG_CLOEXEC` and `MSG_CMSG_CLOFORK` set the flags of the new descriptors before the call returns. If space is insufficient or `RLIMIT_NOFILE` is reached, `MSG_CTRUNC` is returned. `MSG_PEEK` yields separate descriptors and keeps the message in the queue. Without a control-data buffer, an ordinary read releases the transferred references. Data after the section with `SCM_RIGHTS` is available to the next call. [C ABI](include/sys/socket.h) · [Guest check](src/bin/probes/socket_rights.rs)

The timeouts `SO_RCVTIMEO` and `SO_SNDTIMEO` are set via `setsockopt` in C and `setsockopt_timeval` in Rust. A zero `timeval` removes the limit, while a nonzero value sets an interval according to the guest's monotonic clock. The parameters are shared by the descriptors of one socket after `dup` and `fork`. A socket obtained via `accept` starts with zero timeouts. `SO_RCVTIMEO` limits the wait for reading, and `accept`, `SO_SNDTIMEO` limit writing and blocking `connect`. When the period expires, `EAGAIN` is returned if the operation has not yet transferred anything. `MSG_WAITALL` uses a single deadline and returns the bytes already read. An intercepted signal terminates a timed call with `EINTR` if bytes have not yet been transferred. `MSG_DONTWAIT` makes a single call to `send`, `recv`, `sendmsg`, or `recvmsg` non-blocking while preserving the value of `O_NONBLOCK`. [Guest check](src/bin/probes/socket_timeouts.rs)

<a id="локальные-датаграммы"></a>

### Local datagrams

`AF_UNIX/SOCK_DGRAM` supports `socketpair` and names in `/tmp`, including the 9P profile. `sendto` accepts a destination address, and `recvfrom` returns the sender's name if it was specified when sending. `connect` selects the default recipient and restricts reception to that sender. `sendto` can specify a different recipient. `connect` with `AF_UNSPEC` in C and `disconnect_datagram` in Rust remove this binding. [Guest example](src/bin/probes/unix_datagram.rs)

A single read operation receives one datagram, including a zero-size datagram. With a small buffer, the tail is discarded if `MSG_PEEK` is absent. `recvmsg` reports truncation via `MSG_TRUNC`, and the same flag on input returns the original datagram length. `MSG_WAITALL` preserves the message boundary. The service stores up to 16 messages of up to 3968 bytes each, up to eight per socket. This pool is shared by datagrams and `SOCK_SEQPACKET`. `poll`, timeouts, and `MSG_DONTWAIT` use the shared event loop of the POSIX service. [Queues](src/descriptors/packet.rs)

In C, the destination or source address is available via `msg_name` in `sendmsg` and `recvmsg`. In Rust, `sendmsg_to` and `recvmsg_from` are provided for this. Each datagram can transfer up to 32 descriptors via `SCM_RIGHTS`, including a message with a zero-length data buffer. Truncation of data (`MSG_TRUNC`) and of descriptors (`MSG_CTRUNC`) is reported independently. After `MSG_PEEK`, the message remains in the queue. Closing the socket, clearing the queue when the recipient changes, and ordinary reception release the remaining references. [Guest check](src/bin/probes/unix_datagram_rights.rs) · [C ABI](include/sys/socket.h)

<a id="именованные-соединения"></a>

### Named connections

A named connection is created by the calls `socket(AF_UNIX, SOCK_STREAM, 0)`, `bind`, and `listen`. The client calls `socket` and `connect`; the server obtains a descriptor via `accept`. In Rust, the path is specified by `UnixAddress::new(b"/tmp/service.sock")`. In C, `struct sockaddr_un` is used with a terminating NUL in `sun_path`. `getsockname` and `getpeername` return addresses, and for an unnamed end only the family is returned. [Guest example](src/bin/probes/unix_socket.rs) · [Rust API](src/socket.rs) · [sys/un.h](include/sys/un.h)

`accept4` sets `SOCK_NONBLOCK`, `SOCK_CLOEXEC`, and `SOCK_CLOFORK` on the accepted socket before the descriptor is issued. Whether to wait for a connection is determined by the listener mode. Unknown bits yield `EINVAL` while keeping the connection in the queue. In Rust, use `dcpu32_user::socket::accept4(fd, flags)`; in C, use `accept4(fd, address, &length, flags)` from `<sys/socket.h>`. [POSIX accept](https://pubs.opengroup.org/onlinepubs/9799919799/functions/accept.html) · [Guest check](src/bin/probes/unix_socket.rs)

`getsockopt` at the `SOL_SOCKET` level returns `SOCK_STREAM` for `SO_TYPE` and the current listener state for `SO_ACCEPTCONN`. `SO_SNDBUF` and `SO_RCVBUF` report the fixed queue capacity in each direction, 4096 bytes. The options are available for reading in Rust and C. [POSIX getsockopt](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getsockopt.html)

`bind` creates a `S_IFSOCK` node in `/tmp` or on a writable exFAT, taking `umask` into account. `connect` resolves the path through the namespace, checks write permission on the node, and finds the listener by the pair of volume number and inode. Renaming preserves the binding, and `unlink` frees the name for a new socket. Open connections continue to work after the name is removed. Closing the last listener descriptor leaves its node until `unlink`. In the 9P profile, the node is created by the file service. [9P namespace](../9p.md#загрузочное-пространство-имён)

`accept`, `accept4`, and `connect` check for a pending thread cancellation. For blocking operations, the POSIX service stores the wait by the thread's IPC address. On cancellation, it removes the wait while preserving the listener and the initiated connection attempt as long as the corresponding sockets remain open. `send`, `sendto`, `sendmsg`, `recv`, `recvfrom`, and `recvmsg` use the same mechanism. Ordinary `read`, `readv`, `write`, and `writev` on a socket also support waiting and cancellation from a worker thread. On cancellation of `MSG_WAITALL`, bytes already copied remain in the thread's buffer, and the cancelled wait no longer reads from the socket.

Worker threads can create pairs via `socketpair`, put a socket into listening mode, and obtain the local and remote addresses. For a datagram socket, the address can be reset via `connect(AF_UNSPEC)`. After `shutdown(SHUT_WR)`, a pending read on the other end receives EOF when the data queue becomes empty. [Guest check](tests/pthread-cancel-socket.c)

<a id="соединения-с-границами-сообщений"></a>

### Connections with message boundaries

`AF_UNIX/SOCK_SEQPACKET` supports unnamed pairs via `socketpair` and named connections via `bind`, `listen`, `connect`, and `accept4`. Names in the 9P profile go through the same namespace as stream sockets. Start with the `socketpair(AF_UNIX, SOCK_SEQPACKET, 0)`, `send(a, b"hello", 0)`, `recv(b, &mut buffer, 0)` scenario from the Rust API. [Guest scenario](src/bin/probes/unix_seqpacket.rs) · [Connection queue](src/descriptors/connect.rs) · [I/O adapter](src/server/pipe_io/packet.rs)

Each send forms one message of up to 3968 bytes. `recvmsg` sets `MSG_EOR` for the complete message, including an empty one, and `MSG_TRUNC` on data truncation. `MSG_WAITALL` reads within a single message, and `SCM_RIGHTS` transfers up to 32 open descriptions along with the message. `sendto` uses the established connection; `recvfrom` returns the sender's name if one was specified. The POSIX flag `MSG_EOR` in the receiving `recvmsg` allows an empty message to be distinguished from EOF. [POSIX socket](https://pubs.opengroup.org/onlinepubs/9799919799/functions/socket.html) · [POSIX recvmsg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/recvmsg.html)

After `shutdown(SHUT_WR)`, the receiver drains the queue and receives EOF. The opposite direction remains open. Closing with unread incoming messages and closing a listener with pending `accept` connections give the other side a single `ECONNRESET` event. It is received by the first send, receive, or read call `SO_ERROR`. [Message queues](src/descriptors/packet.rs)

An empty queue blocks `accept` or yields `EAGAIN` under `O_NONBLOCK`. `poll` and `select` report the listener's readiness for reading when `accept` can accept a connection. The profile supports up to eight pending connections per listener when free stream buffers are available. When the queue fills, `connect` waits up to five seconds according to the guest's monotonic clock. In `O_NONBLOCK` mode, it returns `EINPROGRESS`, and a repeated call during the wait yields `EALREADY`. An intercepted signal without `SA_RESTART` interrupts the blocking call with `EINTR` while preserving the connection attempt. Under `SA_RESTART`, the call continues to wait for the same attempt within the original deadline. When the deadline expires, the attempt is removed from `ETIMEDOUT`. `poll` and `select` signal completion by readiness for writing, and `getsockopt(SOL_SOCKET, SO_ERROR)` returns and clears the deferred error. [POSIX connect](https://pubs.opengroup.org/onlinepubs/9799919799/functions/connect.html) · [POSIX sigaction](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigaction.html) · [POSIX accept](https://pubs.opengroup.org/onlinepubs/9799919799/functions/accept.html)

<a id="блокировки-диапазонов"></a>

### Range locks

For regular files, `F_GETLK`, `F_SETLK`, `F_SETLKW`, and the commands `F_OFD_*` are available via C `fcntl(fd, command, &flock)` or Rust `lock::fcntl_lock`. `lockf` uses the same process locks. Ranges relative to the start of the file, the current position, and the end of the file are supported. A zero length covers all bytes up to the maximum offset, including bytes added subsequently. Locks are advisory and are applied on lock requests.

A process lock is released when any of its descriptors for the same file is closed and after the process exits. After `fork`, the child receives a reference to the open description if the descriptor is inherited. Description locks remain in effect as long as at least one descriptor refers to it. Closing `FD_CLOEXEC` follows the same rules.

A non-blocking request reports a conflict via `EAGAIN`. A blocking request remembers the absolute range before waiting. An intercepted signal terminates it with `EINTR` without acquisition. A detected wait cycle between process owners yields `EDEADLK`. The service limit is 64 held ranges. [C ABI](include/fcntl.h) · [Guest example](src/bin/lock-probe.rs) · [POSIX fcntl](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fcntl.html)

<a id="синхронная-запись"></a>

<a id="синхронное-чтение-и-запись"></a>

### Synchronous read and write

A worker pthread can call `fsync`, `fdatasync`, or `sync` after a write from another thread via `MAP_SHARED`. On exFAT, a guest test verifies the saved bytes after a restart with a read-only volume. [Write check](src/bin/exfat-probe.rs) · [Check after restart](../tests/exfat.py)

`sync()` flushes pending writes from shared mappings to their storage and requests a full flush of the persistent volume via `Tfsync` on the volume's root `fid`. This also works for a volume mounted under `/storage/data`. The system call does not require an application descriptor. The Rust API returns the result of the operation, while C `sync(void)` has no return value. [POSIX sync](https://man7.org/linux/man-pages/man3/sync.3p.html)

`fsync(fd)` requests that the file's data be saved together with the metadata. `fdatasync(fd)` requests the data and the metadata needed to read it. For 9P, these variants are passed as `Tfsync` on an open `fid`. Export to RAM confirms completion in memory.

`fsync`, `fdatasync`, and `msync` check for a pending thread cancellation before requesting the POSIX service. With cancellation disabled, the synchronization is performed, and the cancellation request is retained until the next cancellation point after the state is restored. [Guest check](tests/pthread-cancel-sync.c)

`sysconf(_SC_FSYNC)`, the macro `_POSIX_FSYNC` in `<unistd.h>`, and the command `getconf _POSIX_FSYNC` report the value `202405` for the file synchronization option. [POSIX sysconf](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/unistd.h.html)

Applications can check in `#if` also `_POSIX_MONOTONIC_CLOCK`, `_POSIX_SHARED_MEMORY_OBJECTS`, `_POSIX_JOB_CONTROL`, and `_POSIX_SAVED_IDS`. The corresponding requests `sysconf()` and `getconf` give the same values. [Check from a guest C application](tests/sysconf-options.c)

The flags `O_SYNC` and `O_DSYNC` apply to `write`, `pwrite`, and `writev`. The flag is stored in the open description and is visible via `F_GETFL` after `dup` or `fork`. If both are set, `O_SYNC` applies. A multi-block `writev` sends a single `Tfsync` after the accepted data. On a flush error, the call returns an error and preserves the previous offset. The storage may already have accepted the data. [Guest example](src/bin/sync-probe.rs) · [POSIX write](https://pubs.opengroup.org/onlinepubs/9799919799/functions/write.html)

`O_RSYNC` is available for regular files. Before `read`, `pread`, `readv`, and `preadv`, the file service completes pending writes, including writes via shared mappings. By default and with `O_DSYNC`, the data and the metadata needed for reading are synchronized. With `O_SYNC`, the service also saves metadata updated on read before returning the bytes. In the 9P profile, `Tfsync` is used for this. `F_SETFL` sets the synchronization flags on the shared open file description. [Guest check](src/bin/sync-probe.rs) · [POSIX open](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open.html)

`pathconf(path, _PC_SYNC_IO)` and `fpathconf(fd, _PC_SYNC_IO)` return `1` for files that support synchronous I/O. For a directory, pipe, and other unsupported objects, Rust returns `None`, C returns `-1` and preserves `errno`, and `getconf _POSIX_SYNC_IO путь` outputs `undefined`. Path resolution and descriptor errors are returned in the usual way. [POSIX pathconf](https://man7.org/linux/man-pages/man3/fpathconf.3p.html)

The exFAT check via 9P writes to `MAP_SHARED`, performs a read with `O_RSYNC`, and reboots the guest with the same disk. In both synchronization modes, after the restart the data saved at the time of the read must be readable. [exFAT guest check](../tests/exfat.py)

<a id="резервирование-места"></a>

### Space reservation

`_POSIX_ADVISORY_INFO`, `sysconf(_SC_ADVISORY_INFO)`, and `getconf _POSIX_ADVISORY_INFO` report the `202405` revision. On regular tmpfs files, reservation, I/O hints, and buffer-size recommendations are available. Support for reservation on a specific volume can be checked via `_PC_FALLOC`.

A worker pthread can change the file size via `truncate`, `ftruncate` and reserve space via `posix_fallocate`. Other threads see the new size through their descriptors for the same file. The shared position of the open file is preserved. [Guest check](src/bin/semaphore-probe.rs)

`posix_fadvise(fd, offset, len, advice)` accepts a hint `POSIX_FADV_*` about access to a byte range. A zero length specifies the range from the offset to the maximum file position. C returns the error code directly and preserves `errno`. The POSIX service validates the descriptor, returns `ESPIPE` for pipes and FIFOs, and `EINVAL` for a negative length or an unknown hint. Negative offsets are allowed. In the current profiles, hints leave the cache settings unchanged, so local state of the POSIX service is sufficient to handle them. The position and file size are preserved. A worker pthread can pass a hint for an open file or create a FIFO via `mkfifoat`. For an open FIFO, `posix_fadvise` returns `ESPIPE` and preserves the ability to exchange data. [C header](include/fcntl.h) · [Guest check](src/bin/file-probe.rs) · [POSIX posix_fadvise](https://pubs.opengroup.org/onlinepubs/9799919799/functions/posix_fadvise.html)

`posix_fallocate(fd, offset, len)` is available in Rust and in C via [fcntl.h](include/fcntl.h). For a writable regular file, it reserves space up to `offset + len` and increases the size if necessary. Existing bytes and the position of the open description are preserved. The new area reads as zeros. C returns the error code directly and preserves `errno`. `RLIMIT_FSIZE` limits the end of the requested range even if its bytes are already within the file size. If the limit is exceeded, the call returns `EFBIG` and sends `SIGXFSZ`. [POSIX posix_fallocate](https://man7.org/linux/man-pages/man3/posix_fallocate.3p.html)

tmpfs uses memory already allocated for the file. Regular exFAT reserves clusters in the allocation table. TexFAT returns `EOPNOTSUPP` because copy-on-write may require new clusters even within an existing file. The user POSIX service sends the 9P extension `Tallocate` (216) with a 32-bit open `fid` and two 64-bit fields `offset` and `len` in little-endian order. An empty `Rallocate` (217) confirms the reservation. [9P handler](src/ninep/server.rs) · [Guest check](src/bin/probes/file_allocation.rs)

`pathconf(path, _PC_FALLOC)` and `fpathconf(fd, _PC_FALLOC)` return `1` if the volume supports reservation for a regular file. The request also works with a descriptor for reading. For TexFAT, USTAR, and unsupported object types, C returns `-1` while preserving `errno`, Rust returns `None`. `getconf _POSIX_FALLOC путь` outputs `1` or `undefined`. [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fpathconf.html)

<a id="векторный-ввод-и-вывод"></a>

### Vector input and output

`readv` and `writev` transfer bytes across a list of up to 16 buffers in list order. In Rust, pass a slice of buffers, for example `writev(fd, &[header, body])`. In C, pass an array `struct iovec` of `<sys/uio.h>`. Zero-length elements are skipped. A total length above `SSIZE_MAX` yields `EINVAL` before any data transfer.

A regular file preserves the shared offset after `dup` and `fork`. The POSIX service handles the entire list in a single request, including when 9P transfers the data in several blocks. On a pipe, a write with a total length up to `PIPE_BUF` is atomic. A long blocking write to a pipe may interleave with other writes. A terminal preserves the boundaries of a short read. [Rust API](src/uio.rs) · [C ABI](include/sys/uio.h) · [Guest example](src/bin/uio-probe.rs)

`preadv(fd, buffers, offset)` and `pwritev(fd, buffers, offset)` use the same list with an explicit 64-bit offset and preserve the position of the open description. `pwritev` uses the supplied offset and, when `O_APPEND` is set, behaves like `pwrite`. A positional call on a pipe, socket, or terminal returns `ESPIPE` for a suitable access direction. After part of the list has been transferred successfully, a subsequent buffer error returns the number of bytes already transferred. In C, both functions are declared in `<sys/uio.h>`. [Rust API](src/uio.rs) · [Guest example](src/bin/uio-probe.rs) · [preadv and pwritev](https://man.freebsd.org/cgi/man.cgi?query=preadv&sektion=2)

<a id="готовность-ввода-и-вывода"></a>

### Input and output readiness

`poll` accepts up to 32 descriptors. The timeout in milliseconds is measured by monotonic time. Zero checks immediately, a negative value waits for events. Pipes, the console, and regular files are available, including those opened via 9P. Close, error, and invalid-descriptor events are returned regardless of the requested mask. A canonical console reports readiness after a line is entered or EOF. A signal handler interrupts the wait with `EINTR`. The Rust API is in `dcpu32_user::poll`, the C API is in `<poll.h>`. [Guest example](src/bin/poll-probe.rs)

`ppoll` uses the same set of descriptors and accepts a relative `timespec`. A positive fractional microsecond is rounded up. A null pointer to the timeout means waiting without a limit. If a signal mask is passed, the kernel installs it before checking the descriptors and restores the original one on exit. If readiness coincides with signal delivery under the temporary mask, the call returns `EINTR`, including under `SA_RESTART`. [POSIX ppoll](https://pubs.opengroup.org/onlinepubs/9799919799/functions/poll.html)

`select` and `pselect` accept separate sets for reading, writing, and exceptional conditions. Descriptors from 0 to `nfds - 1` are considered, and the capacity of a set is 32. The result is the number of bits set in all three sets. On an error, including `EBADF` and `EINTR`, the input sets are preserved. When the timeout expires, they are cleared. A regular file, including one opened via 9P, is ready in all requested sets. Pipe EOF is considered readiness for reading. For pipes and the console there are no exceptional conditions in this profile. `select` accepts `timeval` in seconds and microseconds and preserves its value. `pselect` accepts `timespec` and a temporary mask according to the rules of `ppoll`. The Rust API is in `dcpu32_user::select`, the C API is in `<sys/select.h>`. [POSIX pselect](https://pubs.opengroup.org/onlinepubs/9799919799/functions/pselect.html)

<a id="сигналы-внутри-процесса"></a>

### Signals within a process

The `SA_SIGINFO` flag gives the handler the signal number, a pointer to `siginfo_t`, and a pointer to `ucontext_t`. In C, assign the function to the `sa_sigaction` field of the `sigaction` structure. In Rust, create an action via `SigAction::with_info`. Both objects are valid during the handler. `kill` and `raise` report `SI_USER`, the PID, and the real UID of the sender. `SIGCHLD` reports the PID, real UID, and child status with the same codes `CLD_*` as `waitid`. Signals from the kernel, for example from `alarm`, report `SI_KERNEL`.

The context contains the registers, PC, and mask of the interrupted execution. Returning from the handler restores the copy that the kernel saved separately. [Guest test](src/bin/signal-wait-probe.rs) · [POSIX sigaction](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigaction.html)

A guest application in C obtains `setjmp`, `longjmp`, `_setjmp`, `_longjmp`, `sigsetjmp`, and `siglongjmp` from `<setjmp.h>`. Verify preservation via `if (sigsetjmp(env, 1) == 0)` in a function that remains active until the jump. The first call returns zero, and after the jump the passed value is returned, or one if zero was passed. `sigsetjmp(env, 1)` saves the signal mask for restoration via `siglongjmp`. The pairs `setjmp` and `longjmp`, `_setjmp` and `_longjmp`, as well as `sigsetjmp(env, 0)` and `siglongjmp` leave the mask unchanged across the jump. [POSIX setjmp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/setjmp.html) · [POSIX sigsetjmp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigsetjmp.html)

During the jump, the kernel releases the abandoned handler frames, restores the alternate stack state, and installs the saved continuation address. The guest test checks nested handlers and delivery of a pending signal after mask restoration in both OS profiles. [Guest test](tests/jump.s)

A hardware exception invokes the handler in the task that caused it. For `SIGILL`, the `si_addr` field points to the instruction, and `si_code` reports `ILL_ILLOPC` or `ILL_PRVOPC`. For `SIGSEGV` and `SIGBUS`, the `si_addr` field contains the virtual address of the access. `SEGV_MAPERR` means no mapping, `SEGV_ACCERR` means a protection violation, `BUS_ADRALN` means a misalignment violation, `BUS_ADRERR` means a physical access fault.

The default action, blocking, or ignoring a synchronous signal terminates the task with that signal. The guest test terminates the process from the handler via `dcpu32_user::exit`, corresponding to the C function `_exit`. POSIX leaves a normal return from such a handler undefined. [Guest test](src/bin/vm-probe.rs) · [POSIX signal rules](https://pubs.opengroup.org/onlinepubs/9799919799/functions/V2_chap02.html#tag_16_04_03)

<a id="резервный-стек-обработчика"></a>

#### Handler alternate stack

In C, pass to `sigaltstack()` a `stack_t` structure with the address of a writable area, its size, and `ss_flags = 0`. In Rust, use `signal::sigaltstack(Some(SignalStack { … }))`. Allocate at least `MINSIGSTKSZ` bytes (2048); the typical size of `SIGSTKSZ` is 8192. The area is needed until the stack is disabled or replaced. Set `SA_ONSTACK` on the signal action so that the handler can run even when the main stack is unavailable.

A state query returns `SS_ONSTACK` inside a handler on the alternate stack. A nested handler continues from the current SP. In `ucontext_t.uc_stack`, the flag describes the state before entering the handler. An attempt to change the active stack returns `EPERM`. To disable the stack after returning, pass `SS_DISABLE`. A child inherits the setting on `fork()`. A successful `exec()` resets it. [Guest test](src/bin/vm-probe.rs) · [POSIX sigaltstack](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigaltstack.html)

`alarm(seconds)` sets a single delivery timeout for `SIGALRM` per process. The countdown uses monotonic time. A new call replaces the timeout, and zero cancels it. The previous remaining time is returned, rounded up to a second. An already generated signal remains queued. A child after `fork` starts without a timer, while `exec` preserves the timeout. The Rust call is in `dcpu32_user::time`, the C declaration is in `<unistd.h>`. [Guest check](src/bin/clock-probe.rs)

`sigwait` accepts one pending signal from a previously blocked set. If there are several matches, the kernel chooses the lowest number. The mask and the action of the accepted signal are preserved. Explicitly ignored signals are discarded at generation. A blocked `SIGCHLD` can be accepted with the default action and then the child status can be collected via `waitpid`. A foreign handler may run during the wait, after which the library continues waiting. The C call returns the error number directly and writes the signal number only on success. [POSIX sigwait](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigwait.html)

`sigwaitinfo()` and `sigtimedwait()` accept a signal from the same blocked set and return the cause and sender information. For `SIGCHLD`, the full child exit code is available. In Rust, both calls return `SigInfo`. In C, the result is the signal number, the data is written through an optional pointer, and an error is returned via `errno`.

Deferred cancellation of `sigwait`, `sigwaitinfo`, or `sigtimedwait` stops the wait without removing the signal from the queue. On cancellation of `sigsuspend`, the microkernel restores the previous mask before invoking cleanup handlers. [Guest check](tests/pthread-cancel-signals.c)

`sigtimedwait()` counts a relative timeout by the monotonic clock, rounded up to a microsecond. A zero timeout polls already pending signals. `EAGAIN` means the timeout expired, and `EINTR` means interruption by a foreign handler, including one installed with `SA_RESTART`. In C, a null pointer to the timeout specifies waiting without a timeout. [Guest test](src/bin/signal-wait-probe.rs) · [POSIX sigtimedwait](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigtimedwait.html)

`sig2str()` writes the signal name without the `SIG` prefix into a buffer of size `SIG2STR_MAX`. `str2sig()` accepts names, decimal numbers, and entries of the form `RTMIN+1` and `RTMAX-1`. On error, the result and `errno` are preserved. Rust provides `signal::signal_name()` and `signal::signal_number()`. [C header](include/signal.h) · [POSIX sig2str and str2sig](https://pubs.opengroup.org/onlinepubs/9799919799/functions/str2sig.html)

`psignal()` and `psiginfo()` from `<signal.h>` write a signal description to `stderr`. A non-empty prefix is separated from the description by a colon and a space. These functions and `perror()` use normal stream buffering, preserving its orientation. On successful output, `errno` is preserved, and on a write error, `errno` and the stream error indicator are set. [POSIX psiginfo](https://pubs.opengroup.org/onlinepubs/9799919799/functions/psiginfo.html) · [POSIX perror](https://pubs.opengroup.org/onlinepubs/9799919799/functions/perror.html)

`sigqueue()` sends a signal to one process. In C, pass `union sigval`; in Rust, pass the original 32-bit value. The receiver reads `si_value` on `SI_QUEUE` from `sigwaitinfo()`, `sigtimedwait()`, or a handler with `SA_SIGINFO`. For a single number, the send order is preserved. Among pending real-time signals, the lowest number is chosen. The range `SIGRTMIN…SIGRTMAX` contains eight numbers from 25 to 32.

Each sender may have up to 32 pending entries across all receivers. Each receiver's queue also holds 32 entries. Filling it yields `EAGAIN`. Receiving or resetting a signal frees an entry. Ordinary `kill()` and `raise()` merge repetitions of the same number. A child starts without pending signals, and an entry already delivered to another process's queue is preserved after the sender exits. [Guest test](src/bin/signal-wait-probe.rs) · [POSIX sigqueue](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigqueue.html)

`sigsuspend` atomically replaces the mask and waits for signal delivery. The handler runs with the temporary mask and the rules of `sigaction`. On return from the handler, the kernel restores the previous mask, and the call completes with `EINTR` even under `SA_RESTART`. `pause` waits with the current mask. Stopping the process and signals with an ignored action preserve the wait. The Rust calls are in `dcpu32_user::signal`, the C headers are `<signal.h>` and `<unistd.h>`. [Guest example](src/bin/signal-wait-probe.rs)


`raise`, `sigaction`, `sigprocmask`, and `sigpending` are supported. In Rust they are in `dcpu32_user::signal`, and the C interface also includes `signal` and signal-set operations. `raise` delivers an unblocked signal before returning. Several blocked instances of the same signal are merged. `sigprocmask` delivers the unblocked signals on return to user code.

The handler receives the signal number. On a normal return, the kernel restores the interrupted registers and mask. `fork` inherits the modes and mask, and the child's pending signal list starts empty. On `execve` and `fexecve`, handlers are reset, while ignoring, the mask, and pending signals are preserved. `SIGKILL` and `SIGSTOP` cannot be blocked or caught. The current profile supports numbers 1–21 and up to eight nested handlers. Catching hardware exceptions is not yet available. [Guest example](src/bin/fork-probe.rs) · [Delivery policy](../kernel/src/scheduler/signal.rs) · [C header](include/signal.h)

`kill(pid, sig)` works from Rust and C. A positive PID selects the process, zero selects the caller's group, a negative PID less than −1 selects the group with that number modulo, and −1 selects all user processes. Signal 0 checks existence and permissions. The kernel permits sending when the effective UID is 0 or when the sender's real or effective UID matches the receiver's real or saved UID. The POSIX service passes these UIDs in the confirmation of `setuid`, `seteuid`, and image changes. A group call succeeds if at least one target is accessible.

`killpg(pgid, sig)` from `<signal.h>` sends a signal to the group with a number greater than 1 under the same rules as `kill(-pgid, sig)`. For numbers 1 and below, DCPU-32 returns `EINVAL`. In Rust, use `dcpu32_user::signal::killpg`. [POSIX killpg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/killpg.html)

An unblocked signal with a user handler wakes the process from `waitpid`, a deferred read or write of a pipe, and a wait for terminal input. The POSIX service confirms cancellation while the process is still waiting. After the handler, a call that transferred no data completes with `EINTR` or is retried under `SA_RESTART`. If part of the data has already been transferred, the call returns its count. The service continues handling requests from other processes while the terminal waits for input. The typed part of a canonical line is preserved when a read is cancelled. [Terminal test](src/bin/terminal-probe.rs) · [Pipe test](src/bin/pipe-probe.rs)

`SIGSTOP` and the default action for `SIGTSTP` suspend the process while preserving pending IPC. A process can block, ignore, or catch `SIGTSTP`. The default action for `SIGTSTP`, `SIGTTIN`, and `SIGTTOU` is stop. In an orphaned group, the default action discards such a signal. `SIGCONT` resumes it even when the signal is masked or ignored. Members of the same session can send `SIGCONT` regardless of UID. Generating a stop signal clears a pending `SIGCONT`, and generating `SIGCONT` clears pending stop signals. `waitpid` with `WUNTRACED` reports a stop, with `WCONTINUED` reports a continue. Each status is issued once. In C they are parsed by `WIFSTOPPED`, `WSTOPSIG`, and `WIFCONTINUED`. In Rust, the stop status has the low byte `0x7f` and the signal number in the high byte, and the continue status equals `0xffff`. `tcgetpgrp` and `tcsetpgrp` work for the controlling console descriptor and groups in its boot session. With `ISIG`, the character `VINTR` (Ctrl+C by default) sends `SIGINT` to the entire foreground group, including processes without a pending read. The character `VSUSP` (Ctrl+Z by default) sends `SIGTSTP` to the same group. Zero disables the corresponding control character. Before sending a signal, the terminal discards accumulated input if `NOFLSH` is off. On Ctrl+C, the interactive `sh` clears the current command and shows the prompt again. On Unix, launching with `--console` passes the control bytes to the guest. For a real TTY it uses `stty` and restores the settings on normal exit or error. The interactive shell assigns the foreground group to the entire pipeline and returns the terminal after a stop or termination. A pending read of a stopped group resumes after `fg`. [Shell pipeline](../programs/README.md#как-проследить-конвейер)

A background read from the controlling console sends `SIGTTIN` to the group, including in non-blocking mode. If the calling process ignores or blocks `SIGTTIN`, or its group is orphaned, the read returns `EIO`. After `SIGCONT`, a deferred read checks the foreground group again, even if the UART is silent.

Background recording with flag `TOSTOP` and calls `tcsetattr` and `tcsetpgrp` send to group `SIGTTOU` before the terminal is changed. Ignoring or blocking `SIGTTOU` allows the operation. For an orphaned group without this exception, `EIO` applies. By default `TOSTOP` is off. On a signal with handler `SA_RESTART`, the kernel repeats the operation if it has not yet transferred data or changed the terminal. [Guest check](src/bin/foreground-probe.rs)

When a process exits, the kernel checks whether the group has lost its last connection to a parent in another group of the same session. If stopped processes remain in such a group, each live member receives first `SIGHUP`, then `SIGCONT`. System adoption via PID 1 preserves the ability to obtain status via `waitpid`, but does not create a new connection for job control. Ordinary children started by PID 1 itself retain this connection. `setpgid` and `setsid` change the current membership, and orphan notifications are generated on exit. [POSIX rule](https://pubs.opengroup.org/onlinepubs/9799919799/functions/_Exit.html)

`SIGCHLD` notifies the parent about a child stopping, continuing, and terminating. By default the notification is ignored, and the status is available via `waitpid`. `SA_NOCLDSTOP` suppresses stop and continue notifications while preserving statuses. With explicit `SIG_IGN` or `SA_NOCLDWAIT`, a terminated child is released immediately, without a status or termination notification. When there are no more matching children, a waiting `waitpid` returns `ECHILD`. Multiple waiting `SIGCHLD` are merged. If the signal is blocked, reading the last available status clears the pending notification.

<a id="календарное-время-utc"></a>

## UTC calendar time

In C, include `<time.h>` and call `gmtime_r(&seconds, &result)`, where `seconds` is `time_t` in seconds since the Unix epoch. `gmtime` uses a buffer that is overwritten on the next successful call. The result contains a zero UTC offset, `tm_isdst == 0`, and the static string `UTC`. If the year does not fit in `tm_year`, the functions return `NULL` and set `errno` to `EOVERFLOW`.

In Rust, use `dcpu32_user::calendar::CivilTime::from_epoch(seconds)`. It returns the absolute year and month from 1 to 12 for any `i64`. The same calculations are used by `date` after applying the offset of the selected zone. [Implementation](src/calendar.rs) · [Guest check](src/bin/clock-probe.rs) · [POSIX gmtime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/gmtime.html)

<a id="локальное-календарное-время"></a>

## Local calendar time

`localtime` and `localtime_r` use `TZ` from the application environment. `tzset()` updates `tzname[0]` and `tzname[1]`, the flag `daylight`, and `timezone` in seconds west of UTC. Both conversion functions also update these variables. `tm_gmtoff` is expressed in seconds east of UTC, and `tm_zone` points to the abbreviation for the selected season. After changing `TZ`, obtain a new result. `localtime` and `gmtime` use a shared static `struct tm`.

Strings with POSIX rules are supported, for example `EST5EDT,M3.2.0,M11.1.0`, as are the built-in names `UTC`, `GMT`, `Etc/UTC`, `:UTC`. An empty, missing, or unsupported value of `TZ` means UTC. Libc loads IANA names such as `Europe/London` from `/usr/share/zoneinfo` through the guest namespace. To update the database, rebuild the shell archive with `make shell-image TZDATA_DIR=/path/to/zoneinfo` in `os`; the build uses `/usr/share/zoneinfo` on the host by default. The `dcpu32_user::calendar::TimeZone` module performs the calculation with an explicitly passed zone, including transition rules that the guest utilities use. [POSIX localtime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/localtime.html) · [POSIX tzset](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tzset.html)

`mktime(&tm)` performs the reverse conversion. It normalizes the signed calendar fields and, on success, fills `struct tm` in the same way as `localtime`. A zero `tm_isdst` selects the standard offset, a positive one selects the daylight saving offset if defined. With a negative `tm_isdst`, a repeated hour is resolved in favor of the earlier moment, and a skipped hour by the standard offset. The value `-1` may mean the last second of 1969 of the year in UTC. On overflow, the function sets `EOVERFLOW` and preserves `tm_wday`, so this member can be set in advance to `-1` to check the result. [POSIX mktime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mktime.html)

<a id="локали-и-кодировки"></a>

## Locales and encodings

`localedef` installs compiled `LC_MESSAGES` records with expressions `yesexpr` and `noexpr`. For example, a definition from file `responses` can be installed with the command `localedef -i responses /tmp/example`, and then read in a new process via `LOCPATH=/tmp LC_MESSAGES=example locale -k LC_MESSAGES`. Without a path in the operand, `/usr/lib/locale/<имя>` is used. libc searches for records first in the directories `LOCPATH`, then in `/usr/lib/locale`. For C and POSIX, built-in expressions are used. Compiled data is read via POSIX files, including via 9P. [Compiler](../programs/src/bin/localedef.rs) · [Record format](src/locale_data.rs) · [Guest check](../tests/localedef.py)

`localedef -u CP1251 -f symbols.charmap -i responses /tmp/example` compiles the locale in CP1251. With `-u`, a charmap can use Unicode positions such as `<U0414>` as encoding values alongside byte escapes. Ranges starting at a Unicode position advance by code point before conversion. A charmap can omit its codeset when `-u` supplies it. The compiler rejects conflicting codeset names and characters that the selected encoding cannot represent.

`localedef -c` installs the compiled categories after recoverable warnings and returns status 1. It omits missing charmap symbols from `LC_CTYPE` class lists and case pairs, and keeps the first eight `LC_COLLATE` levels when the source declares more. Without `-c`, these warnings return status 4 and leave installed categories in place. Fatal input errors prevent installation in both modes.

In `LC_COLLATE`, a missing charmap symbol also produces a warning. The compiler omits unavailable elements and any ranges with a missing endpoint. It removes missing references from a weight sequence and uses the element's default weight when no references remain.

`localedef` reports each successfully installed category on its own line on standard output and writes diagnostics to standard error. Redirect standard output to `/dev/null` to suppress the category list.

A new locale directory becomes visible after all its files have been written. When updating an existing directory, `localedef` checks the destinations and stages every replacement before publishing the first one. Each category is replaced by a separate rename, so readers can observe categories from different versions while a multi-category update is being published.

Installation by name requires a writable `/usr/lib/locale`. `localedef` creates public locale directories with mode `0755` and new category files with mode `0644`. Installations using an explicit path honor the process umask. Updates preserve the modes of existing files and directories.

`localedef` can read continued source lines longer than 32 KiB from files or standard input. Input buffering is limited by the guest process's available memory. Status 2 indicates an unsupported codeset or a detected implementation limit, such as a character class that exceeds the compiled record size. Invalid source, invalid invocation and ordinary I/O errors return status 4.

Quoted locale fields, collating elements and quoted weight sequences accept numeric byte escapes in the selected codeset. With the default escape character, write a byte as `\143`, `\x63` or `\d99`. Write a multibyte character as consecutive escapes, such as `\xe2\x80\xaf` for U+202F in UTF-8. When a charmap file is supplied, these escapes must decode to characters listed there.

An `LC_CTYPE` class range such as `<U017E>;...;<U0181>` includes every valid character between its endpoints in encoded order. Both endpoints must have the same encoded width. UTF-8 ranges follow Unicode scalar order, and single-byte ranges skip unmapped byte values.

Symbolic names can contain escaped punctuation. For example, a charmap with `<escape_char> /` can declare `<end/>name>`, and a locale source using the default backslash can refer to it as `<end\>name>`. Both spellings refer to the name `end>name`.

With a built-in codeset, locale sources can use POSIX portable names such as `<period>`, `<full-stop>` and `<A>` as well as Unicode names such as `<U002E>`.

The guest shell image includes the US-ASCII charmap at `/usr/share/i18n/charmaps/US-ASCII`. Use `localedef -f US-ASCII -i numbers /tmp/example` to compile a locale against that charmap. For a bare filename, `-f` and `-i` look in the current directory, then in each `I18NPATH` directory and finally in the system `/usr/share/i18n/charmaps` or `/usr/share/i18n/locales` directory. Within an `I18NPATH` directory the `charmaps/` or `locales/` subdirectory is checked first. If no file matches `-f` and the argument names a built-in codeset, `localedef` uses its built-in mapping.

`locale -m` lists built-in codeset names and paths to character maps installed under `/usr/share/i18n/charmaps`. Both forms can be passed to `localedef -f`.

When `localedef -f` installs an `LC_CTYPE` record, it saves the charmap operand for `locale charmap` and `locale -k charmap`. A new locale compiled with `-f` also gets an `LC_CTYPE` record with built-in character rules if the source only specifies other categories. Updates that supply neither `LC_CTYPE` nor a width table preserve the installed character rules. Older records and records without a saved operand report the codeset. `nl_langinfo(CODESET)` always reports the codeset used to decode text.

A charmap without `<code_set_name>` uses the target encoding selected by `localedef -u`, or UTF-8 by default. To declare multibyte values in a UTF-8 charmap without `-u`, set `<mb_cur_max>` to the required byte width.

The shell image includes the `en_US` and `de_DE` locale sources. Compile and select either profile, for example with `localedef -f UTF-8 -i de_DE /tmp/de_DE.UTF-8` followed by `LOCPATH=/tmp LC_ALL=de_DE.UTF-8 locale -k decimal_point currency_symbol d_fmt`. These profiles supply regional formatting and response patterns. They inherit character classification from `C.UTF-8` and ICU4X root collation from `C.UTF-8@unicode`.

`_POSIX2_LOCALEDEF` in `<unistd.h>`, `sysconf(_SC_2_LOCALEDEF)` and `getconf POSIX2_LOCALEDEF` report the value `202405` for locale creation.

The name in a `copy` statement and names of custom `LC_CTYPE` classes can be written with or without double quotes. For example, `charclass Vowel;"Separator"` declares two classes, and `"Vowel" a;e;i;o;u` assigns members to the first one.

`copy "ru_RU.UTF-8"` can import a built-in `LC_TIME`, `LC_NUMERIC`, `LC_MONETARY`, or `LC_MESSAGES` category. The compiler checks that the category's text can be represented in the selected output codeset.

Copying a built-in `LC_CTYPE` uses the selected output codeset's built-in classes, case conversions and Unicode column widths. An explicit `WIDTH` section in a target charmap can override those widths.

Copying a built-in `LC_COLLATE` preserves its comparison algorithm. The Russian profile uses ICU. With `localedef -f CP1251`, for example, the copied profile decodes CP1251 input before comparing strings or producing sort keys. Byte-order profiles such as `C.UTF-8` compare raw bytes in any target codeset.

For `LC_NUMERIC`, the source requires `decimal_point`. If omitted, `thousands_sep` is empty and `grouping` specifies no digit grouping. For example, `grouping 3;2` outputs `12.34.56.789` with separator `.`. The last value `-1` stops grouping. Install the section with the command `localedef -i numbers /tmp/example` and select it via `LOCPATH=/tmp LC_NUMERIC=example`. The decimal point currently occupies one ASCII byte. The group separator may occupy several bytes but denotes one character. Installing a separate category preserves the files of other categories in the same directory.

`LC_MONETARY` sets the currency symbol and code, separate monetary separators, grouping, precision, signs, and their placement. Install the section with the command `localedef -i money /tmp/example`, then select it via `LOCPATH=/tmp LC_MONETARY=example`. `locale -k LC_MONETARY`, `localeconv`, `strfmon`, and `strfmon_l` use this record. Different rules can be set for the national and international formats. `LC_NUMERIC` independently controls the formatting of ordinary numbers.

`LC_TIME` sets date and time templates, day and month names, and AM and PM designations. Install the section with the command `localedef -i calendar /tmp/example`, then run `LOCPATH=/tmp LC_TIME=example date '+%c'`. The same data is used by `strftime`, `wcsftime`, `strptime`, and `nl_langinfo`. C values are used for missing fields. If the individual forms `alt_mon` and `ab_alt_mon` are missing, the names from `mon` and `abmon` are used. The key `alt_digits` specifies up to 100 designations for integer values starting from zero. The modifier `%O` uses these designations, and `nl_langinfo(ALT_DIGITS)` returns the full list. The keys `era`, `era_d_fmt`, `era_t_fmt`, and `era_d_t_fmt` set calendar eras and formats for the modifier `%E`. The era is selected by the full date, so a transition may fall in the middle of a year. `nl_langinfo` provides descriptions and templates for eras. The compiler stores calendar strings in Unicode and verifies that they can be represented in the built-in encoding selected via `-f`. The byte calendar APIs, `date` and `locale`, use this encoding, and `wcsftime` returns wide characters.

In `<locale.h>`, `setlocale`, `localeconv`, `newlocale`, `duplocale`, `freelocale`, `uselocale`, and `getlocalename_l` are available. The built-in names `"C"` and `"POSIX"` denote a single locale with the canonical name `"C"`. An empty name selects the locale by `LC_ALL`, the category variable, and `LANG` in that order. An unsupported selected name results in an error. In the C locale, `localeconv` reports the point and empty grouping. In `ru_RU.UTF-8`, the category `LC_NUMERIC` sets the comma and non-breaking space between groups of three digits. The decimal separator is used in `printf`, `scanf`, and `strtod` and their wide variants. The flag `'` in `printf` enables grouping. `strftime_l` accepts a handle to an explicit locale. [C header](include/locale.h) · [POSIX locale.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/locale.h.html)

`getlocalename_l(category, LC_GLOBAL_LOCALE)` returns a snapshot in the calling thread. It remains valid until that thread queries the global locale again or exits. [POSIX](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getlocalename_l.html)

`uselocale(locale)` changes the calling thread's selection and returns its previous handle. `uselocale(NULL)` queries the current selection. A new pthread starts with `LC_GLOBAL_LOCALE`. A child process after `fork()` receives the selection of the calling thread. [Guest check](tests/pthread-keys.c)

`setlocale(LC_CTYPE, "C.UTF-8")` enables UTF-8 for multibyte conversions. The selection is also available in explicit `locale_t` objects. In a mixed locale, the string returned by `setlocale(LC_ALL, NULL)` contains the selection of each category and can be passed back to `setlocale()`. For the remaining categories, the built-in `C.UTF-8` uses C locale data.

`LC_CTYPE=C.ASCII` enables strict seven-bit encoding. `nl_langinfo(CODESET)` returns `ASCII`. Byte `0x80` and wide characters outside ASCII yield `EILSEQ` when converted via `mbrtowc` and `wcrtomb`. Width records with `<code_set_name> US-ASCII` use the same rules.

The category `LC_CTYPE` also accepts `ru_RU.CP1251`, `ru_RU.KOI8-R`, `ru_RU.CP866`, and `ru_RU.ISO-8859-5`. These names select single-byte conversion, character classes, and case. For example, in `ru_RU.CP1251` byte `0xA8` is converted to `Ё`, and `tolower` returns `0xB8` for `ё`. Use `LC_CTYPE=ru_RU.CP1251` in the environment or `newlocale(LC_CTYPE_MASK, "ru_RU.CP1251", NULL)`. `LC_NUMERIC` also accepts these four names and uses a comma and a no-break space encoded in the selected code page. `LC_COLLATE` accepts the same names and applies Russian ordering after decoding input in the selected code page. `LC_TIME` accepts the same names and uses the selected code page for narrow date and time strings. `LC_MONETARY` uses `руб.` as the local currency symbol and keeps `RUB` for the international format. `LC_MESSAGES` recognizes Russian affirmative and negative responses. All six categories can be selected together with `LC_ALL`. [Encodings](src/encoding.rs) · [Guest check](tests/uchar.c)

`nl_langinfo(CODESET)` takes the encoding from the calling thread's `LC_CTYPE`. `nl_langinfo_l()` uses the passed object. The result for C is `ISO-8859-1`, for `C.UTF-8` it is `UTF-8`. `RADIXCHAR` returns the point, `D_T_FMT` returns the date and time format. Unknown selectors and missing optional data yield an empty string. [C header](include/langinfo.h) · [POSIX nl_langinfo](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nl_langinfo.html)

Classes compiled by `localedef` from section `LC_CTYPE` are used in `isalpha`, `iswalpha`, and the other standard classifiers, including the variants with an explicit locale. Byte functions first convert the byte to a character of the selected encoding. `iswctype` uses the same data. The rules `toupper` and `tolower` from the compiled record are also applied in wide case conversions and in `strcasecmp` and `wcscasecmp`. Old class records without case tables use the built-in rules of their encoding. Named classes from `charclass` are available in `wctype` and `wctype_l`. `iswctype` checks Unicode scalars, while `regcomp` uses the selected `LC_CTYPE` to match character classes. [Record format](src/locale_data/classes.rs)

`wcwidth` and `wcswidth` use the column table of the current `LC_CTYPE`. A record compiled from `WIDTH` or `WIDTH_DEFAULT` can be selected via `LOCPATH=/tmp LC_CTYPE=example` or by passing its name to `newlocale`. The null character occupies zero columns, and control and other non-printable characters yield `-1`. [Record format](src/locale_data/width.rs) · [Guest check](../tests/localedef.py)

`iconv_open("UTF-8", "ISO-8859-1")` opens a conversion from the POSIX locale encoding to UTF-8. All combinations of UTF-8, UTF-16LE, UTF-16BE, ISO-8859-1, ASCII, Windows-1251, KOI8-R, CP866, ISO-8859-5, Windows-1252, and ISO-8859-15 are supported. Byte `0x98` in Windows-1251 is undefined and yields `EILSEQ` during ordinary conversion. For UTF-16, the byte order is set by the encoding name, and U+FEFF is passed as an ordinary character. With `E2BIG` or `EINVAL`, the function preserves the input cursor at the first unprocessed character. The application can supply the next output buffer or complete an incomplete input sequence. A call with a null input pointer resets the converter without output. The null character is converted as an ordinary character.

If the output encoding does not contain a character, `?` is output by default. The suffix `//TRANSLIT` replaces common Latin letters and signs with an approximate ASCII representation, for example `€` with `EUR`. The suffixes `//NON_IDENTICAL_DISCARD` and `//IGNORE` skip unrepresentable characters, and `//IGNORE` also skips invalid bytes before the next valid character. A successful call returns the number of input characters without an exact representation. The handle is freed by a call to `iconv_close()`. [C header](include/iconv.h) · [Implementation](src/ffi/iconv.rs) · [POSIX iconv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/iconv.html)

The guest command `iconv -f ./source.map -t ./target.map input` translates byte sequences by matching symbolic character names in the two CHARMAP sections. For aliases with different target encodings, the first matching symbolic name in byte order determines the output. Invalid and unrepresentable characters produce the target map's `<question-mark>` sequence if it is defined. The `-c` option omits those characters, and `-s` suppresses their diagnostics. Conversion still exits with status 1 when it encounters any such character. The command bounds both the file size and the expanded symbol table of each input map to 256 KiB. [Guest regression test](../tests/iconv.py) · [POSIX iconv utility](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/iconv.html)

`<ctype.h>` provides character classes and case conversion in the C locale. `isspace` includes vertical tab, and `isblank` recognizes space and horizontal tab. The classification functions accept `unsigned char` or `EOF`. The `*_l` variants accept an explicit locale. These same handles can be passed to `strcoll_l`, `strxfrm_l`, `strcasecmp_l`, `strncasecmp_l`, and `strerror_l`. [C header](include/ctype.h) · [POSIX ctype.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/ctype.h.html)

`<wctype.h>` provides wide classes `isw*`, conversions `towlower` and `towupper`, and their variants with an explicit locale. `wctype("alpha")` and `wctrans("toupper")` return handles for `iswctype` and `towctrans`. An unknown name yields a null handle. In the C locale, the wide functions apply ASCII rules. In `C.UTF-8`, `LC_CTYPE` uses Unicode character classes and simple case conversions 17.0.0. `iswdigit` and `iswxdigit` preserve the ASCII set, and `WEOF` is preserved during case conversion. [C header](include/wctype.h) · [POSIX wctype.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/wctype.h.html)

Tables are included in libc. To reproduce, unpack the UCD archive 17.0.0 and run `python3 scripts/generate-unicode-ctype.py /путь/к/ucd > os/user/src/encoding/case/unicode17.rs` from the project root. [Unicode archive 17.0.0](https://www.unicode.org/Public/17.0.0/ucd/UCD.zip) · [Unicode table generator](../../scripts/generate-unicode-ctype.py) · [Unicode data license](src/encoding/case/UNICODE-LICENSE.txt)

`<wchar.h>` provides conversions between bytes and `wchar_t`, including `mbrtowc`, `wcrtomb`, and string variants with a resumable position. The C locale maps 256 byte values to wide codes of the same name. In `C.UTF-8`, these functions use one to four bytes per character. `MB_CUR_MAX` reflects the selected locale. An incomplete input character is stored in a four-byte `mbstate_t`. Byte combinations outside UTF-8 yield `EILSEQ`. [C header](include/wchar.h) · [POSIX Character Encoding](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap06.html#tag_06_02)

Via `<uchar.h>`, the functions `mbrtoc16` and `mbrtoc32` convert bytes of the selected locale into UTF-16 and UTF-32 code units. In `C.UTF-8`, the next call to `mbrtoc16` emits the stored low surrogate with result `(size_t)-3`. In the reverse direction, `c16rtomb` stores the high surrogate in `mbstate_t` and returns 0. A complete pair yields four bytes in `C.UTF-8` and error `EILSEQ` in C. [Guest test](tests/uchar.c)

For wide strings, copying and concatenation, comparison and search, `wcstok` with a continuation pointer, `wcsdup`, and `wmem*` operations are available. Buffer sizes and limits are specified in `wchar_t` elements. In the C locale, `wcscoll` compares wide code values, and `wcwidth` returns one column for a printable character. In `C.UTF-8`, `wcwidth` accounts for combining and full-width characters, and `wcswidth` sums the width of individual code points. The guest `strings-probe` checks operations including at a guard page boundary. [POSIX.1-2024 wchar.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/wchar.h.html)

`fwide` determines the orientation of the stream. For an ordinary new stream, it is set by the first byte or wide I/O or by an explicit call to `fwide`. A wide stream remembers the encoding `LC_CTYPE` at the moment of orientation. A successful `freopen` resets the orientation, and `open_memstream` immediately creates a byte stream. `fgetwc`, `fgetws`, `fputwc`, `fputws`, and `ungetwc` use shared buffering and the byte position `FILE`. In UTF-8, `ungetwc` returns all bytes of a character as one operation, and an incomplete input character at end of file yields `EILSEQ`. `fwprintf` outputs wide characters in the stream encoding, and `fwscanf` reads wide characters through the same decoder. [Implementation](src/ffi/stdio/wide.rs) · [Guest test](tests/uchar.c)

`open_wmemstream` opens a wide write stream into a growing array `wchar_t`. Position and size are measured in elements. `fflush` and `fclose` publish the array address and the lesser of the length and position, and a terminating null element is stored at the end of the data. Seeking past the end does not extend the buffer until the next write, which fills the gap with zeros. `SEEK_END` counts from the full length, and after a successful `fclose` the caller frees the array via `free`. [Implementation](src/ffi/stdio/memstream.rs) · [POSIX open_wmemstream](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open_memstream.html)

`wprintf`, `fwprintf`, `swprintf` and their variants with `va_list` use a common format parser with byte `printf`. The wide family measures field width, string precision, capacity and the result in `wchar_t`. In `C.UTF-8`, the wide `%s` decodes a multibyte argument, while the byte `%lc` and `%ls` encode wide arguments into UTF-8. The precision of the byte `%ls` limits the number of bytes and keeps multibyte characters intact. Argument conversion uses the current `LC_CTYPE`, and writing to a wide stream uses that stream's encoding. Invalid input sequences yield `EILSEQ`. If `swprintf` cannot hold the result together with the terminating null, it returns a negative value and sets `EOVERFLOW`. [Implementation](src/printf.rs) · [Guest test](tests/uchar.c) · [POSIX fwprintf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fwprintf.html)

In `C.UTF-8`, the byte `scanf` and `sscanf` decode `%lc`, `%ls` and `%l[…]` into `wchar_t`. The width of these fields counts characters, and the byte `%n` reports the number of bytes read. The wide family `wscanf` encodes the results of `%c`, `%s` and `%[…]` without `l` in the current `LC_CTYPE` and counts the source wide characters in `%n`. The `m` modifier allocates memory for the conversion result. With `EAGAIN`, the byte stream preserves an incomplete character prefix for the next read. [Implementation](src/scanf.rs) · [Guest test](tests/uchar.c) · [POSIX fscanf](https://man7.org/linux/man-pages/man3/fscanf.3p.html) · [POSIX fwscanf](https://man7.org/linux/man-pages/man3/fwscanf.3p.html)

<a id="переводы-gettext"></a>

### gettext translations

`<libintl.h>` provides `gettext()`, `ngettext()`, variants with domain and category, as well as `_l` forms for a locale passed explicitly. For example, `bindtextdomain("app", "/usr/share/locale")` and `setlocale(LC_MESSAGES, "fr")` allow reading `/usr/share/locale/fr/LC_MESSAGES/app.mo` through `dgettext("app", "hello")`.

The guest libc reads GNU MO revision 0 in both byte orders. For plurals it computes the `Plural-Forms` rule from the catalog header. `bind_textdomain_codeset()` selects the encoding of the emitted translations through the existing converter. When a message is unavailable, the functions return the original string and preserve `errno`. Translation catalog names are selected through `LC_MESSAGES`. [MO parsing](src/message_catalog/mo.rs) · [libc adapter](src/ffi/gettext.rs) · [Guest check](../tests/libintl.py)

<a id="сортировка-текста"></a>

## Text sorting

In a guest C program, call `setlocale(LC_COLLATE, "ru_RU.UTF-8")`. After that, `strcoll("ёж", "ж")` returns a negative number. `strxfrm` produces keys for `strcmp` with the same order, and `wcscoll` and `wcsxfrm` use a 32-bit `wchar_t`. The `_l` variants accept a descriptor from `newlocale`. In C/POSIX, comparison by bytes or by `wchar_t` values is preserved.

`localedef -i order.src -f UTF-8 /tmp/example` compiles `LC_COLLATE` for `sort`, `strcoll`, `strxfrm`, `wcscoll` and `wcsxfrm`. Select a record via `LOCPATH=/tmp LC_COLLATE=example` or pass a name in `newlocale`. Strings inside `order_start` and `order_end` define the relative order of characters. A weight can be specified by a character reference or `collating-symbol`. For each level, `forward`, `backward` and `position` are supported. `IGNORE` excludes a character at the given level, and the weight `...` in the string `UNDEFINED` orders the remaining characters by their encoded value. The format supports up to eight levels.

The `collating-element <ch> from "<c><h>"` declaration defines a composite element that can be assigned a weight in the table. When several elements match, the longest is chosen. The reverse level preserves element boundaries. Old records with single characters are read in the previous format. Records with composite elements additionally contain a sequence index.

A weight can be written as a quoted sequence. The `<U00DF> "<s><s>"` rule maps the character ß to two weights `s`. The reverse level preserves the order of weights within an element. With `position`, the sequence is compared as a group, so one composite weight and two separate weights can produce different keys.

If `LC_COLLATE` omits characters from the selected charmap and has no `UNDEFINED` rule, `localedef` warns. Pass `-c` to install the result with those characters at the end of the collation order. By default, `UNDEFINED` assigns distinct weights in encoding order at the first level for a single-level table. For a table with multiple levels, those characters share a primary weight and receive distinct secondary weights.

The `...` string inserts characters between adjacent boundaries in their encoding order. At the start and end of the table, the boundaries are NUL and the maximum encoded value. The default weights distinguish each character in the range. At any level, you can specify a common weight, `IGNORE` or `...` for an individual order. Weights can reference characters defined by a range. The range is stored as an interval, so even a wide UTF-8 range occupies a single record.

In the C API, `fnmatch` and `glob` use the established `LC_COLLATE` for the bracket expressions `[[.ch.]]` and `[[=a=]]`. The first matches a declared composite element, the second includes elements with the same primary weight. For example, if `a` and `ä` share a primary weight, `[[=a=]]` accepts both. `glob` sorts the found paths by the selected locale. [Record format](src/locale_data/collation.rs) · [Pattern matching and checks](src/pattern/collating.rs)

The installed locale `LC_COLLATE` is also used by `regcomp()` and the guest `grep` in BRE and ERE modes. For example, `grep -x '[[.ch.]]' words` selects the string `ch` if this sequence is declared as a collating element. `regexec()` returns byte offsets, including the boundaries of groups spanning a composite element. In the UTF-8 locale, the dot, literal, and bracket expression consume a whole character, so `^ä{2}$` matches the string `ää`. Classes like `[[:alpha:]]` use `LC_CTYPE`. In BRE and ERE, the flag `REG_ICASE` and the option `grep -i` apply character-by-character case matching from `LC_CTYPE`, including in brackets and backreferences.

The following `order.src` places `b` before `a`, then orders the remaining characters by encoding.

```text
LC_COLLATE
order_start
<b>
<a>
UNDEFINED ...
order_end
END LC_COLLATE
```

From Rust, use `dcpu32_collation::Russian`. The module uses the application allocator and includes the shared ICU4X tables and tables for the Russian language. The guest C archive links this module into the ABI adapter, and `sort` obtains the locale from the process environment. [Comparison module](../collation/src/lib.rs) · [libc adapter](examples/libc/collation.rs) · [Guest check](tests/collation.c) · [Unicode data license](../collation/UNICODE-LICENSE.txt)

The shell image generates and installs `/usr/share/i18n/primary-equivalences.bin` for the base and Russian ICU4X profiles. In these profiles `[[=a=]]` matches `a`, `A`, and `ä` in shell patterns, `grep`, and the corresponding libc matchers. The table covers single non-NUL Unicode scalars. Compiled `localedef` records can define multi-character collating elements. If the system file is missing or invalid, the built-in profiles use identity equivalence.

The host command `cargo run --manifest-path os/Cargo.toml --locked --release -p dcpu32-collation --example primary-equivalences > primary-equivalences.bin` regenerates the data from the pinned ICU4X release. The generator compares both profiles before writing the shared file. The file begins with `DCPU32-EQUIV\x01` and contains sorted six-byte rows. Each row has a scalar and the smallest non-NUL scalar with the same primary weight, both unsigned 24-bit little-endian values. A scalar omitted from the table is its own representative. [Host generator](../collation/examples/primary-equivalences.rs)

<a id="форматирование-календарного-времени"></a>

## Calendar time formatting

`ru_RU.UTF-8` provides Russian names of days and months, the date format `%d.%m.%Y` and 24-hour time. `%B` outputs the form for a date ("января"), and `%OB` — the standalone form ("январь"). The same data is available through `nl_langinfo` and is used when parsing dates in `strptime` and `getdate`. The profile defines calendar and numeric data and uses UTF‑8 encoding. Monetary data is defined separately through `LC_MONETARY`. [LC_TIME table](src/calendar/locale.rs) · [Unicode CLDR 48](https://github.com/unicode-org/cldr/blob/release-48/common/main/ru.xml)

The C function `strftime()` uses the selected category `LC_TIME` and a common formatter with the utility `date`. It supports calendar fields, ISO weeks, zones and year formats with width. `%z` and `%Z` read the zone offset and abbreviation from `struct tm`, and `%s` computes seconds as `mktime()` in the current zone. On success, the result is terminated with NUL; the returned length does not include this byte. If the entire result together with the NUL does not fit, the function returns 0 with `ERANGE`. For an empty result, it also returns 0, writes a NUL and preserves `errno`. [Implementation](src/calendar/format.rs) · [POSIX strftime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strftime.html)

`wcsftime` from `<wchar.h>` applies the same calendar specifiers to a wide template and preserves its ordinary characters as `wchar_t` values. Capacity and result are measured in elements, and the terminating null element is not included in the result. [POSIX wcsftime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wcsftime.html)

`strptime(input, format, &tm)` parses the beginning of a string in the POSIX locale and returns a pointer to the first unread byte. On mismatch, the function returns `NULL` and preserves `tm`. It recognizes full and abbreviated month and weekday names, supports year width, and computes the missing weekday and day of year if a full date is given. Before `mktime()`, set `tm_isdst = -1` if the string does not contain a zone and automatic selection is needed. `%z` stores the numeric offset in `tm_gmtoff`, `%Z` recognizes abbreviations of the current `TZ`, and `%s` fills the calendar fields in UTC. Week-number specifiers validate the number. To compute a full date, pass the month and day or the ordinal day of the year. [Implementation](src/calendar/parse.rs) · [POSIX strptime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strptime.html)

`getdate(input)` searches for the first matching line in the text file from `DATEMSK`. The file is opened through the ordinary guest file service, including 9P. Names and literals are matched case-insensitively, and extra whitespace is skipped. For incomplete templates, the date and time are computed relative to the guest's current clock. The result is available through a pointer to a static `struct tm`, and on error the function returns `NULL` and sets `getdate_err` to a value from 1 to 8. [POSIX getdate](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getdate.html)

`asctime(&tm)` and `ctime(&seconds)` return a string of the form `Sun Mar 10 03:00:00 2024\n` in a common 26-byte buffer with a terminating NUL. `ctime` first converts the timestamp to local time, and the next successful call to either of these two functions overwrites the string. For `asctime`, normalized calendar fields and years 1000–9999 are supported. The `asctime_r(&tm, buf)` and `ctime_r(&seconds, buf)` variants write the string into a caller-provided buffer of at least 26 bytes and return `buf`. If the result falls outside the supported range, the functions return `NULL` with `EOVERFLOW` and preserve the buffer contents. [POSIX asctime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/asctime.html) · [POSIX ctime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ctime.html)

<a id="получение-календарной-метки"></a>

## Obtaining a calendar timestamp

In C, the functions `time()` and `difftime()` are declared in `<time.h>`. `time(NULL)` returns an integer number of seconds since the Unix epoch according to the guest clock. If the address of `time_t` is passed, the function also stores the returned value there. In Rust, use `dcpu32_user::time::time()`, which returns `Result<i64, u32>`. `difftime(end, start)` first subtracts whole timestamps and then rounds the result to `double`. Therefore, a one-second difference is preserved even for adjacent timestamps that are individually no longer distinguishable in `double`. The board clock stores non-negative time, and previously recorded negative timestamps can be passed to calendar functions and `difftime`. [POSIX time](https://pubs.opengroup.org/onlinepubs/9799919799/functions/time.html) · [POSIX difftime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/difftime.html)

`timespec_get(&ts, TIME_UTC)` writes seconds and nanoseconds according to the same clock as `clock_gettime(CLOCK_REALTIME, &ts)` and returns `TIME_UTC`. For an unsupported clock, it returns 0 and preserves the contents of `ts`. [POSIX timespec_get](https://pubs.opengroup.org/onlinepubs/9799919799/functions/timespec_get.html)

<a id="часы-posix-и-ожидание"></a>

## POSIX clocks and waiting

In Rust, use `dcpu32_user::time`; in C, include `<time.h>`. `clock_gettime` supports `CLOCK_MONOTONIC` (time since the board counter started) and `CLOCK_REALTIME` (time since the Unix epoch). For both, `clock_getres` returns 1 µs. `nanosleep` waits for the specified duration. `clock_nanosleep` accepts a duration or, with `TIMER_ABSTIME`, an instant according to the selected clock. When the deadline has expired, the call returns immediately. Wait requests are rounded up to a whole microsecond.

```rust
use dcpu32_user::time::{nanosleep, Timespec};

nanosleep(Timespec::new(0, 10_000_000), None)?;
```

An intercepted signal terminates the wait with `EINTR` even with `SA_RESTART`. The relative call writes the remainder if a pointer or `Some(&mut remaining)` is passed. The absolute call leaves this argument unchanged. In C, `nanosleep` returns `-1` on error and sets `errno`. `clock_nanosleep` returns the error code directly.

`sleep(seconds)` from `<unistd.h>` waits for a whole number of seconds according to the monotonic clock. When the deadline expires, it returns 0. On an intercepted signal, it returns the remaining time rounded up to a second. The call preserves the established deadline `alarm()`. In Rust, use `dcpu32_user::time::sleep`. [POSIX sleep](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sleep.html)

A process with effective UID 0 can call `clock_settime(CLOCK_REALTIME, …)`. The kernel rounds the new value down to a whole microsecond and applies it to already pending absolute calendar deadlines. The duration of relative waits and `CLOCK_MONOTONIC` are preserved. The change remains in effect until the guest terminates.

The emulator advances the timer from the host time in `--console` mode, in VT510 and in interactive HGC. In these modes, the initial calendar timestamp is taken from the host clock. For a reproducible run, you can set `--rtc-us` in microseconds since the Unix epoch and feed `tick` events. In deterministic mode without an explicit parameter, the initial timestamp is zero. `make -C os check` runs the guest example. [Rust test](src/bin/clock-probe.rs) · [C header](include/time.h)

<a id="таймеры-процесса"></a>

### Process timers

`timer_create()`, `timer_settime()`, `timer_gettime()`, `timer_getoverrun()` and `timer_delete()` are available from C and Rust. Timers use `CLOCK_MONOTONIC` or `CLOCK_REALTIME`. `timer_settime()` accepts an initial deadline and a repeat interval, and a zero initial deadline stops the timer. Absolute timers `CLOCK_REALTIME` react to calendar clock adjustments. A relative deadline is counted according to the monotonic clock.

`SIGEV_NONE` disables the notification. `SIGEV_SIGNAL` delivers `SI_TIMER` with the specified `si_value` to the handler or to a waiting call. The timer record is reserved separately from `sigqueue()`. While a notification is pending delivery, subsequent firings increment the `timer_getoverrun()` counter and preserve the period phase. By default, `SIGALRM` fires with a value equal to the timer ID.

A process can create up to 32 timers; the shared pool holds 64. `fork()` starts a child process without timers, and a successful `exec()` deletes the timers of the previous image. `SIGEV_THREAD` uses one dispatcher per process. It waits in the microkernel for any registered timer and starts detached callback threads with the saved `sigev_notify_attributes` and `sigev_value`. Expirations that accumulate before delivery are combined and counted as overruns. Deleting the last thread-notification timer releases the waiting dispatcher. [Guest callback check](tests/pthread-timer-thread.c) [Guest clock check](src/bin/clock-probe.rs) · [POSIX timer_create](https://pubs.opengroup.org/onlinepubs/9799919799/functions/timer_create.html)

<a id="процессорное-время"></a>

### Processor time

`sysconf(_SC_CPUTIME)`, the macro `_POSIX_CPUTIME` and `getconf _POSIX_CPUTIME` report the `202405` version for process CPU clocks. Execution counters are read-only. `clock_settime` on a valid CPU clock returns `EPERM`, and `clock_nanosleep` returns `ENOTSUP`. [SDK parameters](src/config.rs) · [POSIX clock_nanosleep](https://man7.org/linux/man-pages/man3/clock_nanosleep.3p.html)

`clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &time)` reads the total CPU time of the current process. `clock_getcpuclockid(pid, &id)` returns the clock of the specified process, and PID 0 selects the caller. The clocks have a resolution of one microsecond. The kernel verifies the PID against the slot generation and permits reading for the superuser or for a process whose effective UID matches the real or effective UID of the target. The clock of a terminated process is available until its status is obtained. After the status is obtained, a request by PID returns `ESRCH`, and reading the former clock ID yields `EINVAL`. The C function `clock_getcpuclockid` returns the error number directly. [Guest test](src/bin/clock-probe.rs) · [POSIX clock_getcpuclockid](https://man7.org/linux/man-pages/man3/clock_getcpuclockid.3p.html)

`timer_create` accepts `CLOCK_PROCESS_CPUTIME_ID` and the ID of its own clock from `clock_getcpuclockid`. Relative, absolute and periodic CPU timers are checked after time is charged at execution boundaries. Sleep does not advance their deadline, and kernel and file service work on behalf of the process is accounted for. For an available clock of another process, timer creation returns `ENOTSUP`. [Kernel timers](../kernel/src/scheduler/timers.rs) · [POSIX timer_create](https://man7.org/linux/man-pages/man3/timer_create.3p.html)

In C, include `<sys/times.h>` and call `times(&usage)`, where `usage` has type `struct tms`. In Rust, `dcpu32_user::time::times()` returns a pair of the time since board start and four CPU counters. `sysconf(_SC_CLK_TCK)` reports the frequency of 100 ticks per second. On overflow of the 32-bit signed `clock_t`, the call returns `EOVERFLOW`. [C header](include/sys/times.h) · [POSIX times](https://pubs.opengroup.org/onlinepubs/9799919799/functions/times.html)

`getrusage(RUSAGE_SELF, &usage)` from `<sys/resource.h>` returns the user and system time of the process in microseconds via `ru_utime` and `ru_stime`. `RUSAGE_CHILDREN` includes the child's time after its status is obtained and the time of descendants accounted for by the child. `waitid(..., WNOWAIT)` preserves the status for later retrieval. The call `clock()` from `<time.h>` returns the sum of its own counters with a frequency of `CLOCKS_PER_SEC = 1000000`. On overflow of the signed `clock_t`, it returns `-1` with `EOVERFLOW`. Both interfaces are available in `dcpu32_user::time`. [Guest test](src/bin/clock-probe.rs) · [POSIX getrusage](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getrusage.html) · [POSIX clock](https://pubs.opengroup.org/onlinepubs/9799919799/functions/clock.html)

The kernel measures time at task switch boundaries. A process's system time includes the kernel's handling of its calls and the work of the POSIX service and 9P server while they perform its synchronous request. Sleeping and waiting for input do not consume processor time. After `fork` the child starts with zeroed counters, while `exec` preserves them. The time of a terminated child and the child's already-collected descendant time are charged to the parent when it receives the termination status via `waitpid` or `waitid` without `WNOWAIT`. [Kernel accounting](../kernel/src/scheduler/accounting.rs) · [Guest test](src/bin/clock-probe.rs)

<a id="замена-программы"></a>

## Program replacement

`execve(path, argv, envp)` replaces the current process image and preserves the PID. In Rust the path is given as a byte slice, and the arguments and environment as slices of byte strings. In C each string and the pointer array are terminated by zero. On success the new program receives `StartBlock` with `argv` and `envp` in register A. On error execution continues in the old program with the previous descriptors. [DCPU-32 ABI](../../docs/abi.md) · [Call example](src/bin/exec-probe.rs) · [Entry point example](src/bin/exec-target.rs)

The POSIX service accepts static DCPU32-ELF1 images, including from a 9P volume. Files up to 512 KiB fit in the service's boot buffer. For larger files the service locates the ELF metadata and the loadable file ranges. When it saves staging pages, the service packs those ranges into a temporary image and preserves the original segment bytes and alignment. It uses a temporary private anonymous mapping if the resulting image exceeds the boot buffer. The microkernel validates that mapping and copies the loadable segments into fresh pages. The staged file and the new segments, stack, and page tables must fit in available memory at the same time. If preparation fails, the service drops the staging mapping and the old process can continue. Launching requires execute permission by effective identifiers. For UID 0 at least one execute bit suffices (mask `0111`). The total limit of `ARG_MAX` in 5128 bytes includes the zero-terminated strings and both vectors of 32-bit pointers with terminating null pointers. An empty string occupies five bytes. The IPC format conveys the counters and strings. With `fexecve` a buffer larger than a page is passed via vector IPC. [Guest checks](../tests/exec-search.py)

<a id="поиск-программы-и-запуск-сценария"></a>

### Program lookup and script launch

In C, `execv`, `execvp`, `execl`, `execlp` and `execle` are available. The variants without `envp` take the environment from `environ`, which the [standard startup archive](#запуск-c-программы) initializes before calling `main`. In the lists `execl`, `execlp` and `execle`, terminate the arguments with a `(char *)0` pointer. For `execle`, after it pass a pointer to the environment vector.

The variants `execvp` and `execlp` search for a name without a slash along `PATH`. An empty component denotes the current directory, and if the variable is absent `/bin:/usr/bin` is used. If the found executable has an unknown format, these variants load `/bin/sh` with the file path and arguments after `argv[0]`. For scripts, add `sh` to `/bin` of the root volume. An unsupported or corrupted ELF returns `EINVAL`, and exceeding the image size limit returns `ENOMEM`. The calls `execve` and `posix_spawnp` retain their own loading rules.

```rust
use dcpu32_user::execvp;

execvp(b"check", Some(b"/scripts:/bin"), &[b"check", b"input.txt"], &[])?;
```

In Rust the search path and environment are passed explicitly. On success control passes to the new program. `make -C os check` launches the [guest example](src/bin/exec-search-probe.rs) with both file services. [C header](include/unistd.h) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/exec.html)

<a id="запуск-дочернего-процесса"></a>

### Launching a child process

`system(command)` launches the guest `/bin/sh -c --` with the current C environment and returns the status in `waitpid` format. While waiting, the process ignores `SIGINT` and `SIGQUIT`, and the calling thread blocks `SIGCHLD`. The shell receives the original mask, and for `SIGINT` and `SIGQUIT` it inherits the ignore or uses default handling. After waiting, the library restores the caller's state. `system(NULL)` checks whether the guest shell is available by running the command `exit 0`. [Implementation](src/ffi/command.rs) · [POSIX system](https://man7.org/linux/man-pages/man3/system.3p.html)

With deferred cancellation, `system()` interrupts the wait, sends `SIGKILL` to its shell and collects its status if the signal is delivered successfully. The library restores the thread mask before running the cleanup handlers. The original dispositions of `SIGINT` and `SIGQUIT` are restored by the last of simultaneous `system()` calls. [Guest check](tests/pthread-cancel-system.c)

`dcpu32_user::spawn` and [`<spawn.h>`](include/spawn.h) provide `posix_spawn` and `posix_spawnp`. The library creates a process via `fork`, applies the attributes and file actions, then calls `execve` via the POSIX service. In the 9P profile the service reads the program through the 9P2000.L server.

```rust
use dcpu32_user::{spawn::{posix_spawnp, FileActions}, waitpid, O_CREAT, O_TRUNC, O_WRONLY};

let mut actions = FileActions::new();
actions.add_chdir(b"/tmp")?;
actions.add_open(1, b"output.txt", O_WRONLY | O_CREAT | O_TRUNC, 0o644)?;
let child = posix_spawnp(b"cat", Some(b"/bin"), Some(&actions), None,
                         &[b"cat", b"/input.txt"], &[])?;
let (_, status) = waitpid(child, 0)?;
```

They run before 32 actions in the order added. `add_open` and `add_chdir` copy the names into a buffer of 4096 bytes. `add_close`, `add_dup2` and `add_fchdir` are also available. When adding `add_open` and `add_dup2`, the numbers are checked against the current `OPEN_MAX` from `RLIMIT_NOFILE`. The actions `add_close` and `add_fchdir` accept non-negative numbers and check whether the operation is possible in the child. Closing an already closed number below `OPEN_MAX` is skipped. With `add_dup2(fd, fd)`, `FD_CLOEXEC` is removed. Relative paths after a directory change are resolved from the child's new directory. When searching, `posix_spawnp` uses the caller's `PATH` and by default searches in `/bin:/usr/bin`. In Rust, pass the value explicitly. In C, `environ` sets the startup archive or the program's own entry point. The `envp` argument of the call itself sets the environment of the new image.

Supported are resetting the effective UID/GID, a new group or session, the signal mask and forced reset of individual signals. When a session is selected together with a group, `EINVAL` is returned. `POSIX_SPAWN_SETSCHEDPARAM` changes the priority for the inherited policy. `POSIX_SPAWN_SETSCHEDULER` sets the policy and priority regardless of whether the first flag is present. The microkernel checks the settings before resetting the effective identifiers and performing the file actions. For the new libc, rebuild C programs that use `posix_spawnattr_t`: the structure grew from 16 to 24 bytes. Success returns the PID, and a failure during setup or loading after `fork` terminates the child with status 127. An error before `fork` is returned directly in C and as `Err(errno)` in Rust. [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/posix_spawn.html)

Run `make -C os check`. In the [guest example](src/bin/spawn-probe.rs) the path goes from the [`posix_spawnp`](src/spawn.rs) call through the child actions to loading the same ELF from disk. The test builds images with the regular and the 9P service.

<a id="запуск-файла-по-дескриптору"></a>

### Launching a file by descriptor

`fexecve(fd, argv, envp)` in Rust and C launches the ELF referenced by an open descriptor. The file can be renamed or its name removed after opening. Loading starts from the beginning of the file regardless of the descriptor's current position. The call checks the current execute permission by effective identifiers.

Open the file via `open(path, O_EXEC | O_CLOEXEC)` to use the descriptor for launching without read or write permission. Other open modes are also suitable for execution if the process has execute permission on the file. `O_CLOEXEC` closes this descriptor after a successful launch. Arguments and environment are passed through a single checked IPC buffer. [Guest scenario](src/bin/exec-target.rs) · [C header](include/unistd.h)

<a id="запуск-с-set-id"></a>

### Launching with set-ID

After a successful `execve` or `fexecve`, the `S_ISUID` bit sets the effective UID from the ELF owner, and `S_ISGID` sets the effective GID from the ELF group. The new values become the saved identifiers. The real identifiers and supplementary groups are preserved. This works for `/tmp` and root `ustar`. The `ustar` metadata is set by the creator of the boot volume.

In `/tmp`, set set-ID via `chmod` after writing the ELF and assigning the owner. A successful write of non-zero length, `ftruncate()`, `truncate()` and a change of owner of a regular file clear both bits. Opening with `O_TRUNC` zeroes the length and preserves the mode and owner. With `chmod` an unprivileged owner may set `S_ISGID` only for a file of their effective or supplementary group. Execute permission and the file mode are checked when preparing the image. A preparation error leaves the identifiers unchanged. [Guest scenario](../tests/exec.py) · [POSIX open](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open.html)

<a id="флаги-дескриптора-и-открытого-файла"></a>

## Descriptor and open file flags

`FD_CLOEXEC` closes the descriptor on a successful `execve`. `FD_CLOFORK` excludes the descriptor from the child's table on `fork`. For descriptors remaining after `execve`, the `FD_CLOFORK` flag is preserved. `open`, `pipe2` and `dup3` can set these flags immediately at creation via `O_CLOEXEC` and `O_CLOFORK`.

`fcntl(fd, F_GETFD, 0)` in Rust reads the descriptor flags, and `F_SETFD` changes them. `F_GETFL` returns the access mode and `O_NONBLOCK`, and `F_SETFL` changes `O_NONBLOCK` for all references to this open description. The change is visible after `dup` and between parent and child. In C, for `F_GETFD` and `F_GETFL` the third argument is absent.

`F_DUPFD`, `F_DUPFD_CLOEXEC` and `F_DUPFD_CLOFORK` occupy the first free number not below the given one. `dup` and `dup2` into another number create a descriptor with cleared flags, while `dup2(fd, fd)` preserves them. Range locking commands are not yet available. [Table implementation](src/descriptors.rs) · [C declarations](include/fcntl.h)

<a id="каналы-между-процессами"></a>

## Pipes between processes

In Rust `dcpu32_user::pipe()` returns a pair of `(read_fd, write_fd)` descriptors. In C `pipe(fds)` fills the array in the same order. The ends are inherited via `fork`, redirected via `dup2` and closed via `close` or when the process terminates. Close unused copies in both processes so that the reader sees EOF after the last portion of data. [stdout redirection example](src/bin/pipe-probe.rs)

A pipe transfers bytes in write order. By default, reading an empty pipe waits for data or the closing of the last writer, and writing waits for space. `pipe2(O_NONBLOCK)` enables non-blocking mode on both ends. When the pipe is empty with an open writer, a read returns `EAGAIN`. A write of up to 512 bytes inclusive is either placed entirely or returns `EAGAIN`. A larger write may accept part of the data. After the last writer closes, reading the emptied pipe returns EOF, including in non-blocking mode.

The current profile allocates 4096 bytes per pipe and supports up to 16 pipes. A write of non-zero length to a pipe with no readers sends `SIGPIPE` to the writer. By default the process terminates. When ignoring, blocking, or returning normally from a handler, the write returns `EPIPE`. Named pipes are created via `mkfifo` or `mkfifoat` on tmpfs and on exFAT via 9P. The queue contents live in the POSIX service's memory. On the console, `O_NONBLOCK` allows polling input while preserving an unfinished line. For regular files the flag is stored in the open description, and reading via PIO is performed synchronously.

<a id="сборка-c-библиотеки"></a>

## Building the C library

From the repository root, run

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
cargo build --manifest-path os/Cargo.toml --locked --release \
    --target dcpu32-unknown-none-elf --target-dir target/os \
    -p dcpu32-user --example dcpu32c
```

The C headers are in `os/user/include`. The archive `target/os/dcpu32-unknown-none-elf/release/examples/libdcpu32c.a` contains `open`, `read`, `write`, `pread`, `pwrite`, `lseek`, `stat`, `fstat`, `ftruncate`, `unlink`, `link`, `rename`, `posix_getdents`, `chdir`, `fchdir`, `getcwd`, `getpid`, `fork`, the `exec` family, `wait`, `waitpid`, `_exit`, `dup`, `dup2`, `dup3`, `fcntl`, `close`, `pipe`, `pipe2`, `tcgetattr`, `tcsetattr` and the `errno` macro. The native procedure obtains the address of the cell from the TP register without accessing the kernel. `dcpu32-ld` from the sysroot links the program with this archive. [Thread block and initial stack](../../docs/abi.md#6-начало-исполнения)

`pread(fd, buf, count, offset)` and `pwrite(fd, buf, count, offset)` use an explicit signed offset `off_t` in bytes. The position of the open description is preserved, including for descriptor copies after `dup` and `fork`. For `pwrite` the passed offset is chosen even when `O_APPEND` is set. Pipes and the console return `ESPIPE` on positional input/output. The service transfers the entire buffer in a single IPC request, processing it in blocks of 4096 bytes. A short result is possible, for example, at the end of the file when reading or when reaching its size limit during writing. [Rust client](src/client.rs) · [C interface](include/unistd.h) · [Guest check](src/bin/uio-probe.rs)

For deferred work with a regular file, Rust code can obtain `file_io::FileIoPin::from_fd(fd)`. The reference belongs to the POSIX service and continues to point to the original open description after `close(fd)` and reuse of the number. The methods `read_at`, `write_at` and `sync` use the regular file path, including a mounted 9P server. Writing takes `O_APPEND` into account; reading does not change the shared file pointer. Eight references are available per process. The reference is released when the object is destroyed, on `exec`, or when the process exits. A child process after `fork` receives its own reference table. [Rust API](src/file_io.rs) · [Guest check](src/bin/file-probe.rs)

The guest Rust module `aio` performs read, write and sync requests for regular files in the application's background thread. Call its functions from the application's regular thread. Pass a free non-zero key to `submit`, wait for the result via `wait` or check it via `status`, then collect the result via `take`. Until the request completes, the application keeps the buffer allocated. The read buffer is accessible only to the worker thread, and the contents of the write buffer remain unchanged. The queue holds eight requests, counting completed ones whose results have not yet been collected. `cancel` cancels a request before I/O begins. The `wait` timeout is measured by the monotonic clock. [Queue and worker thread](src/aio.rs) · [Guest check](src/bin/file-probe.rs)

In `write(fd, buf, count)` a non-zero size requires a readable buffer for the entire call. With `count == 0` a null pointer is allowed. The library copies the bytes into IPC registers. The server receives only the contents. On error `write` returns `-1` and sets `errno`. A client access to an arbitrary inaccessible page results in a user exception.

In C the header `<aio.h>` provides `aio_read`, `aio_write`, `aio_fsync`, `aio_suspend`, `aio_error`, `aio_return`, `aio_cancel` and `lio_listio` for regular files. Fill in `aiocb` with priority `0` and notification `SIGEV_NONE` or `SIGEV_SIGNAL`. After completion, obtain the operation error via `aio_error`, then collect the result once via `aio_return`. The error of the operation itself is returned directly from `aio_error`. `aio_cancel` cancels not-yet-started requests by address `aiocb` or by descriptor as a whole. Requests continue to refer to their open file description after the descriptor number is reused. [Header](include/aio.h) · [C example](tests/aio.c)

`sysconf(_SC_ASYNCHRONOUS_IO)` returns `202405`. The queue and list limits are available via `_SC_AIO_MAX` and `_SC_AIO_LISTIO_MAX`. `_SC_AIO_PRIO_DELTA_MAX` equals zero. `pathconf` and `fpathconf` with `_PC_ASYNC_IO` return `1` for regular files that support AIO. For pipes and devices, C returns `-1` while preserving `errno`.

`aio_suspend` checks for pending cancellation and uses cancellable waiting in the microkernel. When a waiting thread is cancelled, the I/O operations continue, and their results remain available via `aio_error` and `aio_return`. The application keeps the buffers until the operations complete. [Guest check](tests/pthread-cancel-aio.c)

`lio_listio` accepts up to eight elements. `LIO_WAIT` waits for all operations in the accepted list, `LIO_NOWAIT` returns control after enqueueing. The error of an individual operation is available via `aio_error`, and the remaining requests continue. If there are not enough free slots for the list, the function returns `EAGAIN` before enqueueing the requests. [C batch test](tests/aio.c)

`lio_listio(LIO_WAIT)` checks for deferred cancellation before queuing the list. When a waiting thread is cancelled, operations already accepted continue, and the list's internal slot is released after they complete. The application keeps control blocks and buffers until each request completes. [Repeated packet cancellation check](tests/pthread-cancel-aio.c)

`SIGEV_SIGNAL` delivers the specified signal with code `SI_ASYNCIO` and value `sigev_value` after publishing the result, including when the request is cancelled. `SIGEV_THREAD` calls the function with the same value on a separate detached thread. Thread attributes are copied when the request is accepted. If the application provides a stack, it must remain available exclusively to that thread until it exits. In the notification thread, all blockable signals are blocked.

For `LIO_NOWAIT`, an additional signal or a whole-list function can be specified. The notification arrives after all of its operations complete. A slot in the signal queue or a thread is reserved upon acceptance. If the resource is exhausted, the call returns `EAGAIN`. [Delivery test](tests/aio.c)

[C ABI check](tests/check-c-abi.sh) compiles the header declarations for ILP32. Then a DCPU-32 assembly program calls symbols from the archive and checks the child process exit with code 71, status 127 on failure `posix_spawn`, `ENOENT` when calling `execve` for a missing file, exchange via `pipe`, descriptor reassignment, and output via the remaining console reference.

The same check runs each C program `tests/pthread-*.c` in the normal and 9P profiles. These tests require Clang from the LLVM 23.1.6 toolchain (the path can be set via `CLANG`). Clang typically produces intermediate LLVM IR with the ILP32 data model for ARM. Programs that pass `datum` or `union sigval` by value use the `wasm32` frontend, which produces `byval` arguments according to the DCPU-32 convention. In both cases, `llc` with the DCPU-32 backend generates guest object code.

The guest `<stdatomic.h>` provides C17 atomic types and operations. For Clang, a guest headers directory is sufficient. Operations on objects of size 1, 2, and 4 bytes are performed without locks. For 64-bit objects, `atomic_is_lock_free` returns false; the backend does not yet support 64-bit `atomic_fetch_add`. Functions for `atomic_flag` and memory barriers are also available at that address. The guest test checks a byte flag, a 16-bit compare-exchange, and a shared 32-bit counter between pthreads. [C example](tests/atomic.c) · [C ABI implementation](src/ffi/atomic.rs)

<a id="запуск-c-программы"></a>

### Running a C program

Define `int main(int argc, char *argv[])` or `int main(void)`. The startup archive exports `_start`, passes arguments from the boot block, and sets `environ` before calling `main`. For a task started directly from the OS image, `argc` is zero, and both vectors contain a single null pointer. On return from `main`, the startup archive passes its result to `exit`. [Startup block ABI](../../docs/abi.md#6-начало-исполнения)

```sh
make -C os c-runtime
runtime=target/os/dcpu32-unknown-none-elf/release/examples
dcpu32-ld --gc-sections -o app.elf main.o \
    "$runtime/libdcpu32crt.rlib" "$runtime/libdcpu32c.a"
```

The build uses the guest rustc described in the [tools guide](../../tools/rustc-dcpu32/README.md). Specify the path to `dcpu32-ld` from its sysroot and pass the `main.o` object in DCPU-32 format. For an entry point defined by the program itself, the `libdcpu32c.a` archive is sufficient. Headers are checked in ILP32 mode. A native Clang frontend for generating DCPU-32 from C remains a separate task.

```c
#include <stdlib.h>

int main(int argc, char *argv[]) {
    return argc > 0 && argv[0] && getenv("PATH") ? EXIT_SUCCESS : EXIT_FAILURE;
}
```

`getenv` returns a pointer to the value in the current environment or a null pointer for a missing name. `atexit` registers up to 32 calls. `exit` calls them in reverse order, including handlers registered during termination, and then flushes thread buffers. `_Exit` and `_exit` terminate the process immediately. [C header](include/stdlib.h) · [POSIX atexit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atexit.html)

`abort()` from `<stdlib.h>` delivers `SIGABRT` through the microkernel, even if the signal was blocked. If the signal is ignored or the handler returns, the process terminates with reason `SIGABRT` in status `waitpid`. Abort skips `atexit` handlers and leaves buffered output unwritten. In Rust, the call is available as `dcpu32_user::ffi::abort()`. [Implementation](src/ffi/termination.rs) · [POSIX abort](https://pubs.opengroup.org/onlinepubs/9799919799/functions/abort.html)

`assert(expression)` from `<assert.h>` evaluates the scalar expression once. On a false result, the macro outputs to `stderr` the expression, file, line, and function name, then calls `abort()`. Each inclusion of the header respects the current definition of `NDEBUG`. When `NDEBUG` is defined, the expression is skipped along with its side effects. [C header](include/assert.h) · [POSIX assert](https://pubs.opengroup.org/onlinepubs/9799919799/functions/assert.html)

All threads of the process can register handlers via `atexit` and `at_quick_exit`. Each kind of termination has its own table. A normal `fork` copies the registered handlers into the child process.

`at_quick_exit()` registers up to 32 handlers for `quick_exit()`. They are called in reverse order. If a handler adds a new entry, it runs next. Then `quick_exit(status)` passes the status to `_Exit(status)`, leaving `stdio` buffers unwritten. A normal `exit()` uses its own `atexit` list. [C header](include/stdlib.h) · [POSIX quick_exit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/quick_exit.html)

`strtol`, `strtoul`, `strtoll`, and `strtoull` from `<stdlib.h>` read the integer prefix of a string in the C locale. `long` occupies 32 bits, `long long` — 64. Base 0 recognizes decimal notation, a leading `0` for octal, and `0x` for hexadecimal. The base can be explicitly set from 2 to 36. `endptr` points to the first unread byte and allows distinguishing the number 0 from the absence of digits. Out-of-range returns the limit value and sets `errno` to `ERANGE`. `atoi`, `atol`, and `atoll` are suitable for decimal values that the caller already knows fit in the type. [Header](include/stdlib.h) · [POSIX strtol](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strtol.html) · [POSIX strtoul](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strtoul.html)

`wcstol`, `wcstoll`, `wcstoul`, and `wcstoull` from `<wchar.h>` use the same parsing for `wchar_t` strings. The pointer `endptr` receives the address of the first unread wide character or the start of the string if there were no digits. [C header](include/wchar.h) · [POSIX wcstol](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wcstol.html) · [POSIX wcstoul](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wcstoul.html)

`a64l()` and `l64a()` from `<stdlib.h>` convert 32-bit numbers to radix-64 strings and back. The least significant digit comes first, for example, `l64a(64)` returns `"./"`. `a64l()` reads up to six characters. The next call to `l64a()` overwrites the shared buffer. `atof()` uses the same parsing as `strtod()` with a null end pointer. [POSIX a64l](https://pubs.opengroup.org/onlinepubs/9799919799/functions/a64l.html) · [POSIX atof](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atof.html)

`rand()` returns a value from zero to `RAND_MAX` (2147483647). `srand(seed)` restarts the sequence. By default, the seed is 1. Threads of the same process share the sequence, and a child process after `fork()` continues its own copy. The generator is intended for reproducible computations. [Guest test](tests/random.c)

Calls to `random` and `srandom` use a separate generator with initial value 1. `initstate` selects the algorithm by the size of the passed array, rounding it down to 8, 32, 64, 128, or 256 bytes. `setstate` returns the previous array and continues the sequence from the selected array at the saved position. While the array is active, the application keeps it writable and hands control of its contents to the library. [Guest check](tests/random.c)

The XSI `drand48` family uses a separate 48-bit linear congruential generator. `drand48` returns a fraction from 0 inclusive to 1 exclusive, `lrand48` — a non-negative 31-bit integer, and `mrand48` — a signed 32-bit integer. For independent sequences, use `erand48`, `nrand48`, and `jrand48` with their own array of three 16-bit words, starting from the least significant word. `lcong48` changes the multiplier and increment for both groups. `srand48` and `seed48` restore the standard coefficients. [XSI specification](https://pubs.opengroup.org/onlinepubs/9799919799/functions/drand48.html)

`crypt()`, `setkey()`, and `encrypt()` provide compatibility with XSI Encryption. `crypt()` computes the traditional DES hash over the first eight bytes of the password and the first two characters of the salt and returns a string of 13 characters in a static buffer. `setkey()` sets a separate process key for `encrypt()`, which transforms 64 bytes with values 0 or 1 in place. Flag 0 encrypts, flag 1 decrypts. `sysconf(_SC_XOPEN_CRYPT)` returns 1. [Guest C ABI check](tests/legacy-crypt.c)

`<stdint.h>` defines the exact, minimum, and fast integer types, their limits, and constant macros. In the DCPU-32 ABI, `intptr_t` and `uintptr_t` occupy 32 bits, while `intmax_t` and `uintmax_t` — 64. Fast types up to 32 bits use the machine word. `<inttypes.h>` provides format macros `PRI*` and `SCN*`, division with remainder via `imaxdiv`, and byte and wide conversions `intmax_t` and `uintmax_t`. [POSIX inttypes.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/inttypes.h.html)

`<endian.h>` defines `BYTE_ORDER == LITTLE_ENDIAN` and provides `htobe16/32/64`, `be16/32/64toh`, `htole16/32/64`, and `le16/32/64toh`. The macros evaluate the argument once and return an unsigned value of the corresponding width. For example, `htobe32(0x01020304)` yields a value that is stored in memory as bytes `01 02 03 04`. [C header](include/endian.h) · [POSIX endian.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/endian.h.html)

`swab(src, dest, nbytes)` from `<unistd.h>` copies complete byte pairs into a non-overlapping buffer and swaps the bytes of each pair. Unaligned addresses are allowed. With an odd length, the last destination byte remains unchanged. With a length less than two, the call returns immediately. `ffs`, `ffsl`, and `ffsll` from `<strings.h>` return the number of the least significant set bit, counting from one, or 0 for a zero argument. [POSIX swab](https://pubs.opengroup.org/onlinepubs/9799919799/functions/swab.html) · [POSIX ffs](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ffs.html)

`<stddef.h>` defines the common types `size_t`, `ptrdiff_t`, `wchar_t`, and `max_align_t`, as well as `NULL` and `offsetof`. The maximum fundamental alignment in the DCPU-32 ABI is 8 bytes. Macros `<stdbool.h>`, `<stdalign.h>`, and `<stdnoreturn.h>` are available. In `<stdlib.h>`, the `abs` family returns the modulus, while `div`, `ldiv`, and `lldiv` return the quotient rounded toward zero and the remainder. [DCPU-32 ABI](../../docs/abi.md) · [POSIX stddef.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/stddef.h.html)

`basename` and `dirname` from `<libgen.h>` extract the last component or its directory. The functions operate on path bytes, may modify the input buffer, and return `.` for an empty string or a null pointer. A path consisting only of slashes, including `//`, yields `/`. The parsing preserves internal separators and `..` components; no file system access is required. [Path parsing](src/path_component.rs) · [POSIX dirname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/dirname.html)

In `<math.h>`, classification and comparison of `float`, `double`, and `long double` are available, including NaN, infinities, subnormal values, and the sign of zero. For example, `isunordered(x, y)` checks whether at least one argument is NaN. The header also defines `float_t`, `double_t`, `NAN`, `INFINITY`, and `HUGE_VAL*`. The XSI variant provides 18 math constants of type `double` (for example, `M_PI`) and their type `long double` variants (`M_PIl`). If exactly one argument is NaN, `fmin` and `fmax` return the numeric argument. With two NaNs, the result is NaN. For all three formats, `fmin`, `fmax`, `fabs`, `copysign`, `ceil`, `floor`, `trunc`, and `round` are available with the corresponding suffix. `frexp`, `frexpf`, and `frexpl` decompose a number into a normalized mantissa and a power of two. For example, for −12 the result is −0,75, and the exponent is 4. `modf`, `modff`, and `modfl` store the integer part via the pointer and return the fractional part with the same sign. For −∞, the integer part is −∞, and the fractional part is −0. For example, `round(-2.5)` returns −3, and `trunc(-2.5)` returns −2. [Guest test of rounding functions](tests/math-round.c). [Header](include/math.h) · [Guest check](tests/float-limits.c)

`ldexp`, `scalbn`, and `scalbln` multiply a number by an integer power of two. Variants are available for each of the three types. The guest libc rounds subnormal results once in the result format. On overflow, infinity with the original sign is returned, and `errno = ERANGE` is set. On loss of precision, the library also sets `ERANGE` if the result after rounding remains subnormal or becomes zero. [Guest check](tests/math-round.c) · [POSIX scalbn](https://pubs.opengroup.org/onlinepubs/9799919799/functions/scalbn.html)

`nextafter` and `nexttoward` return the nearest representable number in the specified direction. When the arguments are equal, the functions return the second argument in the result format, preserving the sign of zero. `nexttowardf` compares the direction exactly as `long double`, so it distinguishes values that coincide when rounded to `float`. A transition to a subnormal number, to zero, or from a finite number to infinity reports `ERANGE`. [Guest check](tests/math-round.c) · [POSIX nextafter](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nextafter.html)

In `fmod`, the remainder has the sign of the dividend. `remainder` and `remquo` compute the remainder relative to the nearest integer quotient, choosing an even quotient at the midpoint. `remquo` additionally returns the three least significant bits of the quotient's magnitude with its sign. For all three formats, the remainder is computed exactly, including subnormal values. A zero divisor and an infinite dividend yield NaN and set `EDOM` when both arguments are numeric. With a NaN argument, the function returns NaN without setting `EDOM`. [Guest check](tests/math-round.c) · [POSIX remquo](https://pubs.opengroup.org/onlinepubs/9799919799/functions/remquo.html)

The `sqrt` variants compute the square root and preserve the sign of zero. A negative argument less than −0 yields NaN and sets `EDOM`. The `fma` variants compute the product and sum with a single rounding. An invalid operation sets `EDOM`, overflow of a finite result — `ERANGE`. Both families use software arithmetic from the guest Rust sysroot, and C ABI errors are handled by libc. [Guest check](tests/math-round.c) · [POSIX fma](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fma.html)

The `exp`, `exp2`, and `expm1` variants compute exponentials. `log`, `log2`, `log10`, and `log1p` compute logarithms. `expm1` and `log1p` preserve precision near zero, including subnormal inputs. The logarithmic pole returns negative infinity and sets `ERANGE`. An argument outside the domain yields NaN and `EDOM`. The exponentials set `ERANGE` on overflow, and `exp` and `exp2` also report loss of the result when rounding to zero. [Guest check](tests/math-round.c) · [POSIX exp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/exp.html) · [POSIX log1p](https://pubs.opengroup.org/onlinepubs/9799919799/functions/log1p.html)

The `pow` variants raise a number to a power and preserve the sign for odd integer exponents. For a negative finite base and a fractional exponent, the function reports `EDOM`. A zero base with a negative finite exponent, overflow, and rounding of a nonzero result to zero report `ERANGE`. `cbrt` supports negative arguments, and `hypot` computes the hypotenuse length with scaling of intermediate values. [Guest check](tests/math-round.c) · [POSIX pow](https://pubs.opengroup.org/onlinepubs/9799919799/functions/pow.html) · [POSIX hypot](https://pubs.opengroup.org/onlinepubs/9799919799/functions/hypot.html)

The `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, and `atan2` variants work with angles in radians. `atan2(y, x)` determines the quadrant from the signs of both arguments, including the signs of zeros. For `sin`, `cos`, and `tan`, an infinite argument yields NaN and `EDOM`. `asin` and `acos` report the same error when the argument is outside the interval [−1, 1]. If `atan2` for finite arguments rounds a nonzero angle to zero, the function preserves its sign and reports `ERANGE`. [Guest check](tests/math-round.c) · [POSIX atan2](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atan2.html)

Hyperbolic functions `sinh`, `cosh`, `tanh`, `asinh`, `acosh` and `atanh` are available for all three formats. Overflow of `sinh` or `cosh` sets `ERANGE`. For `acosh`, values below 1 give NaN and `EDOM`. For `atanh`, arguments ±1 give infinity of the corresponding sign and `ERANGE`, while values outside [−1, 1] give NaN and `EDOM`. [Guest check](tests/math-round.c) · [POSIX atanh](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atanh.html)

In fixed mode, DCPU-32 functions `rint`, `nearbyint`, `lrint` and `llrint` round to the nearest integer with ties to even. `lround` and `llround` choose the integer farther from zero on a tie. The integer variants check the rounded result against the bounds of 32-bit `long` or 64-bit `long long`. Out-of-range, NaN and infinity set `EDOM`. [Guest check](tests/math-round.c) · [POSIX lrint](https://pubs.opengroup.org/onlinepubs/9799919799/functions/lrint.html)

[<fenv.h>](include/fenv.h) describes the current floating-point software environment. `FE_TONEAREST` means round to nearest even. `fegetenv()` and `feholdexcept()` save a snapshot, while `fesetenv()` and `feupdateenv()` accept a snapshot or `FE_DFL_ENV`. `FE_ALL_EXCEPT` equals 0, since DCPU-32 arithmetic runs without observable exception flags. `fesetround()` reports an error for other rounding directions. [Guest check](tests/fenv.c) · [POSIX fenv.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/fenv.h.html)

The `ilogb` and `logb` variants extract the binary exponent, including the exponent of a normalized subnormal number. For zero, `logb` returns negative infinity and sets `ERANGE`. `ilogb` for zero, NaN and infinity reports `EDOM` and returns `FP_ILOGB0`, `FP_ILOGBNAN` or `INT_MAX` respectively. The `fdim` variants return the positive difference or +0, pass through NaN, and set `ERANGE` when the difference of finite numbers overflows. [Guest check](tests/math-round.c) · [POSIX ilogb](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ilogb.html)

The `erf` and `erfc` variants compute the error function and its complement. For `erfc`, a separate algorithm preserves small positive tail values. If a finite argument produces a result rounded to zero, `erfc` reports `ERANGE`. The `tgamma` variants compute the gamma function. Negative integers and −∞ give NaN and `EDOM`. Zero gives infinity with the original sign and `ERANGE`. The same error code is used on overflow and when a nonzero result is rounded to zero. [Guest check](tests/math-round.c) · [POSIX erfc](https://pubs.opengroup.org/onlinepubs/9799919799/functions/erfc.html) · [POSIX tgamma](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tgamma.html)

The `lgamma` variants compute the logarithm of the gamma function's absolute value directly and write the gamma function's sign into the XSI object `signgam`. To associate the sign with a particular call, the application synchronizes calls to `lgamma` and reads of `signgam`. Poles and overflow report `ERANGE`. `nan`, `nanf` and `nanl` return a quiet NaN with a fixed payload, as do the corresponding number-parsing functions. [Guest check](tests/math-round.c) · [POSIX lgamma](https://pubs.opengroup.org/onlinepubs/9799919799/functions/lgamma.html) · [POSIX nan](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nan.html)

`j0`, `j1`, `jn`, `y0`, `y1` and `yn` from `<math.h>` compute the XSI Bessel functions in `double` format. The computations are performed by the Rust software `libm`. The second-kind functions report `EDOM` for negative arguments and `ERANGE` at the pole at zero. [Guest check](tests/math-bessel.c)

In `<complex.h>`, the constructors `CMPLX*` and the families `creal`, `cimag`, `cabs`, `carg`, `conj`, `cproj`, `csqrt`, `cexp` and `clog` are available for `float`, `double` and `long double` of the guest C ABI. `csqrt` and `clog` return the principal branches and distinguish the sides of the cut by the sign of the imaginary zero. Also available are the direct trigonometric functions `ccos`, `csin`, `ctan` and hyperbolic `ccosh`, `csinh`, `ctanh` for the same three types. The inverse functions `cacos`, `casin`, `catan`, `cacosh`, `casinh` and `catanh` return the principal branches, taking into account the sign of zero on the cuts. The `cpow` family uses the principal branch of the complex power with the base cut along the negative real axis. For very large exponents, rounding error in the logarithm of the base can noticeably change the phase of the result. [Guest check](tests/math-complex.c)

Include `<tgmath.h>` to select the math function variant by argument types. For example, `sqrt(4.0f)` calls `sqrtf`, and `sqrt(CMPLXF(-4, 0))` calls `csqrtf`. An integer argument is treated as `double`, and for `nexttoward` the selection is determined only by the first argument. [Header](include/tgmath.h) · [Guest check](tests/math-tgmath.c)

Through `<float.h>`, an application can obtain the precision and range of guest types. For decimal notation with subsequent recovery of the value, use `FLT_DECIMAL_DIG` (9 digits) for `float` and `DBL_DECIMAL_DIG`, or `LDBL_DECIMAL_DIG` (17 digits) for the other two types. [Header](include/float.h) · [Guest check of number representation](tests/float-limits.c)

`strtof`, `strtod`, `strtold`, `wcstof`, `wcstod` and `wcstold` read decimal and hexadecimal numbers, `INF`, `INFINITY` and `NAN` in the C locale. During conversion, `endptr` receives the address of the first unread element. By the DCPU-32 ABI, `float` uses binary32, while `double` and `long double` use binary64. Parsing uses round-to-nearest with ties to even. The label `NAN(...)` is recognized and gives a quiet NaN with a fixed payload. [POSIX strtod](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strtod.html) · [Implementation](src/float_parse.rs)

[Guest check](tests/crt-main.s) defines only `main` and links against both archives. `make -C os check` checks the load mode and a repeated `execvp` with a regular and a 9P service, environment inheritance, ABI registers, 32 of completion registration, and the status in `waitpid`.

<a id="строки-и-буферы-c"></a>

### C strings and buffers

`<string.h>` provides copying, comparison and searching in strings and binary buffers. `strnlen`, `strncmp` and `strncpy` read within the specified number of bytes. `stpncpy` returns a pointer to the first appended zero or to the end of the filled range. `strlcpy` and `strlcat` return the length that would have been required without truncation. An example truncation check looks like `strlcpy(dst, src, sizeof dst) >= sizeof dst`. `strdup` and `strndup` allocate memory that must be freed via `free`.

`strtok_r` stores state in a caller-provided pointer and allows several strings to be parsed interleaved. `strcoll`, `strxfrm` and the case-insensitive comparison from `<strings.h>` work in the C locale. `strerror_r` returns the error code directly, while `perror` from `<stdio.h>` writes diagnostics for the current `errno` into `stderr`.

The ordinary `memcpy`, `memmove`, `memset` and `memcmp` use the machine functions of the DCPU-32 environment. `make -C os check` checks the ABI from an independent assembly application and checks bounded reads next to an inaccessible page. [Header](include/string.h) · [Implementation](src/ffi/strings.rs) · [Guest test](src/bin/strings-probe.rs)

<a id="сортировка-и-поиск-в-массивах-c"></a>

### Sorting and searching in C arrays

`qsort(items, count, sizeof *items, compare)` sorts an array in place in `O(count log count)` comparisons with constant auxiliary memory. The comparator receives pointers to array elements. In `qsort_r(items, count, sizeof *items, compare, context)`, the pointer `context` becomes the third argument of the comparator. The order of equal elements is unspecified. `bsearch(&key, items, count, sizeof *items, compare_key)` passes the key to the comparator as the first argument and returns a pointer to one matching element or `NULL`. On an empty array, these functions skip the comparator call. [Header](include/stdlib.h) · [Implementation](src/ffi/array.rs) · [Guest check](tests/array.s)

In `<search.h>`, `lfind(&key, items, &count, sizeof *items, compare)` and `lsearch()` are available with the same arguments. They check elements in order and return a pointer to the first match. If there is no match, `lfind()` returns `NULL`, while `lsearch()` copies the key into the next array element and increments the count. The caller allocates space for the insertion. `insque()` and `remque()` work with linear and circular lists. The first two fields of each element contain pointers to the next and previous elements. [Header](include/search.h) · [Search](src/ffi/array.rs) · [Queues](src/ffi/queue.rs) · [Guest check](tests/array.s)

The hash table from `<search.h>` is created by calling `hcreate(count)`. `hsearch((ENTRY){key, data}, FIND)` searches by string contents, while `ENTER` inserts a record if there is no match. A repeated `ENTER` leaves the previous key and data. The pointer to a record is valid until `hdestroy()`. The table stores pointers, so the key string must remain accessible and unchanged throughout that time. `hdestroy()` frees the table's memory. The memory for keys and data is freed by the caller. When the table is full, a new `ENTER` returns `NULL` and sets `ENOMEM`. [Implementation](src/ffi/hash_search.rs) · [Guest check](tests/array.s)

For a search tree, declare `posix_tnode *root = NULL` and pass `&root` to `tsearch()`, `tfind()` or `tdelete()`. `tsearch()` stores a pointer to the key, and reinserting an equal key returns the existing node. `tdelete()` frees the node's memory and updates the root if necessary. When deleting the root, the result can be checked for a nonzero value. The memory for keys belongs to the application. `twalk(root, visit)` calls the handler in depth-first traversal order, starting from level 0. The traversal uses constant auxiliary memory. An unbalanced tree can degenerate into a chain when sorted keys are inserted. [Implementation](src/ffi/tree_search.rs) · [Guest check](tests/tree-search.s)

<a id="разбор-аргументов-c-программы"></a>

### Parsing C program arguments

The declared in `<unistd.h>` `getopt(argc, argv, "ab:")` returns the letter of each short option. For example, `-abvalue` gives first `a`, then `b` with the value `value` in `optarg`. On return `-1`, the index `optind` points to the first operand or to the end of the list. The delimiter `--` is skipped. For an unknown option, `?` is returned, and `optopt` contains its letter. A leading colon disables diagnostics and changes the result for a missing required argument to `:`. `opterr = 0` disables only diagnostics. [Header](include/unistd.h) · [General parsing with shell getopts](src/options.rs) · [POSIX getopt](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getopt.html)

`getsubopt` from `<stdlib.h>` parses a mutable argument string, for example `ro,size=64k`. It replaces the comma with a zero byte and advances the pointer to the next field. The result is the index of the key in the array with a terminating NULL, or `-1` for an unknown key. The value begins after the first `=` character. For `size=` it is an empty string, for `ro` it is NULL. The implementation preserves this rule for an unknown key as well. [C ABI implementation](src/ffi/options.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getsubopt.html)

`dcpu32_user::regex::parse` parses a byte pattern of BRE or ERE into tokens and returns the number of capture groups. Parsing accounts for BRE backreferences, C-locale bracket expressions and the ERE shortest-repeat modifier. The function passes tokens to the receiver as it parses; memory allocation for them remains with the receiver. [Entry point](src/regex.rs) · [Guest check](src/bin/strings-probe.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap09.html)

`Regex::compile(pattern, syntax)?.matcher()?.is_match(line, options)` checks whether a match exists. The `Matcher` object can be reused for each string. The automaton processes each state at most once per input position. Checks for the start and end of the string, case-insensitive matching in the C locale, and the rules of `REG_NEWLINE` are supported. Intervals are expanded to 65 536 automaton instructions; if exceeded, `CompileError::Space` is returned. For BRE backreferences, the engine stores separate captures for each branch and compares the reference with the last match of the group. If 65 536 distinct branching states are exceeded, the search returns `ENOMEM`. `Matcher::find_longest(input, options)` returns the byte range of the entire match. It chooses the earliest start, and for a single start, the longest range. For captures, `CaptureRegex::compile` stores the instructions of all groups. `CaptureMatcher::find_unique_captures` returns the group ranges if the paths to the chosen match give the same result for the requested groups. An empty group has equal boundaries; a skipped group is represented by `None`. If the boundaries differ, `CaptureError::Ambiguous` is returned. `CaptureMatcher::find_captures_longest` applies greedy selection order. It compares the lengths of subexpressions from left to right and takes into account the lengths of repetition iterations before returning the last group. For example, on `abcd` the pattern `.*(.*)` returns for group `4..4`. `CaptureMatcher::find_captures` takes shortest repetitions into account. On `abc abc` the pattern `.*?c` returns `0..3`, and `.*c` returns `0..7`. [Automaton](src/regex/matcher.rs)

In C, include `<regex.h>`, compile the pattern via `regcomp()`, call `regexec()` and free the object via `regfree()`. `regmatch_t` contains byte boundaries. The first element describes the entire match; skipped groups receive `-1, -1`. With `REG_NOSUB`, the search result is sufficient, so the match array can be replaced with NULL. `REG_MINIMAL` makes ERE repetitions shortest by default, and a trailing `?` on a particular repetition switches it back to longest. `regerror()` reports the required size of the diagnostic string with NUL, including the truncation case. The implementation uses the selected locale and returns `REG_ESPACE` when engine resources are exhausted. [Header](include/regex.h) · [C ABI implementation](src/ffi/regex.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/regcomp.html)

<a id="обход-каталогов"></a>

### Directory traversal

`nftw()` from `<ftw.h>` calls the application function for each object in the tree and returns its first nonzero code. For example, `nftw("/tmp", visit, 1, FTW_PHYS | FTW_DEPTH)` visits elements before their directory and passes references as `FTW_SL`. Logical traversal follows symbolic links and checks ancestors by the pair `st_dev` and `st_ino`. `FTW_MOUNT` restricts the list to the original device, and `FTW_XDEV` also reports directories at the boundary. `FTW_CHDIR` performs the application call from the object's parent directory and, before returning, restores the working directory from the saved path. Pass a positive descriptor limit. The traversal saves the parent's position before descending and checks the directory identifier when reopening. For paths shorter than `PATH_MAX`, one descriptor is sufficient. To traverse longer paths, pass a limit of at least 2 and leave `FTW_CHDIR` disabled. [Rust API](src/walk.rs) · [C header](include/ftw.h) · [POSIX nftw](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nftw.html)

`ftw()` provides a three-argument callback for applications with a POSIX.1-2017 interface. It visits directories before their contents, follows resolvable symbolic links, and reports a broken link as `FTW_SL`. The traversal performs the same POSIX file operations on top of 9P and returns the first nonzero callback result. [C ABI implementation](src/ffi/walk.rs) · [POSIX.1-2017 ftw](https://man7.org/linux/man-pages/man3/ftw.3p.html)

<a id="сопоставление-шаблонов"></a>

### Pattern matching

`fnmatch()` from `<fnmatch.h>` matches strings against shell patterns in the C locale. For example, `fnmatch("src/*.RS", "src/lib.rs", FNM_PATHNAME | FNM_CASEFOLD)` returns `0`. On a mismatch, `FNM_NOMATCH` is returned. `FNM_PATHNAME` requires an explicit `/`, `FNM_PERIOD` restricts matching of a leading dot, and `FNM_NOESCAPE` makes the backslash an ordinary character. `FNM_IGNORECASE` is equivalent to `FNM_CASEFOLD`. The Rust API accepts byte slices and returns `bool`. [Header](include/fnmatch.h) · [Shared Rust module](src/pattern.rs) · [POSIX fnmatch](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fnmatch.html)

`glob()` from `<glob.h>` expands name patterns. For example, `glob("/catalog/item-0[0-2]", 0, NULL, &paths)` returns paths in `LC_COLLATE` order, using the same comparison as `strcoll()`. `GLOB_NOSORT` keeps the traversal order. The list ends with a null pointer. `GLOB_APPEND` adds a new group while preserving the order of previous ones, and `GLOB_DOOFFS` reserves null pointers before the first group. After use, call `globfree(&paths)`.

The expansion uses matching and sorting in the C locale. Literal components undergo a normal lookup, while components with substitution read directories through the POSIX service and its 9P client. A read or open error is received by `errfunc`. If it returns a nonzero value or `GLOB_ERR` is set, the function returns `GLOB_ABORTED` and preserves the paths already found. During traversal, at most one directory is open at a time. A guest limit of `PATH_MAX` applies to the lookup. [Header](include/glob.h) · [Path expansion](src/glob.rs) · [POSIX glob](https://pubs.opengroup.org/onlinepubs/9799919799/functions/glob.html)

<a id="временные-файлы-и-каталоги"></a>

### Temporary files and directories

`mkstemp` and `mkdtemp` replace the last six `X` of the modifiable template, for example `/tmp/report-XXXXXX`. `mkstemp` creates a new file with permissions `0600` taking `umask` into account and returns a descriptor for reading and writing. `mkdtemp` creates a directory with permissions `0700` taking `umask` into account and returns a pointer to the template in C. The Rust versions in `dcpu32_user::temporary` accept a slice without NUL and return `Result`. Names are chosen taking into account the PID, a monotonic clock and a counter. Collisions are handled by atomic creation on the server; the client tries up to 128 names. An error leaves the template intact. Close the descriptor and delete the temporary object after use. [C header](include/stdlib.h) · [Rust API](src/temporary.rs) · [OpenBSD documentation](https://man.openbsd.org/OpenBSD-8.0/mkstemp.3)

`mkostemp` creates a file by the same rules as `mkstemp` and accepts the flags `O_APPEND`, `O_CLOEXEC`, `O_CLOFORK`, `O_DSYNC`, `O_RSYNC` and `O_SYNC`. The flags are passed into the original creation request. Invalid flags yield `EINVAL` and leave the template intact. [Rust API](src/temporary.rs) · [C header](include/stdlib.h) · [mkostemp description](https://man.openbsd.org/mkdtemp.3)

<a id="буферизованные-потоки-c"></a>

### Buffered C streams

`remove(path)` removes a regular entry or an empty directory. The POSIX service checks the entry type and performs the removal in a single request. A symbolic link is removed entirely; its target is preserved. An open file remains accessible through its descriptor. In the 9P profile, removal is passed to the existing `Tunlinkat`. [Rust API](src/client.rs) · [C ABI](include/stdio.h) · [POSIX remove](https://man7.org/linux/man-pages/man3/remove.3p.html)

`tmpnam()` from [stdio.h](include/stdio.h) returns a name that was free at the time of the check in `/tmp`. The caller may pass a buffer of size `L_tmpnam` or obtain a pointer to library memory. For atomic creation of a temporary file, use `mkstemp` or `tmpfile`. [POSIX tmpnam](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tmpnam.html)

`tmpfile()` opens a temporary regular file in mode `wb+` with permissions no broader than `0600`. The POSIX service checks permissions on `/tmp`, and tmpfs allocates an inode immediately without a name and with a zero link count. The file remains accessible through open descriptors, including those created via `dup`. In the 9P profile, the service passes `Ttmpfile` (220) over local IPC. In the request `fid` of the root `tmp`, the mode, UID and GID are passed as four 32-bit little-endian fields. A reused `fid` begins to point to the new inode, and `Rtmpfile` (221) returns its QID. The client requests creation with a single IPC call without generating a name. A worker pthread can pass an open stream to another thread via `pthread_join`. [9P request](src/ninep/server.rs) · [Guest check](src/bin/stdio-probe.rs) · [POSIX tmpfile](https://man7.org/linux/man-pages/man3/tmpfile.3p.html)

`memfd_create(name, flags)` from `<sys/mman.h>` creates an anonymous tmpfs inode and returns a file descriptor for reading and writing. A name of up to 249 bytes serves as a label. In the current tmpfs, one file holds 64 KiB. `MFD_ALLOW_SEALING` allows adding restrictions via `fcntl(F_ADD_SEALS)`. `MFD_CLOEXEC` marks the descriptor for closing on exec. The local 9P request `Tfileseals` (236) passes `fid[4], op[4], arg[4]` and returns the seals mask in `Rfileseals` (237). Seals are checked on write and on inode size change. When `F_SEAL_WRITE` is added, the POSIX service checks in the microkernel all shared mappings that are permitted to write. [Guest check](src/bin/linux-file-probe.rs)


The function `fmemopen(buffer, capacity, mode)` opens the stream `FILE` over a fixed-capacity buffer in process memory. Reading preserves embedded zero bytes. Mode `a` starts at the first zero byte, and each write appends data to the end. Mode `w` starts with an empty stream. As data grows, a terminating zero is written if space remains for it. Writing beyond the capacity yields `ENOSPC` when buffered data is passed. With a null pointer, the mode with `+` allocates memory that is freed when the stream is closed. Modes with `b` handle bytes in the same way as the corresponding modes without it. `fileno` returns `EBADF`. [Header](include/stdio.h) · [Memory adapter](src/ffi/stdio/memory.rs) · [POSIX fmemopen](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fmemopen.html)

`open_memstream(&buffer, &length)` opens a growing byte stream for writing in process memory. After a successful `fflush` or `fclose`, the library publishes the pointer and the minimum of the current position and the data length. `SEEK_END` measures the offset from the full data length. Rewinding preserves the tail, and writing past the end fills the gap with zeros. After a successful close, free the buffer via `free`. The guest test saves the resulting bytes to a regular file and reads them back in both file profiles. [Implementation](src/ffi/stdio/memstream.rs) · [Guest check](src/bin/stdio-probe.rs) · [Austin Group clarification](https://www.austingroupbugs.net/view.php?id=1858)

`popen(command, "r")` reads the command's standard output, and `popen(command, "w")` writes to its standard input. The command is executed via the guest `/bin/sh -c --` with the current C environment. Modes `re` and `we` atomically set `FD_CLOEXEC` at the ends of the pipe on creation. Launching closes the descriptors of previous streams `popen` in the new shell. `pclose` closes the stream, waits for exactly its process and returns the status in `waitpid` format. If the status has already been reaped, the call returns `-1` with `ECHILD`. [Implementation](src/ffi/stdio/process.rs) · [POSIX pclose](https://man7.org/linux/man-pages/man3/pclose.3p.html)

On deferred cancellation during `pclose`, the library terminates the child shell with `SIGKILL` and reaps its status if the signal is delivered successfully. The slot in the `FILE` table and the lock are released before the thread cleanup handlers are called. The same order applies when the guest libc closes the stream `popen` via `fclose` or `freopen`. [Guest check](tests/pthread-cancel-pclose.c)

`<stdio.h>` provides `stdin`, `stdout`, `stderr` and opening via `fopen`, `fdopen` and `freopen`. The normal mode uses a buffer of up to 1024 bytes, terminal `stdin` and `stdout` use line-buffered mode, `stderr` writes immediately. `setvbuf` allows choosing the mode or passing a custom buffer before working with the stream. With `fdopen(fd, "a")`, the `O_APPEND` flag applies to the shared open description. `freopen` accepts a file path.

The POSIX.1-2024 mode modifier `e` sets `FD_CLOEXEC` atomically when `fopen` or `freopen` opens a path. `fdopen` and `freopen(NULL, mode, stream)` set it on the existing descriptor and preserve the other descriptor flags. The modifier `x` requests exclusive creation in `w` and `a` modes. In `r` mode and with `fdopen`, `x` has no effect.

`freopen(NULL, mode, stream)` changes the stream's mode on its existing file descriptor, within the access granted by that descriptor. The call resets the stream state and begins at offset zero on seekable descriptors. Mode `w` truncates a regular file, and mode `a` sets `O_APPEND` on the shared open description. Memory streams and `popen` streams require a pathname for `freopen`. A failed reopen closes the original stream. [Guest check](src/bin/stdio-probe.rs)

When opening a stream, libc atomically reserves a slot in the `FILE` table before accessing the POSIX service or allocating memory. An open failure returns the slot to the table. Two pthreads can call `tmpfile()` simultaneously and obtain independent streams.

Byte-wise, string and block operations are available, a single return byte via `ungetc`, EOF and error indicators, `fflush` and 64-bit `fseeko` and `ftello`. The stream position accounts for unread and pushed-back bytes.

`flockfile()` and a successful `ftrylockfile()` lock the stream `FILE` with nesting taken into account. Each lock is released by a call to `funlockfile()`. For each `FILE`, libc uses a recursive pthread mutex. When the stream is busy, `ftrylockfile()` immediately returns a nonzero value, while a normal write waits for the owner. In the child process after `fork()`, stream locks are reset. An explicit `fflush(NULL)` locks streams one at a time. During automatic flushing before terminal reading, libc skips busy streams so that two readers do not wait for each other. `getc_unlocked()`, `getchar_unlocked()`, `putc_unlocked()` and `putchar_unlocked()` use the normal stream buffers and the same EOF and error rules. [Header](include/stdio.h) · [POSIX flockfile](https://pubs.opengroup.org/onlinepubs/9799919799/functions/flockfile.html)

Start with `fopen("/tmp/log", "w")`, write a string via `fputs` and check the result `fclose`. The end-to-end test is run with the command `make -C os check` in both file profiles. [Header](include/stdio.h) · [Stream state](src/stdio.rs) · [C ABI adapter](src/ffi/stdio.rs) · [Guest test](src/bin/stdio-probe.rs)

<a id="форматированный-вывод-c"></a>

### Formatted C output

`printf`, `fprintf`, `dprintf`, `sprintf`, `snprintf` and their variants with `va_list` use a common formatter. For example, `snprintf(buf, sizeof buf, "%s: %.2f", "size", 2.5)` produces `size: 2.50` and returns 10, even if the buffer is shorter. Supported are integers, binary floating-point numbers in the `%f`, `%e`, `%g`, `%a` formats, pointers, strings, `%n`, width and precision from the arguments. `n$` numbering allows up to 64 arguments. C locale rules also apply to `%lc`, `%ls` and their XSI synonyms. `long double` is passed as binary64 per the DCPU-32 ABI. [Formatter](src/printf.rs) · [C ABI adapter](src/ffi/stdio/print.rs) · [POSIX fprintf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fprintf.html)

`scanf`, `fscanf`, `sscanf` and the variants with `va_list` parse integers and floating-point numbers, text, character sets and pointers. Positional arguments, width limits, assignment suppression, `%n` and buffer allocation via `%m` for `%c`, `%s` and `%[` are available. The `%m` buffer is freed by the caller via `free`. With an incomplete exponent, the numeric prefix is consumed and the first non-matching byte remains in the stream. For example, for `100er` and `%f` there is no assignment, and the next `fgetc` will read `r`. [Implementation](src/scanf.rs) · [POSIX fscanf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fscanf.html)

`wscanf`, `fwscanf`, `swscanf` and their variants with `va_list` use the same parsing, measuring the field width and `%n` in wide characters. The `%[` sets compare full `wchar_t` values. For `%lc`, `%ls` and `%l[`, the result remains wide, and without `l` it is converted to C locale bytes and may yield `EILSEQ`. [POSIX fwscanf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fwscanf.html)

<a id="виртуальная-память"></a>

### Virtual memory

A worker pthread can create a file mapping `MAP_PRIVATE` or `MAP_SHARED` and call `msync` to map another thread of its process. A shared writable mapping requires a descriptor opened for reading and writing. [exFAT guest check](src/bin/exfat-probe.rs)

In C, include `<sys/mman.h>` and call `mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0)`. On success the page is filled with zeros; on error `MAP_FAILED` is returned and `errno` is set. In Rust the same calls are available in `dcpu32_user::vm` and return `Result`. `munmap` frees the pages, `mprotect` changes the permissions. For executable code, first write the bytes, then remove write permission and allow execution.

Anonymous mappings support `MAP_PRIVATE` and `MAP_SHARED`. After `fork`, private pages are copied, while in shared mappings the parent and child see each other's writes. Each process changes the permissions of its mappings via `mprotect`. `MAP_FIXED` replaces the mapping of the calling process after validating the entire range and available memory. A shared page is freed after the last reference to it is removed. The operations round the length up to 4096 bytes.

The file `MAP_PRIVATE` accepts a descriptor of a regular file opened for reading and an offset that is a multiple of the page size. The client reads data via a positional POSIX call, which in the 9P profile contacts the file server. The descriptor offset is preserved. The microkernel publishes the prepared pages with the given permissions and, on `MAP_FIXED`, replaces the previous range after a successful read. The last partial page is padded with zeros. Access with a permitted operation type to a whole page past EOF yields `SIGBUS`.

The POSIX service pins the open file description for the entire preparation, including reads and publication. A concurrent `close` or `dup2` cannot switch the source once it is pinned. Preparation uses one temporary I/O pin until it completes.

While preparing a private file mapping, its internal positional read leaves deferred cancellation pending. Public `pread` and `preadv` remain cancellation points. [Guest check](tests/pthread-cancel-positioned.c)

The mapping keeps a copy of the data that remains accessible after the descriptor is closed. Subsequent writes to the private copy remain in the process. The POSIX service holds the open description and the `fid` associated with it until the last page is removed, including pages past EOF and mappings after `fork`. The microkernel reports the release by an opaque number. A single POSIX service has up to 64 file mappings at a time, each of which can outlive the closing of the descriptor. Preparing the copy requires temporary address space and memory even when replacing a range. `make -C os check` runs mapping checks in the normal and 9P profiles with and without the CPU cache. [Rust client](src/vm.rs) · [Reference in the POSIX service](src/server/file_mapping.rs) · [Guest test](src/bin/vm-probe.rs) · [POSIX mmap](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mmap.html)

The file `MAP_SHARED` supports immutable files of the boot ustar. In the 9P profile, the POSIX service confirms the volume type via `Tstatfs` on the open `fid` and reads data via `Tread`. While a page is mapped, independent `mmap` of this file use the same physical frame by its offset, including through different open descriptors. The kernel frees the frame after the last mapping. A request fully covered by already mapped pages is served without reading the file contents. On a partial hit, the service temporarily prepares the entire requested data range.

The exFAT file server supports readable and writable `MAP_SHARED` on a persistent volume. The first mapping reserves in the service a contiguous shared RAM range the size of the file rounded up to a page. Independent mappings of the same inode use the same pages. A write via `pwrite` updates the affected bytes in RAM before responding to the client. Changes via `MAP_SHARED` are immediately visible via `pread`. Write permission requires `O_RDWR` when creating the mapping. It is retained after that descriptor is closed. If the file grows beyond the already allocated range, a new `mmap` returns `ENOMEM` until the previous mappings are removed.

The file server copies data from shared RAM into the sector buffer as writes occur. The microkernel collects the file offsets of pages affected by a write via a user alias or by kernel copying into the application buffer. A single request saves the range from the first to the last modified page, limited by the current EOF. Unmodified pages between them may end up in the write. `msync(MS_SYNC)`, `fsync` and `fdatasync` wait for the flush to the medium, even if synchronization was requested via another descriptor of the same inode. `MS_ASYNC` queues the write. Background processing and removal of the last mapping also save changes. After an error, an incomplete write holds the pages and the range until retried. `make -C os exfat-check` checks consistency and reading after a restart while a mapping is still alive.

`PROT_WRITE` for ustar is forbidden when creating a mapping and on a subsequent `mprotect`, including pages past EOF. [POSIX mapping permissions](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mprotect.html)

Regular files `/tmp` support a writable `MAP_SHARED`. `read`, `write` and independent mappings work with the same RAM pages. Opening with `O_RDWR` allows adding write access later via `mprotect`. `O_RDONLY` gives read-only access to the data. Permissions are retained after `close` and `fork`, and a live mapping keeps the file after `unlink`.

The local 9P request `Tgetpages` (210) accepts one `fid` opened for reading in `u32` format. The response `Rgetpages` (211) contains the virtual address in the file service and the file size, both in `u32` little-endian format. The extension is enabled on the trusted boot IPC channel. The kernel associates the pages with the calling process via `BORROW_SHARED_CALLER` and atomically zeroes the tail of the last partial page. Access to a whole page past the original EOF causes `SIGBUS`. After a size change, access to added or removed parts of the old mapping is undefined by POSIX. Writing past EOF does not grow the file. [Operation ABI](../abi/src/vm.rs) · [POSIX mmap semantics](https://man7.org/linux/man-pages/man3/mmap.3p.html)

For exFAT, a repeated `Tgetpages` on the same `fid` keeps a single reference to the region. An additional `u32` can pass a `fid` opened with `O_RDWR` for the same inode to allow saving through the original `fid`. `Twritepages` (214) passes the original `fid` and the aligned range boundaries as three little-endian `u32`. The upper bound is not included. The message variant with a single `fid` saves the entire held region. An empty response `Rwritepages` (215) arrives after the data is saved. After the last mapping is removed, the POSIX service sends `Tputpages` (212) with the same `fid`. An empty response `Rputpages` (213) confirms the release of the reference regardless of the descriptor's lifetime. `Tclunk` also releases the remaining reference to the pages.

Paging out tmpfs pages for `MAP_SHARED` marks `atime` of the same inode, like a regular read. The mark is set once when preparing the mapping. If mapping creation fails after the pages are paged out, the mark that was set may persist.

`msync` is available in Rust and C. The address must be page-aligned, and the range is rounded to whole pages. A hole in the mapping yields `ENOMEM` before accessing the file service. Specify one of `MS_SYNC` and `MS_ASYNC`, optionally adding `MS_INVALIDATE`. `MS_SYNC` synchronizes each affected tmpfs file once. In the 9P profile it waits for a response to `Tfsync`. In tmpfs the data is already in shared RAM, and `MS_INVALIDATE` requires no additional actions. Private pages, anonymous memory, and immutable files pass the range check. [POSIX msync semantics](https://man7.org/linux/man-pages/man3/msync.3p.html)

The first permitted write attempt through a shared alias or a successful copy from the kernel into such a mapping marks the tmpfs file. `msync` through any alias of this file updates `mtime` and `ctime`. The POSIX service also updates the marks after the last mapping is removed, including on process termination, or after 100 ms have elapsed on the monotonic clock since the write notification. The timer starts on the event. Repeated writes in the same interval are coalesced.

For tmpfs in the 9P profile, updating the marks triggers `Tsetattr`. On exFAT the marks are written when the mapping data is saved. After a temporary error, the service retries the request while the file reference is held. Because DCPU-32 checks permission before comparing `CAS`, an attempt with a mismatched comparison can also mark the file. [POSIX mmap semantics](https://man7.org/linux/man-pages/man3/mmap.3p.html)

Old ELFs with a direct publication call retain the previous copy behavior. To hold the file reference, rebuild the application with the current library.

`posix_madvise(address, length, advice)` accepts `POSIX_MADV_NORMAL`, `RANDOM`, `SEQUENTIAL`, `WILLNEED`, and `DONTNEED`. The microkernel checks all pages of the specified range, including pages with `PROT_NONE` and file pages beyond EOF. The address must be page-aligned. With zero length, the alignment and selector are checked. If the range falls into a gap or overflows the address space, `ENOMEM` is returned. Pages are currently allocated in advance, so the hints leave the pages, access rights, and file data unchanged. The C function returns the error number directly and preserves `errno`. [Rust API](src/vm.rs) · [C ABI](include/sys/mman.h) · [Guest check](src/bin/vm-probe.rs) · [POSIX posix_madvise](https://man7.org/linux/man-pages/man3/posix_madvise.3p.html)

`mlock()` and `munlock()` apply to all pages that intersect the byte range. `mlockall(MCL_CURRENT)` locks current mappings, and `MCL_FUTURE` enables locking of new ones. `munlockall()` removes both settings. The calls are available from [<sys/mman.h>](include/sys/mman.h) and the Rust module `dcpu32_user::vm`. `sysconf()` reports support for both variants.

The guest's available pages are already in RAM. The microkernel stores a lock for each virtual mapping. Two mappings of the same physical page have independent lock state. `fork()` and `exec()` start with a clean lock state. `msync(MS_INVALIDATE)` returns `EBUSY` when intersecting a locked page. For a range with a hole, `mlock()` and `munlock()` return `ENOMEM`, and when attempting to lock pages beyond the end of the file, `mlock()` returns `EAGAIN`. [Microkernel accounting](../kernel/src/dcpu32/memory/anonymous/locks.rs) · [Guest check](tests/memory-lock.c)

<a id="именованная-общая-память-posix"></a>

### POSIX named shared memory

In C, include `<fcntl.h>` and `<sys/mman.h>`. In Rust, use `dcpu32_user::{shm_open, shm_unlink, ftruncate}` and the functions from `dcpu32_user::vm`. The first process creates `shm_open("/example", O_CREAT | O_EXCL | O_RDWR, 0600)` and sets the size via `ftruncate(fd, 4096)`. The second process opens the same name via `shm_open`. Both processes call `mmap` with `MAP_SHARED` and see each other's writes.

The name starts with `/` and contains a single component up to 255 bytes long. The POSIX service checks the owner, mode, and `umask`. Creation with `O_CREAT | O_EXCL` is atomic. Each obtained descriptor has `FD_CLOEXEC`. `shm_unlink` immediately frees the name for a new object. Descriptors and mappings of the old object retain its pages until the last reference is removed. A worker pthread can unlink the name and create a new object under it while another thread is using a mapping of the previous one.

In the boot 9P profile, the service mounts the `shm` export on first access. It uses the same tmpfs pool as `/tmp`, with a shared limit of 16 files and 64 KiB per file. Export names are available through the shared memory API. Regular `/tmp` paths have their own root. Objects are stored in RAM until reboot. `sysconf(_SC_SHARED_MEMORY_OBJECTS)` returns the support version.

`make -C os check` runs the guest check in both profiles. [Guest test](src/bin/probes/named_memory.rs) · [POSIX shm_open](https://pubs.opengroup.org/onlinepubs/9699919799/functions/shm_open.html) · [POSIX shm_unlink](https://pubs.opengroup.org/onlinepubs/9699919799/functions/shm_unlink.html)

<a id="безымянные-семафоры-posix"></a>

### POSIX unnamed semaphores

In Rust, create `Semaphore::new(0)` from `dcpu32_user::semaphore`. One process calls `wait()`, the other calls `post()`. In C, include `<semaphore.h>` and initialize `sem_t` via `sem_init`. For inter-process exchange, place the semaphore in a writable `MAP_SHARED` mapping and pass a nonzero `pshared` in C. Initialize the object once before it is used by other processes.

`sem_trywait` returns `EAGAIN` when the value is zero. `sem_timedwait` accepts an absolute deadline according to `CLOCK_REALTIME`, and `sem_clockwait` also supports `CLOCK_MONOTONIC`. If a valid deadline falls outside the microkernel clock range, the wait uses the last representable instant. Deadline expiry yields `ETIMEDOUT`, an intercepted signal during the wait yields `EINTR`. `sem_wait`, `sem_timedwait`, and `sem_clockwait` check for cancellation before acquiring an available token and can be cancelled in the queue. The counter stores up to `SEM_VALUE_MAX` tokens. Overflow on `sem_post` yields `EOVERFLOW`.

Without contention, the SDK changes the counter via CAS. At zero, the microkernel checks the word and registers a wait in a single trap. Aliases with different virtual addresses use the shared physical address. After the first wait, `sem_post` passes the token to the selected waiter in the trap or increments the counter if the queue is empty. The microkernel takes into account the current priority of `SCHED_FIFO` and `SCHED_RR`, and on equal priority chooses the one that has waited longer. The guest test creates a shared mapping via `shm_open`, including the boot 9P profile. [Rust SDK](src/semaphore.rs) · [Microkernel](../kernel/src/scheduler/word_wait.rs) · [Guest test](src/bin/semaphore-probe.rs) · [POSIX sem_post](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sem_post.html)

<a id="именованные-семафоры-posix"></a>

### POSIX named semaphores

On a repeated `sem_open` from different pthreads of the same process, the library returns the same address and accounts for each open reference. After `sem_unlink`, creating under the same name yields a separate semaphore. Open references still control the counter of the old object. [Guest check](src/bin/probes/named_semaphores.rs)

The first process creates `NamedSemaphore::open(b"/ready", O_CREAT | O_EXCL, 0o600, 0)`, the second opens `NamedSemaphore::open(b"/ready", 0, 0, 0)`. One calls `wait()`, the other calls `post()`. Rust releases the reference when the value is dropped. C provides `sem_open`, `sem_close`, `sem_unlink`, and `SEM_FAILED` via `<semaphore.h>`. [Rust API](src/semaphore/named.rs) · [C API](include/semaphore.h)

Repeated opens of the same object return the same address in the process and require a corresponding number of closes. `fork` inherits open references. `sem_unlink` immediately frees the name, and open references continue to work with the old counter. A new creation under the same name gets a separate object. The owner and mode take into account the effective identifiers and `umask`. Creation with `O_CREAT | O_EXCL` is atomic between processes, and a failure of the first mapping rolls back the creation.

The name starts with `/` and contains a single component up to 255 bytes. The `sem` export reserves one backing page per semaphore, with room for 256 objects independently of the files in `shm` and `/tmp`. `sysconf(_SC_SEM_NSEMS_MAX)` reports 256, and `_SC_SEM_VALUE_MAX` reports the counter limit. Binaries linked with an earlier C library retain their original per-process limit of 16 or 32. [Route via 9P](../9p.md#загрузочное-пространство-имён) · [Guest test](src/bin/probes/named_semaphores.rs)

<a id="динамическая-память"></a>

### Dynamic memory

`<stdlib.h>` provides `malloc`, `calloc`, `realloc`, `reallocarray`, `aligned_alloc`, `posix_memalign`, and `free`. A failed `realloc` preserves the previous block. A successful zero-size allocation returns a pointer that can be passed to `free`. Freed adjacent blocks are coalesced. One free region up to 16 KiB is kept for repeated small allocations; the remaining fully freed regions are returned to the kernel.

A guest Rust `no_std` binary can use `alloc` by declaring `#[global_allocator] static HEAP: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;`. Threads of one process use the shared C and Rust heap. During a normal `fork`, libc waits for the current heap operation to complete and holds the mutex while copying the address space. Registered `pthread_atfork` handlers can allocate and free memory. [Allocator](src/allocator.rs) · [Guest example with Vec](src/bin/heap-probe.rs)

`asprintf` allocates the resulting string, while `getline` and `getdelim` grow the buffer passed by the calling code. For the first read, pass the addresses of the variables `char *line = 0` and `size_t capacity = 0`. Free the resulting buffer via `free(line)`. The return of `getline` and `getdelim` includes the read delimiter; the length `asprintf` excludes the terminating zero. [stdio header](include/stdio.h) · [Reading records](src/ffi/stdio/line.rs) · [Formatting with allocation](src/ffi/stdio/print.rs)

<a id="потоки-каталогов-в-c"></a>

### Directory streams in C

Call `opendir("/tmp")`, read records via `readdir`, and finish by calling `closedir`. Before reading, set `errno = 0` to distinguish the end of the directory from an error. `fdopendir` accepts an open descriptor from its current position, and on success transfers ownership to the stream. `dirfd` allows obtaining this descriptor, for example for a relative `openat`.

The stream reads records in batches through the POSIX service, which in the 9P profile sends `Treaddir`. In tmpfs, an actual directory read updates `atime`, including when reaching the end without returning records. Returning a record from the buffer `DIR` preserves the mark. The service passes the directory position to the library as an opaque 64-bit value. The XSI calls `telldir` and `seekdir` preserve the position within the same stream until the first `rewinddir`, which resets the buffer. C applications can filter records with `scandir` and sort them with `alphasort` in the active `LC_COLLATE` locale. After `scandir`, free each record via `free`, then the vector itself. [Header](include/dirent.h) · [Streams](src/ffi/directory.rs) · [Guest test](src/bin/directory-probe.rs)

<a id="канонический-путь"></a>

### Canonical path

In a worker pthread, `realpath` resolves a relative path from the process's shared working directory. Mode `realpath -E` allows a missing last component and checks the search permission on parent directories. [Guest check](src/bin/semaphore-probe.rs)

In C, call `realpath("link/../file", NULL)` and free the result via `free`, or pass your own array of length `PATH_MAX` from `<limits.h>`. In Rust, pass a buffer to `dcpu32_user::realpath`. With a short buffer, the function returns `ERANGE`. On success, the slice contains the name without the terminating zero.

The POSIX service resolves components from the working directory or root, checks search permission before processing `..`, and expands links through the file layer, including 9P. The final entry must exist, and a trailing slash requires a directory. The result is returned in a single IPC exchange without changing the working directory. [Rust client](src/client.rs) · [Service](src/server.rs) · [Name traversal](src/pathname.rs) · [Guest test](src/bin/directory-probe.rs)

`PATH_MAX` equals 1024 bytes including the terminating zero. In `/tmp`, component names hold up to 255 bytes. When renaming a directory, component names are checked. If a descendant's full path becomes longer than `PATH_MAX`, it can be accessed via a directory descriptor. `getcwd` still returns an error if the full path does not fit in the available buffer. [Guest test](src/bin/tmpfs-probe.rs)

<a id="окружение-процесса-в-c"></a>

### Process environment in C

`setenv("PATH", "/bin:/usr/bin", 1)` copies the string into the current environment. A zero in the third argument preserves the previous value if the variable is already set. `unsetenv` removes the name, and `putenv` includes the passed string of the form `NAME=value` in the vector `environ`. It must remain accessible until removed or replaced. Changing its bytes immediately changes the environment. The `putenv` variant with a single name removes the variable.

Pointers from `getenv` may become invalid on the next environment change. If the application assigns its own vector to `environ`, pass an array of pointers with a terminating `NULL` and allow libc to change its elements. `execv` and `execvp` pass the current `environ` to the new program. `posix_spawnp` searches for the executable file using the current `PATH`, and the new program's environment is taken from an explicit `envp`. The limit on the total size of arguments and environment is applied when starting the new program. [Header](include/stdlib.h) · [Implementation](src/ffi/environment.rs) · [Guest check](src/bin/exec-search-probe.rs)

`secure_getenv` returns a value if, at image startup, the real and effective UIDs matched and the real and effective GIDs matched. The POSIX service remembers the result after a successful `execve` or `fexecve`, and `fork` inherits it. For example, a program launched with set-ID continues to receive `NULL` after dropping privileges. If the service cannot be queried, the function also returns `NULL`, preserving `errno`. [Identifier snapshot](src/credentials.rs) · [Guest check](src/bin/exec-target.rs) · [POSIX secure_getenv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/secure_getenv.html)

<a id="идентификация-системы"></a>

### System identification

In Rust, call `dcpu32_user::utsname::uname()` and read `machine()` or another field of the result. In C, include `<sys/utsname.h>` and pass the address of `struct utsname` to `uname()`. On success, the C function returns 0 and preserves `errno`. All five fields contain NUL-terminated strings.

The data belongs to the running microkernel. `sysname` equals `DCPU-32`, `machine` equals `dcpu32`, and `nodename` currently has the fixed name `dcpu32`. The `release` field contains a major.minor pair, the `version` field contains the full kernel package version. [Rust API](src/utsname.rs) · [C header](include/sys/utsname.h) · [Microkernel ABI](../README.md#abi-загрузочного-образа) · [POSIX uname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/uname.html)

`gethostname` returns the node name from the same source as `uname`. In C, include `<unistd.h>`; in Rust, call `dcpu32_user::utsname::gethostname(&mut buffer)`. A short buffer receives the initial bytes of the name, and NUL is written only if there is room after the name. A zero size leaves the buffer untouched. For a buffer with guaranteed termination, allocate `HOST_NAME_MAX + 1` bytes. The limit is available via `sysconf(_SC_HOST_NAME_MAX)`. [POSIX gethostname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/gethostname.html) · [Guest check](src/bin/file-probe.rs)

`gethostid()` returns a 32-bit guest identifier. For your own ID, add a regular file `/etc/hostid` with four little-endian bytes to the root of the image. The file must be owned by UID 0 and be protected from writing by the group and other users. If no suitable file is present, the ID is computed from the node name using FNV-1a. In Rust, the call `dcpu32_user::utsname::gethostid()` returns `u32`. [Implementation](src/utsname.rs) · [POSIX gethostid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/gethostid.html)

<a id="пределы-системы"></a>

### System limits

In C, include `<unistd.h>` and call `sysconf(_SC_OPEN_MAX)`. In Rust, use `dcpu32_user::config::sysconf(SC_OPEN_MAX)`, importing `SC_OPEN_MAX` from the same module. In both cases, the soft limit of file descriptors of the current process is returned. A known parameter without an available value, for example `_SC_V8_LP64_OFF64`, yields `-1` while preserving `errno` or `Ok(None)` in Rust. An unknown number yields `EINVAL`. [C header](include/unistd.h) · [Implementation](src/config.rs) · [POSIX sysconf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sysconf.html)

`getrlimit(RLIMIT_NOFILE, &limit)` and `setrlimit(RLIMIT_NOFILE, &limit)` in C use `<sys/resource.h>`. In Rust they are available in `dcpu32_user::resource`. The soft limit defines the range of numbers issued from zero up to but excluding the limit. When the limit is lowered, already open descriptors continue to work. The initial value of both limits is 32. The hard limit can be raised by a process with effective UID 0 within the capacity of the table. A child process inherits both values on `fork`, and `exec` preserves them. The POSIX service applies the rules in both file profiles. [Descriptor table](src/descriptors.rs) · [Guest test](src/bin/file-probe.rs)

`RLIMIT_CPU` limits the sum of user and system time in seconds. The initial value of both limits is `RLIM_INFINITY`. When the soft limit is reached, the kernel queues `SIGXCPU` once for the set value. When the hard limit is reached, the kernel queues `SIGKILL`, which is delivered first if both limits are reached within one quantum. Lowering the limit takes already used time into account. `fork` inherits the limits and starts the child's time count from zero, `exec` preserves the limits and the accumulated time. [Guest test](src/bin/clock-probe.rs)

`RLIMIT_FSIZE` limits the size of a regular file in bytes. By default both limits are `RLIM_INFINITY`. `write`, `pwrite` and `writev` write the portion of data that fits within the soft limit. If not a single byte of a nonzero write fits, the POSIX service returns `EFBIG` and sends `SIGXFSZ`. `truncate(path, length)` and `ftruncate(fd, length)`, when the limit is exceeded, return the same error and preserve the previous size and offsets. The limits are inherited on `fork` and preserved on `exec`. [Guest test](src/bin/probes/file_size.rs) · [POSIX getrlimit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getrlimit.html) · [POSIX truncate](https://pubs.opengroup.org/onlinepubs/9799919799/functions/truncate.html)

`RLIMIT_AS` limits the address space in bytes. The kernel accounts for mapped user pages, including the program image, the stack, and mappings with `PROT_NONE`. When the soft limit is exceeded, a growing `mmap` and the allocation of new pages in `malloc` return `ENOMEM`. Lowering the limit preserves mappings, and replacing pages via `MAP_FIXED` consumes only the increase. `fork` inherits the limits. On `exec` the kernel checks the size of the new image in full, including the initial stack and arguments. A failed `exec` preserves the old address space. [Guest test](src/bin/vm-probe.rs) · [POSIX getrlimit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getrlimit.html)

`_SC_ARG_MAX` returns 5128 bytes according to the accounting rules in the section [Program replacement](#замена-программы). `_SC_CHILD_MAX` returns 25. On `fork` the kernel counts processes with the same real UID, including the parent and children whose status is still awaiting `waitpid`. System services occupy slots in the shared table of 32 tasks. Reaching the limit when creating a process yields `EAGAIN`. The requests `_SC_VERSION` and `_SC_XOPEN_VERSION` currently return `-1`. [Guest argument check](src/bin/exec-search-probe.rs) · [Guest descriptor check](src/bin/file-probe.rs) · [POSIX limits.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/limits.h.html)

`sysconf(_SC_SPAWN)` and `sysconf(_SC_MESSAGE_PASSING)` return `202405`. `sysconf(_SC_MQ_PRIO_MAX)` returns 32, so valid message priorities range from 0 to 31. The same values are available through `getconf`.

`dcpu32_user::config::confstr(CS_PATH)` returns `/bin:/usr/bin`, the same path is used when searching for a program via `execvp` and `posix_spawnp` without a specified `PATH`. The C call `confstr(_CS_PATH, NULL, 0)` returns the length including the terminating NUL. With a short buffer, the result is truncated and terminated with NUL, while the returned length remains full. Compilation flag selectors that are not yet in the guest profile return 0 while preserving `errno`. An unknown selector yields `EINVAL`. [C declarations](include/unistd.h) · [POSIX confstr](https://pubs.opengroup.org/onlinepubs/9799919799/functions/confstr.html)

<a id="ограничения-пути-и-дескриптора"></a>

### Path and descriptor limits

In a working pthread, `pathconf`, `fpathconf`, `statvfs` and `fstatvfs` are available. For example, a thread can learn the name limit from a directory descriptor and check when a volume has freed space after an open file was deleted. [Guest check](src/bin/semaphore-probe.rs)

In Rust use `dcpu32_user::config::{pathconf, fpathconf}`, in C — `<unistd.h>`. The POSIX service resolves the path with the permissions of the calling process or uses the object of the open descriptor. `NAME_MAX` is taken from the limits of the local volume or from `Tstatfs` on the 9P server. For example, `pathconf("/tmp", _PC_NAME_MAX)` returns 255. `PIPE_BUF` is available for a pipe, FIFO and directory. `MAX_CANON`, `MAX_INPUT` and `VDISABLE` are available through the console descriptor.

`getconf TEXTDOMAIN_MAX каталог` and the request `_PC_TEXTDOMAIN_MAX` return the maximum length of a domain name `gettext` in bytes. The service subtracts the length of the suffix `.mo` from `NAME_MAX` of the directory. On tmpfs the limit is 252 bytes, on USTAR — 97. [POSIX.1-2024 limits.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/limits.h.html)

`getconf POSIX_ALLOC_SIZE_MIN файл` and the request `_PC_ALLOC_SIZE_MIN` return the allocation granularity of regular file data. On tmpfs this is 65536 bytes, in USTAR — 512 bytes, on exFAT — the cluster size that the server publishes via `Tstatfs`. The request also works with a descriptor opened for reading. [POSIX.1-2024 pathconf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fpathconf.html)

For a regular file, `_PC_REC_MIN_XFER_SIZE` and `_PC_REC_INCR_XFER_SIZE` return the granularity of the volume, limited by the buffer size of a single POSIX request. `_PC_REC_MAX_XFER_SIZE` returns the largest multiple of the step that fits in that buffer. `_PC_REC_XFER_ALIGN` recommends page alignment so that the buffer of a full request fits within a single page. For example, `getconf POSIX_REC_MAX_XFER_SIZE файл` returns 4096 bytes on tmpfs and USTAR. [POSIX.1-2024 limits.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/limits.h.html)

The selectors `_PC_PATH_MAX`, `_PC_CHOWN_RESTRICTED`, `_PC_NO_TRUNC` and `_PC_2_SYMLINKS` describe the rules of the POSIX service. The request `_PC_ASYNC_IO` for an unsupported option returns `Ok(None)` in Rust and `-1` without modifying `errno` in C. An unknown selector or a request not applicable to the object type returns `EINVAL`.

`getconf SYMLINK_MAX /tmp` shows the limit of the link target in bytes without NUL. `LINK_MAX` for a tmpfs directory takes into account the number of possible child directories, and for a regular file is limited by the number of entries on the volume. USTAR returns 1. For exFAT and TexFAT, `pathconf` and `fpathconf` return the shared hard link limit 2 147 483 647. The file server returns `EMLINK` when adding a link would exceed this limit.

`FILESIZEBITS` reports the signed bit width for the file limit. For tmpfs this is 18 bits and a maximum of 65536 bytes. For exFAT the bit width is calculated from the upper bound set by the number of clusters on the volume. `_POSIX_TIMESTAMP_RESOLUTION` returns nanoseconds. For tmpfs this is 1, for USTAR — 1000000000, for exFAT — 2000000000 based on the coarsest access timestamp. These values reflect the bounds of the current volumes, including cases that go beyond POSIX requirements. [Request handling](src/config/path.rs) · [Guest checks](src/bin/file-probe.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fpathconf.html)

<a id="приоритет-процессов"></a>

## Process priority

`sched_yield()` from `<sched.h>` voluntarily yields the processor to the next ready task. If there are no other ready tasks, the call returns immediately. In Rust use `dcpu32_user::process::sched_yield`. The delay is not queued in the timer. [Guest check](src/bin/fork-probe.rs) · [POSIX sched_yield](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sched_yield.html)

`getpriority` and `setpriority` are available in C via `<sys/resource.h>`, and `nice` via `<unistd.h>`. In Rust all three functions are in `dcpu32_user::resource`. The selectors `PRIO_PROCESS`, `PRIO_PGRP` and `PRIO_USER` select the process, group or effective UID. The identifier 0 means the current process, its group or its effective UID. For multiple processes, `getpriority` returns the lowest nice value. In C, zero out `errno` before `getpriority` or `nice` to distinguish a successful result of `-1` from an error. [POSIX getpriority](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getpriority.html) · [POSIX nice](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nice.html)

The nice value starts at 0 and is bounded by the range from −20 to 19. A smaller number gives a longer quantum. A process with effective UID 0 can decrease nice, while an ordinary process can increase it for targets whose effective UID matches its real or effective UID. `fork` inherits nice, `exec` preserves it. The quantum is from 2400 to 18000 µs, and the nearest timer deadline may shorten it. [Process selection rules](../kernel/src/scheduler/process.rs) · [Quantum calculation](../kernel/src/scheduler/clock.rs) · [Guest test](src/bin/clock-probe.rs)

The DCPU-32 extension `resource::adjust_priority` supports `renice`. It accepts explicit identifiers, including UID 0, and adds the amount to the current nice of each process. For an ordinary caller, its real or saved UID must match the saved UID of the target process. The kernel checks permissions on all selected processes before the first change. [renice command](../programs/README.md#измерение-времени-команды) · [Kernel ABI](../README.md)

<a id="состояние-процессов"></a>

## Process state

`dcpu32_user::process::snapshot(&mut rows)` returns a snapshot of active and terminated but not yet reaped processes. The kernel returns up to 32 entries. A process with effective UID 0 sees all POSIX processes. In other cases, the effective UID of the observer must match the real or effective UID of the observed process. Service tasks with dedicated IPC addresses are not included in the POSIX process list.

`comm` stores up to 32 bytes from `argv[0]` of the last successful `exec`. `fork` inherits the name, and when booting from an image the name of the input ELF file is used. The snapshot contains the process, group and session identifiers, real and effective UIDs and GIDs, state, controlling terminal flag, nice, lifetime and CPU time. The POSIX service passes the credentials when confirming the call. On `exec` the kernel publishes them together with the process image. The buffer is checked before the first write. [Entry ABI](../abi/src/process.rs) · [Snapshot rules](../kernel/src/scheduler/process.rs) · [ps utility](../programs/src/bin/ps.rs)

`dcpu32_user::process::snapshot_with_memory(&mut rows)` additionally fills in `virtual_kib`. The size in KiB includes all mapped user pages, including pages with `PROT_NONE`. For a process without an address space after termination, the size is zero. An ordinary `snapshot` skips the page table walk. [Kernel accounting](../kernel/src/dcpu32/memory.rs) · [Guest test](src/bin/vm-probe.rs)

`dcpu32_user::process::snapshot_with_start_time(&mut rows)` returns `started_realtime_us` in microseconds from the Unix epoch. The kernel records this time when booting the initial tasks and on `fork`. Subsequent `exec` and system clock adjustments preserve the timestamp. The start time format skips the page table walk.

`dcpu32_user::process::snapshot_long(&mut rows)` returns the creation time, memory size and `detail` with flags and a wait category. The long entry contains 96 bytes of the start time format, then a 32-bit virtual memory size in KiB, a flags byte, a category byte and two zero bytes. `WaitChannel` distinguishes IPC, a deferred service reply, UART, termination or state change of a child process, timer, signal and job stop. [Codes and flags](../abi/src/process.rs)

<a id="дескрипторы-и-исполняемый-образ-в-procfs"></a>

### Descriptors and executable image in procfs

`/proc/self/fd` lists the occupied descriptors of the calling thread. `readlink` shows the file name and the suffix ` (deleted)` after deletion. `open` re-checks access rights to the object. For a regular file it creates a new open description with its own position. `/proc/<pid>/exe` appears after a successful `execve` or `fexecve` and holds the executable file. Images loaded directly into memory at emulator startup get a reference after the first `exec` from the file system. The guest script is launched with the command `make -C os linux-proc-check`. [POSIX service](src/server/proc_links.rs) · [Guest check](src/bin/linux-proc-probe.rs)

<a id="маршруты-через-af_netlink"></a>

### Routes via AF_NETLINK

The application opens `socket(AF_NETLINK, SOCK_RAW, NETLINK_ROUTE)`, sends a request to the kernel address with `nl_pid = 0` and reads the reply via `recvfrom`. `SOCK_DGRAM` is also available. The requests `RTM_GETLINK`, `RTM_GETADDR` and `RTM_GETROUTE` with `NLM_F_DUMP` list the Ethernet interface, its IPv4/IPv6 addresses and routes. The final message of a multipart reply has type `NLMSG_DONE`. To request a route to a specific address, pass `RTA_DST`.

The POSIX service checks `CAP_NET_ADMIN` of the calling thread when changing a route or address. The network server applies `RTM_NEWADDR`, `RTM_DELADDR`, `RTM_NEWROUTE` and `RTM_DELROUTE` to the working smoltcp tables. The result of a change with the `NLM_F_ACK` flag arrives in a `NLMSG_ERROR` message with a zero code on success and a negative errno on error.

The profile supports the main routing table, unicast routes via a reachable gateway and one request per datagram. Changing the set of addresses with an active TCP listener returns `EBUSY`; changing the prefix length of an already assigned address is available. Netlink's own multicast groups are not yet available. The guest example is launched with the command `make -C os linux-netlink-check`. [Guest code](../net/examples/network-route-probe.rs) · [Handler in the network server](../net/src/ninep/route.rs)
