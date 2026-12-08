#![no_std]
#![no_main]

use dcpu32_user::{
    close, dup, dup2, fcntl, lseek, open, pread, read, tcgetattr, write, EBADF, FD_CLOFORK, F_GETFD,
    F_GETFL, F_SETFL, O_CLOFORK, O_NONBLOCK, O_RDONLY, O_WRONLY, SEEK_CUR, SEEK_END, SEEK_SET,
};

#[repr(align(4096))]
struct PageBuffer([u8; 3 * 4096]);

static mut DESTINATION: PageBuffer = PageBuffer([0; 3 * 4096]);

dcpu32_user::entry!(run);

fn require(condition: bool) {
    assert!(condition, "file probe");
}

fn check_bulk_read(fd: i32) {
    use dcpu32_os_abi::{CALL_WRITE_BUFFER, SERVER_PID};
    const READ_BUFFER_OP: u32 = 20;
    const EFAULT: u32 = 14;
    const EINVAL: u32 = 22;
    for (call, addr, expected) in [
        (1, 0x7fff_0000, EINVAL),
        (CALL_WRITE_BUFFER, 0xffff_3000, EFAULT),
        (CALL_WRITE_BUFFER, 0x7fff_fff8, EFAULT),
    ] {
        let reply = unsafe { dcpu32_guest::syscall(call, SERVER_PID, [READ_BUFFER_OP, fd as u32, addr, 16]) };
        require(reply.status == 0 && reply.words[0] == expected);
        require(lseek(fd, 0, SEEK_CUR) == Ok(508));
    }
    let ptr = core::ptr::addr_of_mut!(DESTINATION);
    let array = unsafe { &mut (*ptr).0 };
    let around = &mut array[4090..4108];
    around.fill(0xa5);
    require(read(fd, &mut around[1..17]) == Ok(12));
    require(&around[1..13] == b"--xyz12345Z!" && around[0] == 0xa5 && around[13..] == [0xa5; 5]);
    require(lseek(fd, 0, SEEK_CUR) == Ok(520));
}

fn check_read_larger_than_one_grant() {
    const FILE_LEN: usize = 8201;
    let fd = open(b"/bulk.bin", O_RDONLY).unwrap();
    let ptr = core::ptr::addr_of_mut!(DESTINATION);
    let array = unsafe { &mut (*ptr).0 };
    let data = &mut array[10..9010];
    data[FILE_LEN..].fill(0xa5);
    require(pread(fd, data, 0) == Ok(FILE_LEN));
    require(data[..FILE_LEN].iter().enumerate().all(|(i, &byte)| byte == i as u8));
    require(data[FILE_LEN..].iter().all(|&byte| byte == 0xa5));
    require(lseek(fd, 0, SEEK_CUR) == Ok(0));
    require(read(fd, data) == Ok(FILE_LEN));
    require(data[..FILE_LEN].iter().enumerate().all(|(i, &byte)| byte == i as u8));
    require(data[FILE_LEN..].iter().all(|&byte| byte == 0xa5));
    require(read(fd, data) == Ok(0));
    require(lseek(fd, 0, SEEK_CUR) == Ok(FILE_LEN as i64));
    require(close(fd) == Ok(()));
}

fn check_metadata(fd: i32, path: &[u8]) {
    use dcpu32_user::config::{sysconf, SC_OPEN_MAX};
    use dcpu32_user::stat::{S_IFCHR, S_IFDIR, S_IFIFO, S_IFMT, S_IFREG};
    use dcpu32_user::{fstat, pipe, stat, EMFILE, ENOENT};
    let regular = stat(path).unwrap();
    assert_eq!(fstat(fd), Ok(regular));
    assert_eq!(regular.st_mode, S_IFREG | 0o640);
    assert_eq!(regular.st_size, 520);
    assert_eq!(regular.st_blocks, 2);
    assert_eq!((regular.st_uid, regular.st_gid), (123, 456));
    assert_eq!(regular.st_mtim.tv_sec, 4_400_000_123);
    assert_eq!(regular.st_mtim.tv_nsec, 0);
    assert_eq!(stat(b"").unwrap_err(), ENOENT);
    assert_eq!(stat(b"/docs/missing").unwrap_err(), ENOENT);
    assert_eq!(stat(b"/docs/first-note.txt/").unwrap_err(), 20);
    let root = stat(b"/").unwrap();
    assert_eq!(stat(b"/docs/.."), Ok(root));
    assert_eq!(root.st_mode & S_IFMT, S_IFDIR);
    let directory = stat(b"/docs/").unwrap();
    assert_eq!(stat(b"/docs/."), Ok(directory));
    assert_eq!(directory.st_mode, S_IFDIR | 0o750);
    assert_ne!(directory.st_ino, root.st_ino);
    assert_ne!(directory.st_ino, regular.st_ino);
    assert_eq!(fstat(0).unwrap().st_mode & S_IFMT, S_IFCHR);
    let (input, output) = pipe().unwrap();
    let fifo = fstat(input).unwrap();
    assert_eq!(fifo.st_mode & S_IFMT, S_IFIFO);
    assert_eq!(fstat(output), Ok(fifo));
    close(input).unwrap();
    close(output).unwrap();

    let limit = sysconf(SC_OPEN_MAX).unwrap().unwrap();
    for alias in fd + 1..limit {
        assert_eq!(dup(fd), Ok(alias));
    }
    assert_eq!(open(path, O_RDONLY), Err(EMFILE));
    assert_eq!(stat(path), Ok(regular));
    assert_eq!(fstat(fd + 1), Ok(regular));
    for alias in fd + 1..limit {
        close(alias).unwrap();
    }
    assert_eq!(fstat(-1), Err(EBADF));
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(0));
}

fn check_seek_regions(fd: i32) {
    use dcpu32_user::{
        ffi, fstat, ftruncate, open_mode, pipe, unlink, EINVAL, ENXIO, ESPIPE, O_CREAT, O_EXCL,
        O_RDONLY, O_RDWR, SEEK_DATA, SEEK_HOLE,
    };

    let size = fstat(fd).unwrap().st_size;
    let alias = dup(fd).unwrap();
    assert_eq!(lseek(fd, 7, SEEK_DATA), Ok(7));
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(7));
    assert_eq!(ffi::lseek(alias, 0, SEEK_HOLE as i32), size);
    for mode in [SEEK_DATA, SEEK_HOLE] {
        assert_eq!(lseek(fd, size, mode), Err(ENXIO));
        assert_eq!(lseek(fd, size + 8, mode), Err(ENXIO));
        assert_eq!(lseek(fd, -1, mode), Err(EINVAL));
        assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(size));
    }
    assert_eq!(lseek(fd, 0, SEEK_SET), Ok(0));
    close(alias).unwrap();

    let path = b"/tmp/seek-regions";
    let temporary = open_mode(path, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    assert_eq!(lseek(temporary, 0, SEEK_HOLE), Err(ENXIO));
    ftruncate(temporary, 1024).unwrap();
    assert_eq!(lseek(temporary, 1023, SEEK_DATA), Ok(1023));
    assert_eq!(lseek(temporary, 0, SEEK_HOLE), Ok(1024));
    assert_eq!(fstat(temporary).unwrap().st_size, 1024);
    let duplicate = dup(temporary).unwrap();
    let independent = open_mode(path, O_RDONLY, 0).unwrap();
    unlink(path).unwrap();
    assert_eq!(fstat(independent).unwrap().st_nlink, 0);
    ftruncate(temporary, 16).unwrap();
    assert_eq!(lseek(duplicate, 0, SEEK_CUR), Ok(1024));
    assert_eq!(lseek(duplicate, 16, SEEK_DATA), Err(ENXIO));
    assert_eq!(lseek(duplicate, 0, SEEK_CUR), Ok(1024));
    assert_eq!(lseek(independent, 15, SEEK_DATA), Ok(15));
    assert_eq!(lseek(independent, 0, SEEK_HOLE), Ok(16));
    assert_eq!(lseek(temporary, 0, SEEK_CUR), Ok(1024));
    for descriptor in [temporary, duplicate, independent] {
        close(descriptor).unwrap();
    }

    let (reader, writer) = pipe().unwrap();
    assert_eq!(lseek(reader, 0, SEEK_HOLE), Err(ESPIPE));
    close(reader).unwrap();
    close(writer).unwrap();
}

fn check_pinned_io() {
    use dcpu32_user::{
        file_io::FileIoPin, lock::{fcntl_lock, Flock, F_SETLK, F_WRLCK},
        open_mode, unlink, EAGAIN, EBADF, O_APPEND, O_CREAT, O_EXCL, O_RDWR,
    };

    let path = b"/tmp/io-pin";
    let next = b"/tmp/io-pin-new";
    let fd = open_mode(path, O_CREAT | O_EXCL | O_RDWR | O_APPEND, 0o600).unwrap();
    let pin = FileIoPin::from_fd(fd).unwrap();
    let mut lock = Flock {
        l_type: F_WRLCK, l_whence: SEEK_SET as i16, l_start: 0, l_len: 0, l_pid: 0,
    };
    require(fcntl_lock(fd, F_SETLK, &mut lock) == Ok(()));
    drop(FileIoPin::from_fd(fd).unwrap());
    require(pin.write_at(b"abc", 100) == Ok(3));

    let child = dcpu32_user::fork().unwrap();
    if child == 0 {
        require(pin.read_at(&mut [0; 1], 0) == Err(EBADF));
        require(fcntl_lock(fd, F_SETLK, &mut lock) == Err(EAGAIN));
        let own = FileIoPin::from_fd(fd).unwrap();
        require(pin.read_at(&mut [0; 1], 0) == Err(EBADF));
        require(own.read_at(&mut [0; 1], 0) == Ok(1));
        drop(own);
        dcpu32_user::exit(0);
    }
    require(dcpu32_user::waitpid(child, 0) == Ok((child, 0)));

    require(close(fd) == Ok(()));
    require(unlink(path) == Ok(()));
    let reused = open_mode(next, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    require(fd == reused);

    let data = [b'z'; 5000];
    require(pin.write_at(&data, 0) == Ok(data.len()));
    require(pin.sync(true) == Ok(()));
    let mut result = [0; 5003];
    require(pin.read_at(&mut result, 0) == Ok(result.len()));
    require(&result[..3] == b"abc" && result[3..] == data);
    require(dcpu32_user::fstat(reused).unwrap().st_size == 0);
    drop(pin);
    require(close(reused) == Ok(()));
    require(unlink(next) == Ok(()));
}

fn check_async_io() {
    use dcpu32_user::{
        aio::{self, Operation},
        open_mode,
        signal::{sigaction, sigprocmask, SigAction, SIGUSR1, SIG_SETMASK},
        time::{timer_create, timer_delete, timer_settime, Itimerspec, TimerNotification, Timespec,
            CLOCK_MONOTONIC},
        unlink, EAGAIN, EINTR, EINVAL, O_CREAT, O_EXCL, O_RDWR,
    };

    extern "C" fn interrupt_wait(_: i32) {}

    let path = b"/tmp/async-io";
    let fd = open_mode(path, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    let data = [42; 5000];
    let deadline = Some(Timespec::new(1, 0));
    require(aio::wait(&[0], Some(Timespec::new(0, 1000))) == Err(EAGAIN));
    let mask = sigprocmask(SIG_SETMASK, None).unwrap();
    unsafe {
        aio::submit(1, fd, Operation::Write { buffer: data.as_ptr(), len: data.len(), offset: 7 })
            .unwrap();
        aio::submit(2, fd, Operation::Sync { data_only: true }).unwrap();
    }
    require(sigprocmask(SIG_SETMASK, None) == Ok(mask));
    require(close(fd) == Ok(()));
    aio::wait(&[0, 2], deadline).unwrap();
    require(aio::status(1) == Ok(0));
    require(aio::status(2) == Ok(0));
    let child = dcpu32_user::fork().unwrap();
    if child == 0 {
        require(aio::status(1) == Err(EINVAL));
        dcpu32_user::exit(0);
    }
    require(dcpu32_user::waitpid(child, 0) == Ok((child, 0)));
    require(aio::take(1) == Ok(Ok(data.len())));
    require(aio::take(1) == Err(EINVAL));
    require(aio::take(2) == Ok(Ok(0)));

    let fd = open(path, O_RDONLY).unwrap();
    let mut output = [0; 5007];
    unsafe {
        aio::submit(1, fd, Operation::Read {
            buffer: output.as_mut_ptr(), len: output.len(), offset: 0,
        }).unwrap();
    }
    aio::wait(&[1], deadline).unwrap();
    require(aio::take(1) == Ok(Ok(output.len())));
    require(output[..7] == [0; 7] && output[7..] == data);
    require(close(fd) == Ok(()));
    require(unlink(path) == Ok(()));

    let old = sigaction(SIGUSR1, Some(SigAction::handler(interrupt_wait, 0, 0))).unwrap();
    let timer = timer_create(CLOCK_MONOTONIC, Some(TimerNotification::Signal { number: SIGUSR1, value: 0 }))
        .unwrap();
    // The first signal can be delivered before the wait starts.
    let interval = Timespec::new(0, 50_000_000);
    timer_settime(timer, 0, Itimerspec {
        it_interval: interval,
        it_value: interval,
    }).unwrap();
    let result = aio::wait(&[0], deadline);
    timer_delete(timer).unwrap();
    sigaction(SIGUSR1, Some(old)).unwrap();
    require(result == Err(EINTR));
}

fn check_file_advice(fd: i32) {
    use dcpu32_user::{
        ffi, fstat, mkfifo, open_mode, pipe, posix_fadvise, unlink, EINVAL, ENOENT, ESPIPE, O_CREAT,
        POSIX_FADV_DONTNEED, POSIX_FADV_NOREUSE, POSIX_FADV_NORMAL, POSIX_FADV_RANDOM,
        POSIX_FADV_SEQUENTIAL, POSIX_FADV_WILLNEED,
    };

    let before = fstat(fd).unwrap();
    let alias = dup(fd).unwrap();
    assert_eq!(lseek(alias, 3, SEEK_SET), Ok(3));
    for hint in [
        POSIX_FADV_NORMAL, POSIX_FADV_RANDOM, POSIX_FADV_SEQUENTIAL,
        POSIX_FADV_WILLNEED, POSIX_FADV_DONTNEED, POSIX_FADV_NOREUSE,
    ] {
        assert_eq!(posix_fadvise(fd, 1 << 32, 1 << 33, hint), Ok(()));
    }
    let errno = ffi::__dcpu_errno_location();
    let previous_errno = unsafe { errno.replace(ENOENT as i32) };
    assert_eq!(ffi::posix_fadvise(fd, 0, 0, POSIX_FADV_WILLNEED), 0);
    assert_eq!(ffi::posix_fadvise(fd, 0, -(1i64 << 32), POSIX_FADV_WILLNEED), EINVAL as i32);
    assert_eq!(ffi::posix_fadvise(fd, 0, 0, -1), EINVAL as i32);
    assert_eq!(ffi::posix_fadvise(fd, -1, 0, POSIX_FADV_NORMAL), 0);
    assert_eq!(ffi::posix_fadvise(-1, 0, 0, POSIX_FADV_NORMAL), EBADF as i32);
    assert_eq!(unsafe { errno.replace(previous_errno) }, ENOENT as i32);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(3));
    assert_eq!(fstat(fd), Ok(before));
    assert_eq!(lseek(fd, 0, SEEK_SET), Ok(0));
    close(alias).unwrap();
    assert_eq!(posix_fadvise(alias, 0, 0, POSIX_FADV_NORMAL), Err(EBADF));

    let path = b"/tmp/advice-file";
    let writer = open_mode(path, O_WRONLY | O_CREAT, 0o600).unwrap();
    assert_eq!(posix_fadvise(writer, 0, 0, POSIX_FADV_SEQUENTIAL), Ok(()));
    assert_eq!(fstat(writer).unwrap().st_size, 0);
    close(writer).unwrap();
    unlink(path).unwrap();

    let (reader, writer) = pipe().unwrap();
    let path = b"/tmp/advice-fifo";
    mkfifo(path, 0o600).unwrap();
    let fifo = open(path, O_RDONLY | O_NONBLOCK).unwrap();
    unlink(path).unwrap();
    for stream in [reader, writer, fifo] {
        assert_eq!(posix_fadvise(stream, 0, 0, POSIX_FADV_NORMAL), Err(ESPIPE));
        close(stream).unwrap();
    }
}

fn check_pathconf() {
    use dcpu32_user::config::*;
    use dcpu32_user::{ffi, fstat, ftruncate, futimens, mkfifo, open_mode, openat, pipe, readlink, symlink,
        unlink, EFBIG, EINVAL, ENAMETOOLONG, ENOENT, O_CREAT, O_DIRECTORY, O_RDWR, PATH_MAX, PIPE_BUF};
    use dcpu32_user::stat::Timespec;

    let directory = open(b"/docs", O_RDONLY | O_DIRECTORY).unwrap();
    let child = open(b"/docs/child", O_RDONLY | O_DIRECTORY).unwrap();
    let name = [b'x'; 101];
    let prefix = b"/docs/child/";
    let mut nested = [b'x'; b"/docs/child/".len() + 101];
    nested[..prefix.len()].copy_from_slice(prefix);
    close(open(&nested[..nested.len() - 1], O_RDONLY).unwrap()).unwrap();
    assert_eq!(open(&nested, O_RDONLY), Err(ENAMETOOLONG));
    assert_eq!(open(&name, O_RDONLY), Err(ENAMETOOLONG));
    assert_eq!(openat(child, &name, O_RDONLY, 0), Err(ENAMETOOLONG));
    assert_eq!(open(b"/docs/child/missing", O_RDONLY), Err(ENOENT));
    close(child).unwrap();
    assert_eq!(pathconf(b"/shortcut", PC_NAME_MAX), Ok(Some(100)));
    assert_eq!(fpathconf(directory, PC_NAME_MAX), Ok(Some(100)));
    assert_eq!(pathconf(b"/shortcut", PC_TEXTDOMAIN_MAX), Ok(Some(97)));
    assert_eq!(fpathconf(directory, PC_TEXTDOMAIN_MAX), Ok(Some(97)));
    let sectors = dcpu32_user::fstatvfs(directory).unwrap().f_blocks;
    assert_eq!(fpathconf(directory, PC_LINK_MAX), Ok(Some(sectors as i32)));
    assert_eq!(pathconf(b"/docs", PC_2_SYMLINKS), Ok(Some(0)));
    assert_eq!(fpathconf(directory, PC_2_SYMLINKS), Ok(Some(0)));
    assert_eq!(pathconf(b"/dev", PC_2_SYMLINKS), Ok(Some(0)));
    assert_eq!(symlink(b"first-note.txt", b"/docs/pathconf-link"), Err(dcpu32_user::EROFS));
    assert_eq!(fpathconf(directory, PC_SYMLINK_MAX), Ok(Some(100)));
    assert_eq!(fpathconf(directory, PC_FILESIZEBITS), Ok(Some(37)));
    assert_eq!(fpathconf(directory, PC_TIMESTAMP_RESOLUTION), Ok(Some(1_000_000_000)));
    assert_eq!(fpathconf(directory, PC_ALLOC_SIZE_MIN), Err(EINVAL));
    let archived = open(b"/docs/first-note.txt", O_RDONLY).unwrap();
    assert_eq!(pathconf(b"/docs/first-note.txt", PC_ALLOC_SIZE_MIN), Ok(Some(512)));
    assert_eq!(fpathconf(archived, PC_ALLOC_SIZE_MIN), Ok(Some(512)));
    assert_eq!(pathconf(b"/docs/first-note.txt", PC_PRIO_IO), Ok(None));
    assert_eq!(fpathconf(archived, PC_PRIO_IO), Ok(None));
    assert_eq!(pathconf(b"/docs/first-note.txt", PC_REC_MIN_XFER_SIZE), Ok(Some(512)));
    assert_eq!(fpathconf(archived, PC_REC_INCR_XFER_SIZE), Ok(Some(512)));
    assert_eq!(fpathconf(archived, PC_REC_MAX_XFER_SIZE), Ok(Some(4096)));
    assert_eq!(fpathconf(archived, PC_REC_XFER_ALIGN), Ok(Some(4096)));
    close(archived).unwrap();
    assert_eq!(pathconf(b"/tmp", PC_NAME_MAX), Ok(Some(255)));
    assert_eq!(pathconf(b"/tmp", PC_TEXTDOMAIN_MAX), Ok(Some(252)));
    assert_eq!(pathconf(b"/missing", PC_TEXTDOMAIN_MAX), Err(ENOENT));
    assert_eq!(pathconf(b"/docs/first-note.txt", PC_TEXTDOMAIN_MAX), Err(EINVAL));
    assert_eq!(pathconf(b"/tmp", PC_LINK_MAX), Ok(Some(18)));
    assert_eq!(fpathconf(directory, PC_PATH_MAX), Ok(Some(PATH_MAX as i32)));
    assert_eq!(pathconf(b"/tmp", PC_NO_TRUNC), Ok(Some(1)));
    assert_eq!(pathconf(b"/missing", PC_NAME_MAX), Err(ENOENT));
    assert_eq!(fpathconf(-1, PC_PATH_MAX), Err(EBADF));
    assert_eq!(fpathconf(directory, 999), Err(EINVAL));
    assert_eq!(fpathconf(directory, PC_MAX_CANON), Err(EINVAL));
    assert_eq!(fpathconf(0, PC_MAX_CANON), Ok(Some(256)));
    assert_eq!(fpathconf(0, PC_MAX_INPUT), Ok(Some(1024)));
    assert_eq!(fpathconf(0, PC_VDISABLE), Ok(Some(0)));

    let (reader, writer) = pipe().unwrap();
    assert_eq!(fpathconf(reader, PC_PIPE_BUF), Ok(Some(PIPE_BUF as i32)));
    mkfifo(b"/tmp/pathconf-fifo", 0o600).unwrap();
    assert_eq!(pathconf(b"/tmp/pathconf-fifo", PC_PIPE_BUF), Ok(Some(PIPE_BUF as i32)));
    unlink(b"/tmp/pathconf-fifo").unwrap();

    let errno = ffi::__dcpu_errno_location();
    unsafe { errno.write(ENOENT as i32) };
    assert_eq!(unsafe { ffi::pathconf(c"/docs".as_ptr(), PC_NAME_MAX) }, 100);
    assert_eq!(ffi::fpathconf(directory, PC_TEXTDOMAIN_MAX), 97);
    assert_eq!(unsafe { errno.read() }, ENOENT as i32);
    assert_eq!(ffi::fpathconf(reader, PC_ASYNC_IO), -1);
    assert_eq!(unsafe { errno.read() }, ENOENT as i32);
    assert_eq!(ffi::fpathconf(reader, PC_FALLOC), -1);
    assert_eq!(unsafe { errno.read() }, ENOENT as i32);
    assert_eq!(ffi::fpathconf(directory, PC_PRIO_IO), -1);
    assert_eq!(unsafe { errno.read() }, ENOENT as i32);
    assert_eq!(ffi::fpathconf(reader, 999), -1);
    assert_eq!(unsafe { errno.read() }, EINVAL as i32);

    close(reader).unwrap();
    close(writer).unwrap();
    close(directory).unwrap();

    let path = b"/tmp/pathconf-size";
    let fd = open_mode(path, O_CREAT | O_RDWR, 0o600).unwrap();
    let read_only = open(path, O_RDONLY).unwrap();
    assert_eq!(pathconf(path, PC_FALLOC), Ok(Some(1)));
    assert_eq!(fpathconf(read_only, PC_FALLOC), Ok(Some(1)));
    assert_eq!(pathconf(path, PC_ALLOC_SIZE_MIN), Ok(Some(65536)));
    assert_eq!(fpathconf(read_only, PC_ALLOC_SIZE_MIN), Ok(Some(65536)));
    assert_eq!(pathconf(path, PC_REC_MIN_XFER_SIZE), Ok(Some(4096)));
    assert_eq!(fpathconf(read_only, PC_REC_INCR_XFER_SIZE), Ok(Some(4096)));
    assert_eq!(fpathconf(read_only, PC_REC_MAX_XFER_SIZE), Ok(Some(4096)));
    assert_eq!(fpathconf(read_only, PC_REC_XFER_ALIGN), Ok(Some(4096)));
    assert_eq!(fstat(fd).unwrap().st_size, 0);
    close(read_only).unwrap();
    assert_eq!(pathconf(b"/docs/first-note.txt", PC_FALLOC), Ok(None));
    assert_eq!(pathconf(b"/tmp/pathconf-missing", PC_FALLOC), Err(ENOENT));
    assert_eq!(fpathconf(-1, PC_FALLOC), Err(EBADF));
    assert_eq!(fpathconf(fd, PC_LINK_MAX), Ok(Some(32)));
    assert_eq!(fpathconf(fd, PC_FILESIZEBITS), Ok(Some(18)));
    assert_eq!(ftruncate(fd, 65536), Ok(()));
    assert_eq!(ftruncate(fd, 65537), Err(EFBIG));
    assert_eq!(fpathconf(fd, PC_TIMESTAMP_RESOLUTION), Ok(Some(1)));
    let precise = Timespec::new(100, 123);
    futimens(fd, Some([precise; 2])).unwrap();
    assert_eq!(fstat(fd).unwrap().st_mtim, precise);
    close(fd).unwrap();
    unlink(path).unwrap();

    let path = b"/tmp/pathconf-link";
    let tmp = open(b"/tmp", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(pathconf(b"/tmp", PC_2_SYMLINKS), Ok(Some(1)));
    assert_eq!(fpathconf(tmp, PC_2_SYMLINKS), Ok(Some(1)));
    close(tmp).unwrap();
    let length = pathconf(b"/tmp", PC_SYMLINK_MAX).unwrap().unwrap() as usize;
    let target = [b'x'; PATH_MAX];
    assert_eq!(length, PATH_MAX - 1);
    assert_eq!(symlink(&target, path), Err(dcpu32_user::ENAMETOOLONG));
    symlink(&target[..length], path).unwrap();
    let mut output = [0; PATH_MAX - 1];
    assert_eq!(readlink(path, &mut output), Ok(length));
    assert_eq!(&output[..], &target[..length]);
    unlink(path).unwrap();
}

fn check_login() {
    use dcpu32_user::{
        config::{LOGIN_NAME_MAX, SC_LOGIN_NAME_MAX},
        exit, ffi, fork, login::getlogin, setsid, setuid, waitpid, ENOENT, ENXIO, ERANGE, O_RDWR,
    };

    let expected = b"console-alias";
    let mut buffer = [0xa5; LOGIN_NAME_MAX];
    assert_eq!(ffi::sysconf(SC_LOGIN_NAME_MAX), LOGIN_NAME_MAX as i32);
    assert_eq!(getlogin(&mut buffer), Ok(expected.as_slice()));
    assert_eq!(buffer[expected.len()], 0);

    let errno = ffi::__dcpu_errno_location();
    unsafe { errno.write(ENOENT as i32) };
    buffer.fill(0xa5);
    let output = buffer.as_mut_ptr().cast();
    assert_eq!(unsafe { ffi::getlogin_r(output, expected.len()) }, ERANGE as i32);
    assert_eq!(buffer[0], 0xa5);
    assert_eq!(unsafe { ffi::getlogin_r(output, expected.len() + 1) }, 0);
    assert_eq!(&buffer[..=expected.len()], b"console-alias\0");
    assert_eq!(buffer[expected.len() + 1], 0xa5);
    assert_eq!(unsafe { errno.read() }, ENOENT as i32);
    let name = ffi::getlogin();
    assert!(!name.is_null());
    assert_eq!(unsafe { core::ffi::CStr::from_ptr(name) }.to_bytes(), expected);

    let child = fork().unwrap();
    if child == 0 {
        let null = open(b"/dev/null", O_RDWR).unwrap();
        for fd in 0..=2 {
            assert_eq!(dup2(null, fd), Ok(fd));
        }
        close(null).unwrap();
        setuid(1234).unwrap();
        assert_eq!(getlogin(&mut buffer), Ok(expected.as_slice()));
        setsid().unwrap();
        assert_eq!(getlogin(&mut buffer), Err(ENXIO));
        assert_eq!(unsafe { ffi::getlogin_r(output, buffer.len()) }, ENXIO as i32);
        assert!(ffi::getlogin().is_null());
        assert_eq!(unsafe { errno.read() }, ENXIO as i32);
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}

fn check_hostname() {
    use dcpu32_user::config::{HOST_NAME_MAX, SC_HOST_NAME_MAX};
    use dcpu32_user::ffi;
    use dcpu32_user::utsname::{gethostname, uname};

    let identity = uname().unwrap();
    let name = identity.nodename();
    assert_eq!(name, b"dcpu32");
    assert_eq!(ffi::sysconf(SC_HOST_NAME_MAX), HOST_NAME_MAX as i32);
    let mut buffer = [0xa5; HOST_NAME_MAX + 1];
    let errno = ffi::__dcpu_errno_location();
    unsafe { errno.write(dcpu32_user::ENOENT as i32) };

    assert_eq!(gethostname(&mut buffer[..name.len() + 1]), Ok(()));
    assert_eq!(&buffer[..name.len()], name);
    assert_eq!(buffer[name.len()], 0);
    assert_eq!(buffer[name.len() + 1], 0xa5);

    buffer.fill(0xa5);
    let output = buffer.as_mut_ptr().cast();
    assert_eq!(unsafe { ffi::gethostname(output, 0) }, 0);
    assert_eq!(buffer[0], 0xa5);
    assert_eq!(unsafe { ffi::gethostname(output, 3) }, 0);
    assert_eq!(&buffer[..3], &name[..3]);
    assert_eq!(buffer[3], 0xa5);
    assert_eq!(unsafe { ffi::gethostname(output, name.len()) }, 0);
    assert_eq!(&buffer[..name.len()], name);
    assert_eq!(buffer[name.len()], 0xa5);
    assert_eq!(unsafe { ffi::gethostname(output, name.len() + 1) }, 0);
    assert_eq!(buffer[name.len()], 0);
    assert_eq!(buffer[name.len() + 1], 0xa5);
    assert_eq!(unsafe { errno.read() }, dcpu32_user::ENOENT as i32);
}

fn check_confstr() {
    use dcpu32_user::config::{confstr, confstr_selector, CS_PATH};
    use dcpu32_user::{ffi, EINVAL, ENOENT};
    let value = confstr(CS_PATH).unwrap().unwrap();
    let needed = value.len() + 1;
    let errno = ffi::__dcpu_errno_location();
    unsafe { errno.write(ENOENT as i32) };
    assert_eq!(unsafe { ffi::confstr(CS_PATH, core::ptr::null_mut(), 0) }, needed);
    let mut prefix = [0xa5u8; 6];
    let address = prefix.as_mut_ptr().cast();
    assert_eq!(unsafe { ffi::confstr(CS_PATH, address, 5) }, needed);
    assert_eq!(&prefix, b"/bin\0\xa5");

    let unsupported = confstr_selector(b"POSIX_V8_ILP32_OFFBIG_CFLAGS").unwrap();
    assert_eq!(unsafe { ffi::confstr(unsupported, address, 5) }, 0);
    assert_eq!(&prefix, b"/bin\0\xa5");
    assert_eq!(unsafe { errno.read() }, ENOENT as i32);
    assert_eq!(unsafe { ffi::confstr(999, address, 5) }, 0);
    assert_eq!(unsafe { errno.read() }, EINVAL as i32);
}

fn check_descriptor_limit(fd: i32, path: &[u8]) {
    use dcpu32_user::config::{sysconf, SC_OPEN_MAX};
    use dcpu32_user::poll::{poll, PollFd, POLLIN};
    use dcpu32_user::resource::{getrlimit, setrlimit, Rlimit, RLIM_INFINITY, RLIMIT_NOFILE};
    use dcpu32_user::select::{select, FdSet, Timeval};
    use dcpu32_user::socket::{accept, bind, listen, socket, socketpair, UnixAddress, AF_UNIX, SOCK_STREAM};
    use dcpu32_user::{
        dup3, ffi, fstat, open_mode, pipe, seteuid, stat, unlink, EINVAL, EMFILE, ENOENT, EPERM, F_DUPFD, O_CREAT,
    };

    let saved = getrlimit(RLIMIT_NOFILE).unwrap();
    assert_eq!(saved.rlim_cur, sysconf(SC_OPEN_MAX).unwrap().unwrap() as u32);
    assert_eq!(getrlimit(-1), Err(EINVAL));
    let high = dup2(fd, 12).unwrap();
    let lower = Rlimit { rlim_cur: 5, rlim_max: 10 };
    assert_eq!(unsafe { ffi::setrlimit(RLIMIT_NOFILE, &lower) }, 0);
    let mut observed = saved;
    assert_eq!(unsafe { ffi::getrlimit(RLIMIT_NOFILE, &mut observed) }, 0);
    assert_eq!(observed, lower);
    assert_eq!(ffi::sysconf(SC_OPEN_MAX), 5);
    assert_eq!(fstat(high), fstat(fd));
    assert_eq!(dup2(high, high), Ok(high));
    assert_eq!(dup2(fd, high), Err(EBADF));
    assert_eq!(dup3(fd, high, 0), Err(EBADF));
    assert_eq!(fcntl(fd, F_DUPFD, lower.rlim_cur), Err(EINVAL));
    assert_eq!(poll(&mut [PollFd::new(-1, 0); 6], 0), Err(EINVAL));
    assert_eq!(poll(&mut [PollFd::new(high, POLLIN)], 0), Ok(1));
    let mut readfds = FdSet::new();
    readfds.insert(high);
    let timeout = Timeval { tv_sec: 0, tv_usec: 0 };
    assert_eq!(select(high + 1, Some(&mut readfds), None, None, Some(timeout)), Ok(1));
    assert!(readfds.contains(high));

    assert_eq!(pipe(), Err(EMFILE));
    assert_eq!(socketpair(AF_UNIX, SOCK_STREAM, 0), Err(EMFILE));
    // Both failed allocations leave the one remaining slot available.
    let server = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
    assert_eq!(server, 4);
    let socket_path = b"/tmp/limit-socket";
    bind(server, &UnixAddress::new(socket_path).unwrap()).unwrap();
    listen(server, 1).unwrap();
    assert!(matches!(accept(server), Err(EMFILE)));
    assert_eq!(socket(AF_UNIX, SOCK_STREAM, 0), Err(EMFILE));
    assert_eq!(dup(fd), Err(EMFILE));
    assert_eq!(fcntl(fd, F_DUPFD, 4), Err(EMFILE));
    assert_eq!(open(path, O_RDONLY), Err(EMFILE));
    let absent = b"/tmp/nofile";
    assert_eq!(open_mode(absent, O_CREAT | O_WRONLY, 0o600), Err(EMFILE));
    assert_eq!(stat(absent), Err(ENOENT));
    close(server).unwrap();
    unlink(socket_path).unwrap();
    close(high).unwrap();

    let zero = Rlimit { rlim_cur: 0, ..lower };
    setrlimit(RLIMIT_NOFILE, zero).unwrap();
    assert_eq!(dup(fd), Err(EMFILE));
    assert_eq!(setrlimit(RLIMIT_NOFILE, Rlimit { rlim_cur: 11, ..lower }), Err(EINVAL));
    seteuid(101).unwrap();
    assert_eq!(setrlimit(RLIMIT_NOFILE, saved), Err(EPERM));
    setrlimit(RLIMIT_NOFILE, lower).unwrap();
    seteuid(0).unwrap();
    assert_eq!(setrlimit(RLIMIT_NOFILE, Rlimit { rlim_max: RLIM_INFINITY, ..lower }), Err(EINVAL));
    assert_eq!(getrlimit(RLIMIT_NOFILE), Ok(lower));
    setrlimit(RLIMIT_NOFILE, saved).unwrap();
}

fn check_mount_descriptor_limit(path: &[u8]) {
    use dcpu32_user::{config::{sysconf, SC_OPEN_MAX}, exit, fork, fstat, waitpid, EMFILE, ENFILE};

    let limit = sysconf(SC_OPEN_MAX).unwrap().unwrap();
    let held = open(b"/dev/null", O_RDONLY).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        for fd in 0..limit {
            let _ = close(fd);
        }
        // The parent still holds one open file on the device mount.
        for fd in 0..limit - 1 {
            assert_eq!(open(b"/dev/null", O_RDONLY), Ok(fd));
        }
        assert_eq!(open(b"/dev/null", O_RDONLY), Err(ENFILE));
        for fd in 0..limit - 1 {
            close(fd).unwrap();
        }
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(held).unwrap();

    let child = fork().unwrap();
    if child == 0 {
        for fd in 0..limit {
            let _ = close(fd);
        }
        for path in [b"/dev/null".as_slice(), b"/dev/tty", path] {
            for fd in 0..limit {
                assert_eq!(open(path, O_RDONLY), Ok(fd));
            }
            assert_eq!(open(path, O_RDONLY), Err(EMFILE));
            let highest = limit - 1;
            assert!(fstat(highest).is_ok());
            close(highest).unwrap();
            assert_eq!(open(path, O_RDONLY), Ok(highest));
            for fd in 0..limit {
                close(fd).unwrap();
            }
        }
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}

fn check_directory(path: &[u8], file: i32) {
    use dcpu32_os_abi::SERVER_PID;
    use dcpu32_user::dirent::{DirEntry, DT_DIR, DT_FORCE_TYPE, DT_REG};
    use dcpu32_user::{
        chdir, exit, fchdir, fork, fstat, fstatat, getcwd, mkdirat, openat, read_dir, stat, waitpid,
        O_DIRECTORY,
    };
    const GETDENTS_OP: u32 = 27;
    const ENOTDIR: u32 = 20;
    const EISDIR: u32 = 21;
    const EINVAL: u32 = 22;
    const EROFS: u32 = 30;

    let mut entries = [DirEntry::EMPTY; 4];
    assert_eq!(read_dir(file, &mut entries, 0), Err(ENOTDIR));
    assert_eq!(read_dir(0, &mut entries, 0), Err(ENOTDIR));
    assert_eq!(read_dir(1, &mut entries, 0), Err(EBADF));
    assert_eq!(open(path, O_RDONLY | O_DIRECTORY), Err(ENOTDIR));
    let dir = open(b"/docs/", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(fstat(dir), stat(b"/docs"));
    let relative_file = openat(dir, b"first-note.txt", O_RDONLY, 0).unwrap();
    assert_eq!(fstat(relative_file), fstat(file));
    assert_eq!(fstatat(dir, b"first-note.txt", 0), fstat(file));
    close(relative_file).unwrap();
    assert_eq!(mkdirat(dir, b"new", 0o755), Err(EROFS));
    assert_eq!(read(dir, &mut [0; 1]), Err(EISDIR));
    assert_eq!(read(dir, &mut [0; 16]), Err(EISDIR));
    assert_eq!(read_dir(dir, &mut entries[..0], 0), Err(EINVAL));
    assert_eq!(read_dir(dir, &mut entries, DT_FORCE_TYPE << 1), Err(EINVAL));

    // An ordinary IPC call has no writable grant. The failed delivery must
    // leave "." pending for the next call.
    let reply = unsafe {
        dcpu32_guest::syscall(1, SERVER_PID, [GETDENTS_OP, dir as u32, 0, 272])
    };
    assert_eq!(reply.words[0], EINVAL);
    assert_eq!(read_dir(dir, &mut entries[..1], DT_FORCE_TYPE), Ok(1));
    assert_eq!(entries[0].name(), b".");
    assert_eq!(entries[0].d_ino, fstat(dir).unwrap().st_ino);
    assert_eq!(entries[0].d_type, DT_DIR);

    check_working_directory(dir, file);
    let alias = dup(dir).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        let mut cwd = [0; 32];
        assert_eq!(getcwd(&mut cwd).unwrap(), b"/docs");
        assert_eq!(chdir(b"child"), Ok(()));
        assert_eq!(getcwd(&mut cwd).unwrap(), b"/docs/child");
        assert_eq!(read_dir(alias, &mut entries[..1], 0), Ok(1));
        assert_eq!(entries[0].name(), b"..");
        assert_eq!(entries[0].d_ino, stat(b"/").unwrap().st_ino);
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(getcwd(&mut [0; 6]).unwrap(), b"/docs");
    let saved = lseek(alias, 0, SEEK_CUR).unwrap();
    assert_eq!(read_dir(dir, &mut entries, 0), Ok(2));
    assert_eq!(entries[0].name(), b"first-note.txt");
    assert_eq!(entries[0].d_type, DT_REG);
    assert_eq!(entries[0].d_ino, fstat(file).unwrap().st_ino);
    assert_eq!(entries[1].name(), b"child");
    assert_eq!(entries[1].d_type, DT_DIR);
    assert_eq!(entries[1].d_ino, stat(b"/docs/child").unwrap().st_ino);
    assert_eq!(read_dir(dir, &mut entries, 0), Ok(0));
    assert_eq!(read_dir(alias, &mut entries, 0), Ok(0));
    assert_eq!(lseek(alias, saved, SEEK_SET), Ok(saved));
    assert_eq!(read_dir(dir, &mut entries[..1], 0), Ok(1));
    assert_eq!(entries[0].name(), b"first-note.txt");

    let nested = open(b"/docs/child", O_RDONLY).unwrap();
    assert_eq!(read_dir(nested, &mut entries, 0), Ok(4));
    assert_eq!(entries[1].name(), b"..");
    assert_eq!(entries[1].d_ino, fstat(dir).unwrap().st_ino);
    assert_eq!(entries[2].name(), &[b'x'; 100]);
    let note = dcpu32_user::lstat(b"/docs/child/note").unwrap();
    assert_eq!(entries[3].name(), b"note");
    assert_eq!(entries[3].d_type, dcpu32_user::dirent::DT_LNK);
    assert_eq!(entries[3].d_ino, note.st_ino);
    assert_eq!(note.st_mode & dcpu32_user::stat::S_IFMT, dcpu32_user::stat::S_IFLNK);
    assert_eq!(note.st_nlink, 2);
    let canonical = fstat(file).unwrap();
    assert_eq!(canonical.st_nlink, 3);
    for name in [b"hard".as_slice(), b"chain"] {
        assert_eq!(read_dir(nested, &mut entries[..1], 0), Ok(1));
        assert_eq!(entries[0].name(), name);
        assert_eq!(entries[0].d_ino, canonical.st_ino);
        assert_eq!(entries[0].d_type, DT_REG);
        let hard = openat(nested, name, O_RDONLY | dcpu32_user::O_NOFOLLOW, 0).unwrap();
        assert_eq!(fstat(hard), Ok(canonical));
        let mut contents = [0; 8];
        assert_eq!(pread(hard, &mut contents, 510), Ok(8));
        assert_eq!(&contents, b"xyz12345");
        close(hard).unwrap();
    }
    assert_eq!(read_dir(nested, &mut entries, 0), Ok(2));
    assert_eq!(entries[0].name(), b"hardsym");
    assert_eq!(entries[0].d_ino, note.st_ino);
    assert_eq!(entries[0].d_type, dcpu32_user::dirent::DT_LNK);
    assert_eq!(entries[1].name(), b"later");
    assert_eq!(dcpu32_user::lstat(b"/docs/child/hardsym"), Ok(note));
    assert_eq!(stat(b"/docs/child/hardsym"), Ok(canonical));
    assert_eq!(stat(b"/docs/child/forward"), Err(dcpu32_user::ENOENT));
    assert_eq!(dcpu32_user::rename(b"/docs/first-note.txt", b"/docs/child/hard"), Ok(()));
    assert_eq!(dcpu32_user::renameat(nested, b"hard", nested, b"chain"), Ok(()));
    assert_eq!(dcpu32_user::renameat(nested, b"note", nested, b"hardsym"), Ok(()));
    assert_eq!(
        dcpu32_user::renameat(nested, b"note", dir, b"first-note.txt"),
        Err(dcpu32_user::EROFS),
    );
    assert_eq!(stat(b"/docs/first-note.txt"), Ok(canonical));
    assert_eq!(stat(b"/docs/child/hard"), Ok(canonical));
    assert_eq!(stat(b"/docs/child/chain"), Ok(canonical));
    assert_eq!(dcpu32_user::lstat(b"/docs/child/note"), Ok(note));
    assert_eq!(dcpu32_user::lstat(b"/docs/child/hardsym"), Ok(note));

    assert_eq!(stat(b"/shortcut/child/note"), fstat(file));
    assert_eq!(stat(b"/tmp-link"), stat(b"/tmp"));
    let mut target = [0xff; 24];
    let count = dcpu32_user::readlinkat(nested, b"note", &mut target).unwrap();
    assert_eq!(&target[..count], b"../first-note.txt");
    assert_eq!(target[count], 0xff);
    close(nested).unwrap();

    assert_eq!(lseek(alias, 0, SEEK_SET), Ok(0));
    assert_eq!(read_dir(dir, &mut entries[..1], 0), Ok(1));
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(1));
    let independent = open(b"/docs", O_RDONLY).unwrap();
    assert_eq!(read_dir(independent, &mut entries[..1], 0), Ok(1));
    assert_eq!(entries[0].name(), b".");
    close(independent).unwrap();
    close(alias).unwrap();
    close(dir).unwrap();
    let root = open(b"/", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(fchdir(root), Ok(()));
    close(root).unwrap();
    assert_eq!(getcwd(&mut [0; 2]).unwrap(), b"/");
}

fn check_working_directory(dir: i32, file: i32) {
    use dcpu32_user::{chdir, fchdir, fstat, getcwd, stat, ENAMETOOLONG, ENOENT, ERANGE};
    const ENOTDIR: u32 = 20;
    assert_eq!(getcwd(&mut []), Err(22));
    assert_eq!(getcwd(&mut [0; 1]), Err(ERANGE));
    assert_eq!(getcwd(&mut [0; 2]).unwrap(), b"/");
    assert_eq!(chdir(b"//docs//./child/../"), Ok(()));
    let mut cwd = [0xff; 6];
    assert_eq!(getcwd(&mut cwd).unwrap(), b"/docs");
    assert_eq!(&cwd, b"/docs\0");
    assert_eq!(getcwd(&mut [0; 5]), Err(ERANGE));
    assert_eq!(chdir(b"missing/.."), Err(ENOENT));
    assert_eq!(chdir(b"first-note.txt/.."), Err(ENOTDIR));
    assert_eq!(chdir(&[b'x'; dcpu32_user::PATH_MAX - 1]), Err(ENAMETOOLONG));
    assert_eq!(fchdir(-1), Err(EBADF));
    assert_eq!(fchdir(file), Err(ENOTDIR));
    assert_eq!(getcwd(&mut cwd).unwrap(), b"/docs");
    assert_eq!(stat(b"first-note.txt"), fstat(file));
    let relative = open(b"./first-note.txt", O_RDONLY).unwrap();
    assert_eq!(fstat(relative), fstat(file));
    close(relative).unwrap();
    assert_eq!(chdir(b".."), Ok(()));
    assert_eq!(fchdir(dir), Ok(()));
    assert_eq!(getcwd(&mut cwd).unwrap(), b"/docs");
}

fn run() -> i32 {
    const PATH: &[u8] = b"/docs//./first-note.txt";
    const ENOENT: u32 = 2;
    const EIO: u32 = 5;
    const ENOTDIR: u32 = 20;
    const EINVAL: u32 = 22;
    const ENOTTY: u32 = 25;
    const ESPIPE: u32 = 29;
    const EROFS: u32 = 30;
    let mut bytes = [0; 8];
    let first = match open(PATH, O_RDONLY) {
        Ok(fd) => fd,
        Err(ENOENT) => {
            let mut login = [0; dcpu32_user::config::LOGIN_NAME_MAX];
            assert_eq!(dcpu32_user::login::getlogin(&mut login), Err(ENOENT));
            return i32::from(write(1, b"no volume\n") != Ok(10));
        }
        Err(EIO) => return i32::from(write(1, b"volume error\n") != Ok(13)),
        Err(_) => return 1,
    };
    check_volume(first, PATH);
    check_metadata(first, PATH);
    check_seek_regions(first);
    check_file_advice(first);
    check_pinned_io();
    check_async_io();
    check_pathconf();
    check_confstr();
    check_hostname();
    check_login();
    check_descriptor_limit(first, PATH);
    check_directory(PATH, first);
    require(open(PATH, O_WRONLY) == Err(EROFS));
    require(open(b"/docs/missing", O_RDONLY) == Err(ENOENT));
    require(open(b"/docs/../docs/first-note.txt/extra", O_RDONLY) == Err(ENOTDIR));
    require(tcgetattr(first) == Err(ENOTTY));
    require(lseek(1, 0, SEEK_CUR) == Err(ESPIPE));

    let second = open(b"docs/first-note.txt", O_RDONLY | O_NONBLOCK | O_CLOFORK).unwrap();
    let alias = dup(first).unwrap();
    require(fcntl(second, F_GETFD, 0) == Ok(FD_CLOFORK as i32));
    require(fcntl(second, F_GETFL, 0) == Ok(O_NONBLOCK as i32));
    require(fcntl(first, F_GETFL, 0) == Ok(0));
    require(fcntl(alias, F_SETFL, O_NONBLOCK) == Ok(0));
    require(fcntl(first, F_GETFL, 0) == Ok(O_NONBLOCK as i32));
    require(fcntl(second, F_SETFL, 0) == Ok(0));
    require(fcntl(first, F_GETFL, 0) == Ok(O_NONBLOCK as i32));
    require(read(first, &mut bytes[..4]) == Ok(4) && &bytes[..4] == b"ABCD");
    require(read(alias, &mut bytes[..4]) == Ok(4) && &bytes[..4] == b"EFGH");
    require(lseek(first, 0, SEEK_CUR) == Ok(8));
    require(read(second, &mut bytes[..4]) == Ok(4) && &bytes[..4] == b"ABCD");
    require(lseek(alias, 510, SEEK_SET) == Ok(510));
    require(read(first, &mut bytes) == Ok(8) && &bytes == b"xyz12345");
    require(lseek(alias, 508, SEEK_SET) == Ok(508));
    check_bulk_read(first);
    require(lseek(alias, -2, SEEK_END) == Ok(518));
    require(dup2(alias, second) == Ok(second));
    require(close(first) == Ok(()) && close(alias) == Ok(()));
    require(read(first, &mut bytes) == Err(EBADF));
    require(read(second, &mut bytes) == Ok(2) && &bytes[..2] == b"Z!");
    require(read(second, &mut bytes) == Ok(0));
    require(lseek(second, -1, SEEK_SET) == Err(EINVAL));
    require(lseek(second, 0, SEEK_CUR) == Ok(520));
    require(lseek(second, 1 << 33, SEEK_SET) == Ok(1 << 33));
    require(read(second, &mut bytes) == Ok(0));
    require(close(second) == Ok(()));
    for _ in 0..40 {
        require(close(open(PATH, O_RDONLY).unwrap()) == Ok(()));
    }
    check_read_larger_than_one_grant();
    check_mount_descriptor_limit(PATH);
    i32::from(write(1, b"file I/O ok\n") != Ok(12))
}

fn check_volume(file: i32, path: &[u8]) {
    use dcpu32_user::{
        fstatvfs, mount_points, stat, statvfs, statvfs::{MOUNT_POINTS_MAX, ST_RDONLY},
        ENOENT, ERANGE, O_DIRECTORY,
    };

    let mut list = [0; MOUNT_POINTS_MAX];
    let expected = if stat(b"/sys/fs/cgroup").is_ok(){b"/\0/tmp\0/dev\0/proc\0/sys/fs/cgroup\0".as_slice()}else if stat(b"/proc").is_ok() { b"/\0/tmp\0/dev\0/proc\0".as_slice() } else { b"/\0/tmp\0/dev\0" };
    assert_eq!(mount_points(&mut list), Ok(expected));
    let mut short = [0xa5; 2];
    assert_eq!(mount_points(&mut short), Err(ERANGE));
    assert_eq!(short, [0xa5; 2]);

    let stats = statvfs(b"/").unwrap();
    assert_eq!(stats.f_flag, ST_RDONLY);
    assert_eq!((stats.f_bsize, stats.f_frsize), (512, 512));
    assert!(stats.f_blocks > 0);
    assert_eq!((stats.f_bfree, stats.f_bavail), (0, 0));
    assert_eq!(stats.f_namemax, 100);
    assert_eq!(statvfs(path), Ok(stats));
    assert_eq!(fstatvfs(file), Ok(stats));
    assert_eq!(statvfs(b"/shortcut"), Ok(stats));
    assert_eq!(statvfs(b"/docs/missing"), Err(ENOENT));
    let dir = open(b"/", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(fstatvfs(dir), Ok(stats));
    close(dir).unwrap();
    assert_eq!(fstatvfs(dir), Err(EBADF));
}
