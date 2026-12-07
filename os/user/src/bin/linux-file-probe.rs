#![no_std]
#![no_main]

use dcpu32_user::{
    self as os,
    linux_file::{self as linux, AT_EMPTY_PATH},
    *,
};

#[no_mangle]
extern "C" fn _start() -> ! {
    os::exit(run())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::Write;
    struct Diagnostic;
    impl Write for Diagnostic {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            write(2, text.as_bytes())
                .map(|_| ())
                .map_err(|_| core::fmt::Error)
        }
    }
    let _ = writeln!(Diagnostic, "{info}");
    os::exit(127)
}

unsafe extern "C" fn private_worker(arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let high = arg.addr() as i32;
    assert_eq!(fcntl(high, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    linux::close_range(high as u32, high as u32, linux::CLOSE_RANGE_UNSHARE).unwrap();
    assert_eq!(fcntl(high, F_GETFD, 0), Err(EBADF));
    // A worker created here inherits this private table.
    unsafe extern "C" fn inherited(arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        assert_eq!(fcntl(arg.addr() as i32, F_GETFD, 0), Err(EBADF));
        core::ptr::null_mut()
    }
    let grandchild = unsafe { pthread::create(inherited, arg, false) }.unwrap();
    assert_eq!(pthread::thread_join(grandchild), Ok(0));
    core::ptr::null_mut()
}

unsafe extern "C" fn shared_worker(arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let [fd, gate] = unsafe { *arg.cast::<[i32; 2]>() };
    assert_eq!(read(gate, &mut [0]), Ok(1));
    assert_eq!(fcntl(fd, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    core::ptr::null_mut()
}

fn blocking_sendfile(input: i32) {
    use os::process::{sched_yield, set_scheduling, snapshot_long, ProcessStatus, SchedParam, WaitChannel, MAX_TASKS, SCHED_OTHER, SCHED_SPORADIC};
    use os::time::Timespec;

    let mut expected = [0];
    assert_eq!(pread(input, &mut expected, 2), Ok(1));
    let (reader, writer) = pipe().unwrap();
    let mut buffer = [0; 512];
    for _ in 0..8 {
        assert_eq!(write(writer, &buffer), Ok(buffer.len()));
    }
    let child = fork().unwrap();
    if child == 0 {
        close(reader).unwrap();
        assert_eq!(set_scheduling(0, Some(SCHED_SPORADIC), SchedParam {
            sched_priority: 9,
            sched_ss_low_priority: 2,
            sched_ss_repl_period: Timespec::new(0, 20_000_000),
            sched_ss_init_budget: Timespec::new(0, 2_000_000),
            sched_ss_max_repl: 4,
        }), Ok(SCHED_OTHER));
        let mut offset = 2;
        assert_eq!(linux::sendfile(writer, input, Some(&mut offset), 1), Ok(1));
        assert_eq!(offset, 3);
        exit(0);
    }
    close(writer).unwrap();
    let mut tasks = [ProcessStatus::EMPTY; MAX_TASKS];
    let blocked = (0..32).any(|_| {
        let count = snapshot_long(&mut tasks).unwrap();
        if tasks[..count].iter().any(|task| {
            task.pid == child as u32 && task.detail.is_some_and(|detail| detail.wait == WaitChannel::Deferred)
        }) {
            return true;
        }
        sched_yield().unwrap();
        false
    });
    assert!(blocked);
    assert_eq!(read(reader, &mut buffer[..1]), Ok(1));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    for _ in 0..8 {
        assert_eq!(read(reader, &mut buffer), Ok(buffer.len()));
    }
    assert_eq!(buffer[511], expected[0]);
    close(reader).unwrap();
}

fn run() -> i32 {
    let path = b"/tmp/linux-file";
    let input = open(path, O_CREAT | O_TRUNC | O_RDWR).unwrap();
    let data = b"abcdefghijklmnopqrstuvwxyz";
    write(input, data).unwrap();
    let alias = dup(input).unwrap();
    let stat = linux::statx(input, b"", AT_EMPTY_PATH, u32::MAX >> 1).unwrap();
    assert_eq!(stat.stx_size, 26);
    assert_eq!(stat.stx_mask, linux::STATX_BASIC_STATS | linux::STATX_BTIME | linux::STATX_MNT_ID_UNIQUE);
    let named = linux::statx(AT_FDCWD, path, 0, linux::STATX_BTIME | linux::STATX_MNT_ID_UNIQUE).unwrap();
    assert_eq!((named.stx_btime, named.stx_mnt_id), (stat.stx_btime, stat.stx_mnt_id));
    let dir = open(b"/tmp", O_RDONLY | O_DIRECTORY).unwrap();
    let relative = linux::statx(dir, b"linux-file", 0, linux::STATX_BTIME | linux::STATX_MNT_ID).unwrap();
    assert_eq!(relative.stx_btime, stat.stx_btime);
    assert_ne!(relative.stx_mask & linux::STATX_MNT_ID, 0);
    close(dir).unwrap();
    let root = linux::statx(AT_FDCWD, b"/", 0, linux::STATX_BTIME | linux::STATX_MNT_ID_UNIQUE).unwrap();
    assert_eq!(root.stx_mask & linux::STATX_BTIME, 0);
    assert_ne!(root.stx_mnt_id, stat.stx_mnt_id);
    assert_eq!(stat.stx_ino, fstat(input).unwrap().st_ino);
    assert_eq!(linux::statx(AT_FDCWD, path, 0x6000, 0).err(), Some(EINVAL));
    assert_eq!(linux::statx(AT_FDCWD, path, 0, 1 << 31).err(), Some(EINVAL));

    assert_eq!(linux::statx(input, b"", 0, 0).err(), Some(ENOENT));
    symlink(path, b"/tmp/linux-link").unwrap();
    let link = linux::statx(AT_FDCWD, b"/tmp/linux-link", AT_SYMLINK_NOFOLLOW, 0).unwrap();
    assert_eq!(
        u32::from(link.stx_mode) & os::stat::S_IFMT,
        os::stat::S_IFLNK
    );
    assert_eq!(
        linux::statx(AT_FDCWD, b"/tmp/linux-link", 0, 0)
            .unwrap()
            .stx_ino,
        stat.stx_ino
    );

    let (a, b) = pipe2(O_NONBLOCK).unwrap();
    let mut eof = data.len() as i64;
    assert_eq!(linux::sendfile(b, input, Some(&mut eof), 1), Ok(0));
    assert_eq!(eof, 26);
    let mut at = 2;
    assert_eq!(linux::sendfile(b, input, Some(&mut at), 5), Ok(5));
    assert_eq!(at, 7);
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(26));
    let out = open(b"/tmp/linux-out", O_CREAT | O_RDWR | O_TRUNC).unwrap();
    let mut pos = 3;
    assert_eq!(linux::splice(a, None, out, Some(&mut pos), 7, 0), Ok(5));
    assert_eq!(pos, 8);
    assert_eq!(lseek(out, 0, SEEK_CUR), Ok(0));
    let mut buf = [1; 8];
    assert_eq!(pread(out, &mut buf, 0), Ok(8));
    assert_eq!(&buf, b"\0\0\0cdefg");
    assert_eq!(linux::splice(a, None, out, None, 1, 2), Err(EAGAIN));
    assert_eq!(
        linux::splice(a, Some(&mut at), out, None, 1, 0),
        Err(ESPIPE)
    );
    assert_eq!(linux::splice(input, None, out, None, 1, 0), Err(EINVAL));
    lseek(input, 0, SEEK_SET).unwrap();
    assert_eq!(linux::sendfile(out, alias, None, 2), Ok(2));
    assert_eq!(lseek(input, 0, SEEK_CUR), Ok(2));
    let (c, d) = pipe2(O_NONBLOCK).unwrap();
    // Exactly one byte fits. The source pipe must retain its unwritten suffix.
    let mut remaining = 4095;
    let padding = [0; 512];
    while remaining > 0 {
        let n = remaining.min(512);
        assert_eq!(write(d, &padding[..n]), Ok(n));
        remaining -= n;
    }
    write(b, b"01234").unwrap();
    assert_eq!(linux::splice(a, None, d, None, 5, 2), Ok(1));
    assert_eq!(linux::splice(a, None, d, None, 4, 2), Err(EAGAIN));
    assert_eq!(read(a, &mut buf), Ok(4));
    assert_eq!(&buf[..4], b"1234");
    let (rx, tx) = socket::socketpair(socket::AF_UNIX, socket::SOCK_STREAM, 0).unwrap();
    assert_eq!(linux::sendfile(tx, alias, None, 3), Ok(3));
    assert_eq!(read(rx, &mut buf), Ok(3));
    assert_eq!(&buf[..3], b"cde");
    let mounted_file = open(b"/etc/passwd", O_RDONLY).unwrap();
    blocking_sendfile(mounted_file);
    close(mounted_file).unwrap();
    let high = fcntl(input, F_DUPFD, 20).unwrap();
    let high2 = dup(high).unwrap();
    assert_eq!(
        linux::close_range(high as u32, u32::MAX, linux::CLOSE_RANGE_CLOEXEC),
        Ok(())
    );
    assert_eq!(fcntl(high, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    let worker =
        unsafe { pthread::create(private_worker, high as usize as *mut _, false) }.unwrap();
    assert_eq!(pthread::thread_join(worker), Ok(0));
    assert_eq!(fcntl(high, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    let (gate, go) = pipe().unwrap();
    let mut args = [high, gate];
    let sibling =
        unsafe { pthread::create(shared_worker, args.as_mut_ptr().cast(), false) }.unwrap();
    assert_eq!(linux::close_range(99, 22, 0), Err(EINVAL));
    assert_eq!(
        linux::close_range(high as u32, u32::MAX, linux::CLOSE_RANGE_UNSHARE),
        Ok(())
    );
    assert_eq!(fcntl(high, F_GETFD, 0), Err(EBADF));
    write(go, b"!").unwrap();
    assert_eq!(pthread::thread_join(sibling), Ok(0));
    close(go).unwrap();
    close(gate).unwrap();
    // dup() chooses the lowest free fd and may place high2 outside the closed range.
    if high2 < high {
        close(high2).unwrap();
    }
    for fd in [input, alias, out, a, b, c, d, rx, tx] {
        close(fd).unwrap();
    }
    test_statx_mounts();
    test_memfd();
    os::write(1, b"Linux file interfaces ok\n").unwrap();
    0
}

fn test_statx_mounts() {
    use linux::{statx, STATX_MNT_ID_UNIQUE as id};
    mkdir(b"/tmp/stat-source", 0o700).unwrap();
    mkdir(b"/tmp/stat-alias", 0o700).unwrap();
    let name = b"/tmp/stat-source/item";
    let fd = open_mode(name, O_CREAT | O_RDWR, 0o600).unwrap();
    let original = statx(fd, b"", AT_EMPTY_PATH, id).unwrap();
    let directory = open(b"/tmp/stat-source", O_RDONLY | O_DIRECTORY).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        os::linux_process::unshare(os::linux_process::CLONE_NEWNS).unwrap();
        let inherited = statx(fd, b"", AT_EMPTY_PATH, id).unwrap();
        assert_eq!(inherited.stx_mnt_id, original.stx_mnt_id);
        let relative = statx(directory, b"item", 0, id).unwrap();
        assert_eq!(relative.stx_mnt_id, inherited.stx_mnt_id);
        let relative_fd = openat(directory, b"item", O_RDONLY, 0).unwrap();
        assert_eq!(statx(relative_fd, b"", AT_EMPTY_PATH, id).unwrap().stx_mnt_id, inherited.stx_mnt_id);
        let source = statx(AT_FDCWD, name, 0, id).unwrap();
        assert_ne!(source.stx_mnt_id, original.stx_mnt_id);
        bind_mount(b"/tmp/stat-source", b"/tmp/stat-alias").unwrap();
        let bound = open(b"/tmp/stat-alias/item", O_RDONLY).unwrap();
        let alias = statx(bound, b"", AT_EMPTY_PATH, id).unwrap();
        assert_eq!(source.stx_ino, alias.stx_ino);
        assert_ne!(source.stx_mnt_id, alias.stx_mnt_id);
        os::exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(fd).unwrap();
    close(directory).unwrap();
    unlink(name).unwrap();
    rmdir(b"/tmp/stat-alias").unwrap();
    rmdir(b"/tmp/stat-source").unwrap();
}

fn test_memfd() {
    use os::memfd::*;
    use os::vm::{self, MAP_PRIVATE, MAP_SHARED, PROT_READ, PROT_WRITE};
    let create = |flags| memfd_create(b"test/frame", flags);
    let sealed = unsafe { os::ffi::memfd_create(c"ffi".as_ptr(), MFD_CLOEXEC) };
    assert!(sealed >= 0);
    assert_eq!(unsafe { os::ffi::fcntl(sealed, F_GET_SEALS as i32) }, F_SEAL_SEAL as i32);
    assert_eq!(fcntl(sealed, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_eq!(fcntl(sealed, F_GET_SEALS, 0), Ok(F_SEAL_SEAL as i32));
    assert_eq!(fcntl(sealed, F_ADD_SEALS, F_SEAL_WRITE), Err(EPERM));
    close(sealed).unwrap();
    let fd = create(MFD_ALLOW_SEALING).unwrap();
    let alias = dup(fd).unwrap();
    assert_eq!(fcntl(fd, F_GET_SEALS, 0), Ok(0));
    ftruncate(fd, 4096).unwrap();
    let rw = PROT_READ | PROT_WRITE;
    let map = |protection, visibility| unsafe {
        vm::mmap(core::ptr::null_mut(), 4096, protection, visibility, fd, 0)
    };
    let writer = map(rw, MAP_SHARED).unwrap();
    // Grow with an active writable alias and access both sides of the old slot boundary.
    let boundary = 64 * 1024;
    assert_eq!(pwrite(fd, b"abcd", boundary - 2), Ok(4));
    let mut across = [0xffu8; 8];
    assert_eq!(pread(alias, &mut across, boundary - 6), Ok(8));
    assert_eq!(&across, b"\0\0\0\0abcd");
    let tail = unsafe {
        vm::mmap(core::ptr::null_mut(), 4096, rw, MAP_SHARED, fd, boundary)
    }.unwrap();
    assert_eq!(unsafe { tail.read_volatile() }, b'c');
    unsafe { tail.write_volatile(19); }
    assert_eq!(pread(fd, &mut across[..1], boundary), Ok(1));
    assert_eq!(across[0], 19);
    unsafe { vm::munmap(tail, 4096) }.unwrap();
    ftruncate(fd, 4096).unwrap();
    assert_eq!(fcntl(alias, F_ADD_SEALS, F_SEAL_WRITE), Err(EBUSY));
    let seals = F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_FUTURE_WRITE;
    assert_eq!(fcntl(fd, F_ADD_SEALS, seals), Ok(0));
    assert_eq!(fcntl(alias, F_GET_SEALS, 0), Ok(seals as i32));
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(fcntl(fd, F_GET_SEALS, 0), Ok(seals as i32));
        assert_eq!(fcntl(fd, F_ADD_SEALS, F_SEAL_WRITE), Err(EBUSY));
        assert_eq!(write(fd, b"x"), Err(EPERM));
        os::exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    let reader = map(PROT_READ, MAP_SHARED).unwrap();
    unsafe {
        writer.write_volatile(19);
    }
    assert_eq!(unsafe { reader.read_volatile() }, 19);
    assert_eq!(unsafe { vm::mprotect(reader, 4096, rw) }, Err(EACCES));
    assert_eq!(map(rw, MAP_SHARED), Err(EPERM));
    assert_eq!(write(alias, b"x"), Err(EPERM));
    assert_eq!(ftruncate(fd, 0), Err(EPERM));
    assert_eq!(ftruncate(fd, 8192), Err(EPERM));
    unsafe { vm::munmap(writer, 4096) }.unwrap();
    // A read-only mapping remains live while the stronger seal is installed.
    assert_eq!(fcntl(alias, F_ADD_SEALS, F_SEAL_WRITE | F_SEAL_SEAL), Ok(0));
    let private = map(rw, MAP_PRIVATE).unwrap();
    unsafe {
        private.write_volatile(37);
    }
    assert_eq!(unsafe { reader.read_volatile() }, 19);
    unsafe {
        vm::munmap(private, 4096).unwrap();
        vm::munmap(reader, 4096).unwrap();
    }
    close(fd).unwrap();
    close(alias).unwrap();
    let nx = create(MFD_NOEXEC_SEAL).unwrap();
    assert_eq!(fcntl(nx, F_GET_SEALS, 0), Ok(F_SEAL_EXEC as i32));
    assert_eq!(fchmod(nx, 0o755), Err(EPERM));
    close(nx).unwrap();
    assert_eq!(create(MFD_EXEC | MFD_NOEXEC_SEAL), Err(EINVAL));
}
