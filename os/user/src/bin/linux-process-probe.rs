//! Exercise the C clone callback ABI and POSIX process descriptors on the real scheduler.
#![no_std]
#![no_main]

use core::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicU32, Ordering},
};
use dcpu32_user::{
    close, dup, fcntl,
    linux_process::{
        futex, pidfd_open, pidfd_send_signal, sethostname, setns, unshare, CLONE_NEWUTS,
    },
    poll::{poll, PollFd, POLLHUP, POLLIN},
    process::sched_yield,
    signal::{self, SIGCHLD, SIGUSR1},
    stat::Timespec,
    waitpid, write, EAGAIN, ESRCH, ETIMEDOUT, FD_CLOEXEC, F_GETFD,
};

extern "C" {
    fn gettid() -> i32;
    fn clone(
        entry: extern "C" fn(*mut c_void) -> i32,
        stack: *mut u8,
        flags: i32,
        argument: *mut c_void,
    ) -> i32;
}
#[repr(align(16))]
struct Stack([u8; 16384]);
static mut THREAD: Stack = Stack([0; 16384]);
static mut PRIVATE: Stack = Stack([0; 16384]);
static mut CHILD: Stack = Stack([0; 16384]);
static SHARED_MAPPING: AtomicU32 = AtomicU32::new(0);
static STATE: AtomicU32 = AtomicU32::new(0);

extern "C" fn thread(_: *mut c_void) -> i32 {
    STATE.store(1, Ordering::SeqCst);
    assert_eq!(futex(STATE.as_ptr(), 128, 1, ptr::null()), Ok(0));
    STATE.store(2, Ordering::SeqCst);
    0
}

extern "C" fn private_thread(fd: *mut c_void) -> i32 {
    assert_eq!(dcpu32_user::utsname::uname().unwrap().nodename(), b"parent");
    dcpu32_user::chdir(b"/proc").unwrap();
    dcpu32_user::umask(0o077).unwrap();
    sethostname(b"worker").unwrap();
    close(fd as i32).unwrap();
    STATE.store(3, Ordering::SeqCst);
    0
}

extern "C" fn shared_vm_child(argument: *mut c_void) -> i32 {
    let (parent, segment) = unsafe { *argument.cast::<(u32, i32)>() };
    let pid = dcpu32_user::getpid().unwrap();
    assert_ne!(parent, pid);
    signal::sigaction(SIGUSR1, Some(signal::SigAction::IGNORE)).unwrap();
    let pointer = dcpu32_user::sysv_shared_memory::shmat(segment, ptr::null(), 0).unwrap();
    unsafe { pointer.cast::<u32>().write_volatile(pid) };
    SHARED_MAPPING.store(pointer as u32, Ordering::Release);
    29
}

extern "C" fn fs_child(fd: *mut c_void)->i32 {
    dcpu32_user::chdir(b"/proc").unwrap();
    dcpu32_user::umask(0o077).unwrap();
    close(fd as i32).unwrap();
    23
}

fn write_user_map(path: &[u8], value: &[u8]) -> Result<usize, u32> {
    let fd = dcpu32_user::open(path, dcpu32_user::O_WRONLY)?;
    let result = write(fd, value);
    close(fd).unwrap();
    result
}

extern "C" fn user_namespace_child(_: *mut c_void) -> i32 {
    use dcpu32_user::{getuid, getgid, open, read, stat, EACCES, EPERM, O_RDONLY};
    assert_eq!((getuid(), getgid()), (Ok(65534), Ok(65534)));
    let uid_map = b"/proc/self/uid_map";
    let gid_map = b"/proc/self/gid_map";
    let map = open(uid_map, O_RDONLY).unwrap();
    let mut row = [0; 33];
    assert_eq!(read(map, &mut row), Ok(0));
    close(map).unwrap();
    assert_eq!(open(b"/tmp/userns-owned", O_RDONLY), Err(EACCES));
    assert_eq!(write_user_map(uid_map, b"0 0 1\n"), Err(EPERM));
    assert_eq!(write_user_map(uid_map, b"0 1000 1\n"), Ok(9));
    assert_eq!(write_user_map(uid_map, b"0 1000 1\n"), Err(EPERM));
    assert_eq!(write_user_map(gid_map, b"0 1000 1\n"), Err(EPERM));
    assert_eq!(write_user_map(b"/proc/self/setgroups", b"deny"), Ok(4));
    assert_eq!(write_user_map(gid_map, b"0 1000 1\n"), Ok(9));
    assert_eq!((getuid(), getgid()), (Ok(0), Ok(0)));
    let status = open(b"/proc/self/status", O_RDONLY).unwrap();
    let mut buffer = [0; 384];
    let length = read(status, &mut buffer).unwrap();
    close(status).unwrap();
    for field in [b"Uid:\t0\t0\n", b"Gid:\t0\t0\n"] {
        assert!(buffer[..length].windows(field.len()).any(|bytes| bytes == field));
    }
    let map = open(uid_map, O_RDONLY).unwrap();
    assert_eq!(read(map, &mut row), Ok(row.len()));
    assert_eq!(&row, b"         0       1000          1\n");
    close(map).unwrap();
    assert_eq!(dcpu32_user::setgroups(&[]), Err(EPERM));
    let owned = stat(b"/tmp/userns-owned").unwrap();
    assert_eq!((owned.st_uid, owned.st_gid), (0, 0));
    close(open(b"/tmp/userns-owned", O_RDONLY).unwrap()).unwrap();
    assert_eq!(open(b"/tmp/userns-foreign", O_RDONLY), Err(EACCES));
    let child = dcpu32_user::fork().unwrap();
    if child == 0 {
        assert_eq!((getuid(), getgid()), (Ok(0), Ok(0)));
        dcpu32_user::exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    future_pid_namespace();
    41
}

fn future_pid_namespace() {
    use dcpu32_user::{exit, fork, getpid, getppid, pipe, read, EINVAL, ENOMEM};
    use dcpu32_user::linux_process::CLONE_NEWPID;
    let creator = fork().unwrap();
    if creator == 0 {
        let own_pid = getpid().unwrap();
        let (reader, writer) = pipe().unwrap();
        unshare(CLONE_NEWPID).unwrap();
        assert_eq!(getpid(), Ok(own_pid));
        assert_eq!(unshare(CLONE_NEWPID), Err(EINVAL));
        let init = fork().unwrap();
        if init == 0 {
            assert_eq!(getpid(), Ok(1));
            assert_eq!(getppid(), Ok(0));
            assert_eq!(read(reader, &mut [0]), Ok(1));
            exit(13);
        }
        let second = fork().unwrap();
        if second == 0 {
            assert_eq!(getpid(), Ok(2));
            assert_eq!(getppid(), Ok(0));
            exit(14);
        }
        assert_eq!(waitpid(second, 0), Ok((second, 14 << 8)));
        write(writer, b"x").unwrap();
        assert_eq!(waitpid(init, 0), Ok((init, 13 << 8)));
        assert_eq!(fork(), Err(ENOMEM));
        exit(0);
    }
    assert_eq!(waitpid(creator, 0), Ok((creator, 0)));
    write(1, b"Linux unshare PID ok\n").unwrap();
}

fn pid_namespace_path(pid: i32, buffer: &mut [u8; 40]) -> &[u8] {
    let len = unsafe { dcpu32_user::ffi::snprintf(buffer.as_mut_ptr().cast(), buffer.len(), c"/proc/%d/ns/pid".as_ptr(), pid) };
    assert!(len > 0 && (len as usize) < buffer.len());
    &buffer[..len as usize]
}

fn pidfd_namespace_for_children() {
    use dcpu32_user::{exit, fork, getpid, getppid, pipe, read, EINVAL, ESRCH};
    use dcpu32_user::linux_process::CLONE_NEWPID;
    let controller = getpid().unwrap();
    let original = pidfd_open(controller as i32, 0).unwrap();
    let (receive, release) = pipe().unwrap();
    let creator = fork().unwrap();
    if creator == 0 {
        dcpu32_user::setresgid(u32::MAX, u32::MAX, 1234).unwrap();
        unshare(CLONE_NEWPID).unwrap();
        let init = fork().unwrap();
        if init == 0 {
            assert_eq!(getpid(), Ok(1));
            assert_eq!(setns(original, CLONE_NEWPID), Err(EINVAL));
            assert_eq!(read(receive, &mut [0]), Ok(1));
            exit(0);
        }
        dcpu32_user::setresgid(u32::MAX, u32::MAX, 0).unwrap();
        let target = pidfd_open(init, 0).unwrap();
        // Selecting this process restores the caller's own active namespace.
        setns(original, CLONE_NEWPID).unwrap();
        let outside = fork().unwrap();
        if outside == 0 {
            assert_ne!(getpid(), Ok(2));
            use dcpu32_os_abi::capability::{Data, Header, VERSION_3, SYS_PTRACE};
            use dcpu32_user::ffi::{capget, capset};
            let mut header = Header { version: VERSION_3, pid: 0 };
            let mut caps = [Data::default(); 2];
            assert_eq!(capget(&mut header, caps.as_mut_ptr()), 0);
            let saved = caps;
            caps[0].effective &= !(1 << SYS_PTRACE);
            assert_eq!(capset(&mut header, caps.as_ptr()), 0);
            assert_eq!(setns(target, CLONE_NEWPID), Err(dcpu32_user::EPERM));
            let mut path = [0; 40];
            assert_eq!(dcpu32_user::open(pid_namespace_path(init, &mut path), dcpu32_user::O_RDONLY), Err(dcpu32_user::EPERM));
            assert_eq!(capset(&mut header, saved.as_ptr()), 0);
            setns(target, CLONE_NEWPID).unwrap();
            let joined = fork().unwrap();
            if joined == 0 {
                assert_eq!(getpid(), Ok(2));
                assert_eq!(getppid(), Ok(0));
                exit(15);
            }
            assert_eq!(waitpid(joined, 0), Ok((joined, 15 << 8)));
            exit(0);
        }
        assert_eq!(waitpid(outside, 0), Ok((outside, 0)));
        write(release, b"x").unwrap();
        assert_eq!(waitpid(init, 0), Ok((init, 0)));
        assert_eq!(setns(target, CLONE_NEWPID), Err(ESRCH));
        exit(0);
    }
    assert_eq!(waitpid(creator, 0), Ok((creator, 0)));
    for fd in [original, receive, release] { close(fd).unwrap(); }
    write(1, b"Linux pidfd setns PID ok\n").unwrap();
}

fn pid_namespace_file() {
    use dcpu32_user::{exit, fork, getpid, open, pipe, read, readlink, EINVAL, ENOMEM, O_RDONLY};
    use dcpu32_user::linux_process::CLONE_NEWPID;
    let controller = fork().unwrap();
    if controller == 0 {
        let own = open(b"/proc/self/ns/pid", O_RDONLY).unwrap();
        let (receive, release) = pipe().unwrap();
        unshare(CLONE_NEWPID).unwrap();
        let init = fork().unwrap();
        if init == 0 {
            assert_eq!(getpid(), Ok(1));
            assert_eq!(setns(own, 0), Err(EINVAL));
            assert_eq!(read(receive, &mut [0]), Ok(1));
            exit(0);
        }
        let mut buffer = [0; 40];
        let path = pid_namespace_path(init, &mut buffer);
        let mut link = [0; 32];
        let n = readlink(path, &mut link).unwrap();
        let fd = open(path, O_RDONLY).unwrap();
        let inode = dcpu32_user::fstat(fd).unwrap().st_ino;
        assert!(link[..n].starts_with(b"pid:["));
        assert_eq!(core::str::from_utf8(&link[5..n-1]).unwrap().parse::<u64>(), Ok(inode));
        assert_ne!(inode, dcpu32_user::fstat(own).unwrap().st_ino);
        setns(own, 0).unwrap();
        setns(fd, CLONE_NEWPID).unwrap();
        let second = fork().unwrap();
        if second == 0 { assert_eq!(getpid(), Ok(2)); exit(0); }
        assert_eq!(waitpid(second, 0), Ok((second, 0)));
        let duplicate = dup(fd).unwrap();
        close(fd).unwrap();
        write(release, b"x").unwrap();
        assert_eq!(waitpid(init, 0), Ok((init, 0)));
        setns(own, 0).unwrap();
        assert_eq!(dcpu32_user::fstat(duplicate).unwrap().st_ino, inode);
        setns(duplicate, 0).unwrap();
        close(duplicate).unwrap();
        assert_eq!(fork(), Err(ENOMEM));
        exit(0);
    }
    assert_eq!(waitpid(controller, 0), Ok((controller, 0)));
    write(1, b"Linux proc PID namespace file ok\n").unwrap();
}

extern "C" fn unshare_user_namespace(_: *mut c_void) -> i32 {
    use dcpu32_user::{fork, getgid, getpid, getuid, umask, EINVAL, EPERM};
    use dcpu32_user::linux_process::{CLONE_NEWPID, CLONE_NEWUSER};
    let pid = getpid().unwrap();
    let both = CLONE_NEWUSER | CLONE_NEWPID;
    unshare(both).unwrap();
    assert_eq!(getpid(), Ok(pid));
    assert_eq!((getuid(), getgid()), (Ok(65534), Ok(65534)));
    assert_eq!(unshare(CLONE_NEWUSER), Err(EPERM));
    umask(0o077).unwrap();
    write_user_map(b"/proc/self/uid_map", b"42 1000 1\n").unwrap();
    write_user_map(b"/proc/self/setgroups", b"deny").unwrap();
    write_user_map(b"/proc/self/gid_map", b"43 1000 1\n").unwrap();
    // A second PID selection fails before changing the user's existing maps.
    assert_eq!(unshare(both), Err(EINVAL));
    assert_eq!((getuid(), getgid()), (Ok(42), Ok(43)));
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(getpid(), Ok(1));
        assert_eq!((getuid(), getgid()), (Ok(42), Ok(43)));
        dcpu32_user::exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    42
}

fn join_user_namespace() {
    use dcpu32_user::{exit, fork, fstat, getpid, getuid, open, pipe, read, readlink, EINVAL, EPERM, O_RDONLY};
    use dcpu32_user::linux_process::{CLONE_NEWPID, CLONE_NEWUSER};
    let controller = fork().unwrap();
    if controller == 0 {
        dcpu32_user::setgid(1000).unwrap();
        dcpu32_user::setuid(1000).unwrap();
        let outside = open(b"/proc/self/ns/user", O_RDONLY).unwrap();
        let (ready, announce) = pipe().unwrap();
        let (wait, release) = pipe().unwrap();
        let target = fork().unwrap();
        if target == 0 {
            unshare(CLONE_NEWUSER | CLONE_NEWPID).unwrap();
            write_user_map(b"/proc/self/uid_map", b"42 1000 1\n").unwrap();
            let init = fork().unwrap();
            if init == 0 {
                assert_eq!(getpid(), Ok(1));
                assert_eq!(read(wait, &mut [0]), Ok(1));
                exit(0);
            }
            write(announce, &init.to_le_bytes()).unwrap();
            assert_eq!(waitpid(init, 0), Ok((init, 0)));
            exit(0);
        }
        let mut bytes = [0; 4];
        assert_eq!(read(ready, &mut bytes), Ok(4));
        let init = u32::from_le_bytes(bytes);
        let target_fd = pidfd_open(target as i32, 0).unwrap();
        let init_fd = pidfd_open(init as i32, 0).unwrap();
        let mut path = [0; 48];
        let n = unsafe { dcpu32_user::ffi::snprintf(path.as_mut_ptr().cast(), path.len(), c"/proc/%u/ns/user".as_ptr(), target) };
        let path = &path[..n as usize];
        let file = open(path, O_RDONLY).unwrap();
        let mut tag = [0; 32];
        let n = readlink(path, &mut tag).unwrap();
        let text = core::str::from_utf8(&tag[..n]).unwrap();
        let inode = text.strip_prefix("user:[").unwrap().strip_suffix(']').unwrap().parse::<u64>().unwrap();
        assert_eq!(fstat(file).unwrap().st_ino, inode);
        let duplicate = dup(file).unwrap();
        close(file).unwrap();
        assert_eq!(setns(target_fd, CLONE_NEWUSER | CLONE_NEWPID), Err(EPERM));
        assert_eq!(getuid(), Ok(1000));
        let joiner = fork().unwrap();
        if joiner == 0 {
            setns(init_fd, CLONE_NEWUSER | CLONE_NEWPID).unwrap();
            assert_eq!(getuid(), Ok(42));
            assert_eq!(setns(duplicate, 0), Err(EINVAL));
            assert_eq!(setns(outside, CLONE_NEWUSER), Err(EPERM));
            let child = fork().unwrap();
            if child == 0 {
                assert_eq!(getpid(), Ok(2));
                exit(0);
            }
            assert_eq!(waitpid(child, 0), Ok((child, 0)));
            exit(0);
        }
        assert_eq!(waitpid(joiner, 0), Ok((joiner, 0)));
        write(release, b"x").unwrap();
        assert_eq!(waitpid(target, 0), Ok((target, 0)));
        assert_eq!(setns(target_fd, CLONE_NEWUSER), Err(ESRCH));
        assert_eq!(setns(duplicate, CLONE_NEWPID), Err(EINVAL));
        setns(duplicate, 0).unwrap();
        close(duplicate).unwrap();
        assert_eq!(getuid(), Ok(42));
        exit(0);
    }
    assert_eq!(waitpid(controller, 0), Ok((controller, 0)));
    write(1, b"Linux setns user ok\n").unwrap();
}

fn large_user_map() {
    use dcpu32_user::{exit, fork, pipe, read, EINVAL};
    let (ready, announce) = pipe().unwrap();
    let (wait, release) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        unshare(dcpu32_user::linux_process::CLONE_NEWUSER).unwrap();
        write(announce, b"r").unwrap();
        read(wait, &mut [0]).unwrap();
        dcpu32_user::setuid(339).unwrap();
        assert_eq!(dcpu32_user::getuid(), Ok(339));
        exit(0);
    }
    read(ready, &mut [0]).unwrap();
    let mut path = [0; 48];
    let len = unsafe { dcpu32_user::ffi::snprintf(path.as_mut_ptr().cast(), path.len(), c"/proc/%u/uid_map".as_ptr(), child) };
    let path = &path[..len as usize];
    let mut map = [0; 4096];
    let mut end = 0;
    for id in 0..340u32 {
        let n = unsafe { dcpu32_user::ffi::snprintf(map[end..].as_mut_ptr().cast(), map.len() - end, c"%u %u 1\n".as_ptr(), id, id) };
        assert!(n > 0);
        end += n as usize;
    }
    let extra = b"340 340 1\n";
    map[end..end + extra.len()].copy_from_slice(extra);
    assert_eq!(write_user_map(path, &map[..end + extra.len()]), Err(EINVAL));
    assert_eq!(write_user_map(path, &map[..end]), Ok(end));
    write(release, b"r").unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    for fd in [ready, announce, wait, release] { close(fd).unwrap(); }
}

fn private_user_namespace() {
    use dcpu32_user::{fchown, open_mode, O_CREAT, O_RDWR};
    for (name, id) in [(b"/tmp/userns-owned".as_slice(), 1000), (b"/tmp/userns-foreign", 0)] {
        let fd = open_mode(name, O_CREAT | O_RDWR, 0).unwrap();
        fchown(fd, id, id).unwrap();
        close(fd).unwrap();
    }
    let parent = dcpu32_user::fork().unwrap();
    if parent == 0 {
        dcpu32_user::setgid(1000).unwrap();
        dcpu32_user::setuid(1000).unwrap();
        assert_eq!(unshare(dcpu32_user::linux_process::CLONE_NEWPID), Err(dcpu32_user::EPERM));
        let top = unsafe { ptr::addr_of_mut!(CHILD.0).cast::<u8>().add(16384) };
        let flags = SIGCHLD | dcpu32_user::linux_process::CLONE_NEWUSER as i32;
        let child = unsafe { clone(user_namespace_child, top, flags, ptr::null_mut()) };
        assert!(child > 0);
        assert_eq!(waitpid(child, 0), Ok((child, 41 << 8)));
        dcpu32_user::umask(0o022).unwrap();
        let share_fs = SIGCHLD | dcpu32_user::linux_process::CLONE_FS as i32;
        let child = unsafe { clone(unshare_user_namespace, top, share_fs, ptr::null_mut()) };
        assert!(child > 0);
        assert_eq!(waitpid(child, 0), Ok((child, 42 << 8)));
        assert_eq!(dcpu32_user::umask(0o022), Ok(0o022));
        assert_eq!(dcpu32_user::getuid(), Ok(1000));
        dcpu32_user::exit(0);
    }
    assert_eq!(waitpid(parent, 0), Ok((parent, 0)));
    write(1, b"Linux user namespace ok\n").unwrap();
}

extern "C" fn pid_namespace_worker(_: *mut c_void) -> i32 {
    assert_eq!(unshare(dcpu32_user::linux_process::CLONE_NEWUSER), Err(dcpu32_user::EINVAL));
    assert_eq!(dcpu32_user::getpid(), Ok(1));
    STATE.store(unsafe { gettid() } as u32, Ordering::Release);
    0
}

extern "C" fn pid_namespace_child(outer_pidfd: *mut c_void) -> i32 {
    use dcpu32_user::{fork, getpid, getppid, readlink};
    assert_eq!(getpid(), Ok(1));
    assert_eq!(getppid(), Ok(0));
    assert_eq!(pidfd_send_signal(outer_pidfd as i32, 0, None, 0), Err(ESRCH));
    assert!(matches!(dcpu32_user::stat(b"/proc/2"), Err(dcpu32_user::ENOENT)));
    assert_eq!(unsafe { gettid() }, 1);
    assert_eq!(dcpu32_user::setsid(), Ok(1));
    let mut name = [0; 16];
    assert_eq!(readlink(b"/proc/self", &mut name), Ok(1));
    assert_eq!(name[0], b'1');
    assert_eq!(dcpu32_user::stat(b"/proc/self").unwrap().st_ino,
               dcpu32_user::stat(b"/proc/1").unwrap().st_ino);
    let local = fork().unwrap();
    if local == 0 {
        assert_eq!(getpid(), Ok(2));
        assert_eq!(getppid(), Ok(1));
        assert_eq!(dcpu32_user::getsid(0), Ok(1));
        dcpu32_user::setpgid(0, 0).unwrap();
        assert_eq!(dcpu32_user::getpgrp(), Ok(2));
        assert_eq!(readlink(b"/proc/self", &mut name), Ok(1));
        assert_eq!(name[0], b'2');
        dcpu32_user::exit(19);
    }
    assert_eq!(local, 2);
    let fd = pidfd_open(local, 0).unwrap();
    assert_eq!(waitpid(local, 0), Ok((2, 19 << 8)));
    assert_eq!(pidfd_send_signal(fd, 0, None, 0), Err(ESRCH));
    close(fd).unwrap();
    STATE.store(0, Ordering::Relaxed);
    let top = unsafe { ptr::addr_of_mut!(PRIVATE.0).cast::<u8>().add(16384) };
    let tid = unsafe { clone(pid_namespace_worker, top, 0x10f00, ptr::null_mut()) };
    assert_eq!(tid, 3);
    while STATE.load(Ordering::Acquire) == 0 { sched_yield().unwrap(); }
    assert_eq!(STATE.load(Ordering::Acquire), tid as u32);
    37
}

extern "C" fn child(parent: *mut c_void) -> i32 {
    assert_eq!(dcpu32_user::utsname::uname().unwrap().nodename(), b"parent");
    sethostname(b"child").unwrap();
    let mask = signal::signal_bit(SIGUSR1).unwrap();
    let info = signal::sigwaitinfo(mask).unwrap();
    assert_eq!((info.si_signo, info.si_code), (SIGUSR1, signal::SI_QUEUE));
    assert_eq!(unsafe { info.si_value.sival_int }, 2718);
    setns(parent as i32, CLONE_NEWUTS).unwrap();
    assert_eq!(dcpu32_user::utsname::uname().unwrap().nodename(), b"parent");
    sethostname(b"joined").unwrap();
    dcpu32_user::setuid(65534).unwrap();
    assert_eq!(sethostname(b"forbidden"), Err(dcpu32_user::EPERM));
    let sysname = dcpu32_user::open(b"/dev/sysname", dcpu32_user::O_WRONLY).unwrap();
    assert_eq!(
        dcpu32_user::write(sysname, b"forbidden"),
        Err(dcpu32_user::EPERM)
    );
    close(sysname).unwrap();
    assert_eq!(unshare(CLONE_NEWUTS), Err(dcpu32_user::EPERM));
    assert_eq!(setns(parent as i32, CLONE_NEWUTS), Err(dcpu32_user::EPERM));
    STATE.store(9, Ordering::SeqCst);
    42
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    dcpu32_user::exit(run())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    if let Some(location) = info.location() {
        let line = location.line();
        let _ = write(2, b"linux-process-probe failed on line ");
        let _ = write(
            2,
            &[
                b'0' + (line / 100 % 10) as u8,
                b'0' + (line / 10 % 10) as u8,
                b'0' + (line % 10) as u8,
                b'\n',
            ],
        );
    }
    dcpu32_user::exit(127)
}

fn shared_futex_across_fork() {
    use dcpu32_user::vm::{mmap, munmap, MAP_ANONYMOUS, MAP_SHARED, PAGE_SIZE, PROT_READ, PROT_WRITE};
    let size = PAGE_SIZE as usize;
    let page = unsafe {
        mmap(ptr::null_mut(), size, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0)
    }.unwrap();
    let word = page.cast::<u32>();
    let child = dcpu32_user::fork().unwrap();
    if child == 0 {
        assert_eq!(futex(word, 0, 0, &Timespec::new(5, 0)), Ok(0));
        dcpu32_user::exit(0);
    }
    loop {
        assert_eq!(futex(word, 129, 1, ptr::null()), Ok(0));
        if futex(word, 1, 1, ptr::null()).unwrap() == 1 { break; }
        sched_yield().unwrap();
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    unsafe { munmap(page, size) }.unwrap();
}

fn mount_namespace_handles() {
    use dcpu32_user::{fstat, open, readlink, O_RDONLY};
    use dcpu32_user::linux_process::CLONE_NEWNS;
    const PATH: &[u8] = b"/proc/self/ns/mnt";
    let original = open(PATH, O_RDONLY).unwrap();
    let parent = pidfd_open(dcpu32_user::getpid().unwrap() as i32, 0).unwrap();
    let before = fstat(original).unwrap();
    let child = dcpu32_user::fork().unwrap();
    if child == 0 {
        unshare(CLONE_NEWNS | CLONE_NEWUTS).unwrap();
        let private = open(PATH, O_RDONLY).unwrap();
        let changed = fstat(private).unwrap();
        assert_eq!(before.st_dev, changed.st_dev);
        assert_ne!(before.st_ino, changed.st_ino);
        let mut text = [0; 24];
        let n = readlink(PATH, &mut text).unwrap();
        assert!(text[..n].starts_with(b"mnt:["));
        assert_eq!(setns(original, CLONE_NEWUTS), Err(dcpu32_user::EINVAL));
        assert_eq!(setns(parent, 0), Err(dcpu32_user::EINVAL));
        setns(parent, CLONE_NEWNS | CLONE_NEWUTS).unwrap();
        let restored = open(PATH, O_RDONLY).unwrap();
        assert_eq!(fstat(restored).unwrap().st_ino, before.st_ino);
        setns(private, 0).unwrap();
        dcpu32_user::setuid(1234).unwrap();
        assert_eq!(setns(original, CLONE_NEWNS), Err(dcpu32_user::EPERM));
        dcpu32_user::exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    let current = open(PATH, O_RDONLY).unwrap();
    assert_eq!(fstat(current).unwrap().st_ino, before.st_ino);
    close(current).unwrap();
    close(original).unwrap();
    close(parent).unwrap();
}

fn pivot_mount_tree() {
    use dcpu32_user::{bind_mount, mkdir, pivot_root, stat, symlink};
    use dcpu32_user::linux_process::CLONE_NEWNS;
    let original = stat(b"/etc/passwd").unwrap();
    let child = dcpu32_user::fork().unwrap();
    if child == 0 {
        unshare(CLONE_NEWNS).unwrap();
        mkdir(b"/tmp/newroot", 0o755).unwrap();
        mkdir(b"/tmp/newroot/old", 0o755).unwrap();
        for _ in 0..20 {
            bind_mount(b"/tmp/newroot", b"/tmp/newroot").unwrap();
        }
        symlink(b"/old/etc/passwd", b"/tmp/newroot/passwd").unwrap();
        pivot_root(b"/tmp/newroot", b"/tmp/newroot/old").unwrap();
        let mut cwd = [0; 64];
        assert_eq!(dcpu32_user::getcwd(&mut cwd).unwrap(), b"/");
        assert_eq!(stat(b"old/etc/passwd").unwrap().st_ino, original.st_ino);
        assert_eq!(stat(b"/etc/passwd").err(), Some(dcpu32_user::ENOENT));
        for path in [b"/old/etc/passwd".as_slice(), b"/../../passwd", b"/old/../passwd"] {
            assert_eq!(stat(path).unwrap().st_ino, original.st_ino);
        }
        dcpu32_user::exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(stat(b"/etc/passwd").unwrap().st_ino, original.st_ino);
    assert_eq!(stat(b"/old/etc/passwd").err(), Some(dcpu32_user::ENOENT));
}

fn run() -> i32 {
    pid_namespace_file();
    pidfd_namespace_for_children();
    large_user_map();
    private_user_namespace();
    join_user_namespace();
    pivot_mount_tree();
    write(1, b"Linux mount pivot ok\n").unwrap();
    mount_namespace_handles();
    shared_futex_across_fork();
    use dcpu32_user::ffi::{syscall, __dcpu_errno_location};
    unsafe {
        let time32 = [0i32, 1000];
        let time64 = [0i64, 1000];
        for (number, timeout) in [(98, time32.as_ptr().cast::<c_void>()), (422, time64.as_ptr().cast::<c_void>())] {
            assert_eq!(syscall(number, STATE.as_ptr(), 0u32, 0u32, timeout), -1);
            assert_eq!(*__dcpu_errno_location(), ETIMEDOUT as i32);
            assert_eq!(syscall(number, STATE.as_ptr(), 129u32, 1u32), 0);
        }
        let invalid = [0i64, 1i64 << 32];
        assert_eq!(syscall(422, STATE.as_ptr(), 0u32, 0u32, invalid.as_ptr()), -1);
        assert_eq!(*__dcpu_errno_location(), dcpu32_user::EINVAL as i32);
    }
    assert_eq!(futex(STATE.as_ptr(), 128, 1, ptr::null()), Err(EAGAIN));
    assert_eq!(
        futex(STATE.as_ptr(), 0, 0, &Timespec::new(0, 1000)),
        Err(ETIMEDOUT)
    );
    assert_eq!(
        futex(1 as *const u32, 0, 0, ptr::null()),
        Err(dcpu32_user::EINVAL)
    );
    assert_eq!(
        futex(ptr::null(), 0, 0, ptr::null()),
        Err(dcpu32_user::EFAULT)
    );
    assert_eq!(
        futex(STATE.as_ptr(), 0, 0, 1 as *const Timespec),
        Err(dcpu32_user::EFAULT)
    );
    let thread_top = unsafe { ptr::addr_of_mut!(THREAD.0).cast::<u8>().add(16384) };
    assert!(unsafe { clone(thread, thread_top, 0x10f00, ptr::null_mut()) } > 0);
    while STATE.load(Ordering::SeqCst) != 1 {
        sched_yield().unwrap();
    }
    while futex(STATE.as_ptr(), 129, 1, ptr::null()).unwrap() == 0 {
        sched_yield().unwrap();
    }
    while STATE.load(Ordering::SeqCst) != 2 {
        sched_yield().unwrap();
    }

    assert_eq!(unsafe { syscall(97, CLONE_NEWUTS) }, 0);
    assert_eq!(unsafe { syscall(161, b"retained".as_ptr(), 8usize) }, 0);
    let namespace = b"/proc/self/ns/uts";
    let old_namespace = dcpu32_user::open(namespace, dcpu32_user::O_RDONLY).unwrap();
    let stat = dcpu32_user::stat(namespace).unwrap();
    assert_eq!(
        dcpu32_user::fstat(old_namespace).unwrap().st_ino,
        stat.st_ino
    );
    let mut before = [0; 32];
    let before_len = dcpu32_user::readlink(namespace, &mut before).unwrap();
    assert!(before[..before_len].starts_with(b"uts:["));
    unshare(CLONE_NEWUTS).unwrap();
    assert_ne!(dcpu32_user::stat(namespace).unwrap().st_ino, stat.st_ino);
    sethostname(b"second").unwrap();
    assert_eq!(unsafe { syscall(268, old_namespace, 0u32) }, 0);
    assert_eq!(
        dcpu32_user::utsname::uname().unwrap().nodename(),
        b"retained"
    );
    close(old_namespace).unwrap();
    let sysname = dcpu32_user::open(b"/dev/sysname", dcpu32_user::O_WRONLY).unwrap();
    assert_eq!(dcpu32_user::write(sysname, b"file-name"), Ok(9));
    close(sysname).unwrap();
    assert_eq!(
        dcpu32_user::utsname::uname().unwrap().nodename(),
        b"file-name"
    );
    let sysname = dcpu32_user::open(b"/dev/sysname", dcpu32_user::O_RDONLY).unwrap();
    let mut name = [0; 64];
    assert_eq!(dcpu32_user::read(sysname, &mut name), Ok(9));
    assert_eq!(&name[..9], b"file-name");
    close(sysname).unwrap();
    sethostname(b"parent").unwrap();
    assert_eq!(sethostname(&[b'x'; 65]), Err(dcpu32_user::EINVAL));
    let self_fd = pidfd_open(dcpu32_user::getpid().unwrap() as i32, 0).unwrap();
    dcpu32_user::chdir(b"/").unwrap();
    dcpu32_user::umask(0o022).unwrap();
    let private_top = unsafe { ptr::addr_of_mut!(PRIVATE.0).cast::<u8>().add(16384) };
    assert!(
        unsafe {
            clone(
                private_thread,
                private_top,
                0x10900 | CLONE_NEWUTS as i32,
                self_fd as *mut c_void,
            )
        } > 0
    );
    while STATE.load(Ordering::SeqCst) != 3 {
        sched_yield().unwrap();
    }
    assert_eq!(dcpu32_user::getcwd(&mut [0; 16]).unwrap(), b"/");
    assert_eq!(dcpu32_user::current_umask(), Ok(0o022));
    assert_eq!(fcntl(self_fd, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_eq!(dcpu32_user::utsname::uname().unwrap().nodename(), b"parent");
    let mask = signal::signal_bit(SIGUSR1).unwrap();
    signal::sigprocmask(signal::SIG_BLOCK, Some(mask)).unwrap();
    let procfd = dcpu32_user::open(b"/proc/self", dcpu32_user::O_DIRECTORY).unwrap();
    pidfd_send_signal(procfd, SIGUSR1, None, 0).unwrap();
    assert_eq!(signal::sigwait(mask), Ok(SIGUSR1));
    close(procfd).unwrap();
    let top = unsafe { ptr::addr_of_mut!(CHILD.0).cast::<u8>().add(16384) };
    let parent = dcpu32_user::getpid().unwrap();
    let saved = signal::sigaction(SIGUSR1, Some(signal::SigAction::DEFAULT)).unwrap();
    use dcpu32_user::sysv_shared_memory as shm;
    let segment = shm::shmget(shm::IPC_PRIVATE, 4, 0o600).unwrap();
    let mut launch = (parent, segment);
    for share_signals in [false, true] {
        let flags = SIGCHLD | dcpu32_user::linux_process::CLONE_VM as i32
            | if share_signals { dcpu32_user::linux_process::CLONE_SIGHAND as i32 } else { 0 };
        let pid = unsafe { clone(shared_vm_child, top, flags, ptr::addr_of_mut!(launch).cast()) };
        assert!(pid > 0);
        assert_eq!(waitpid(pid, 0), Ok((pid, 29 << 8)));
        let pointer = SHARED_MAPPING.swap(0, Ordering::Acquire) as *mut u32;
        assert!(!pointer.is_null());
        assert_eq!(unsafe { pointer.read_volatile() }, pid as u32);
        assert_eq!(shm::status(segment).unwrap().attachments, 1);
        unsafe { shm::shmdt(pointer.cast()).unwrap() };
        assert_eq!(signal::sigaction(SIGUSR1, None).unwrap().is_ignored(), share_signals);
    }
    shm::remove(segment).unwrap();
    signal::sigaction(SIGUSR1, Some(saved)).unwrap();
    let pid = unsafe { clone(pid_namespace_child, top, SIGCHLD | dcpu32_user::linux_process::CLONE_NEWPID as i32, self_fd as *mut c_void) };
    assert!(pid > 1);
    assert_eq!(waitpid(pid, 0), Ok((pid, 37 << 8)));
    let pid = unsafe {
        clone(
            child,
            top,
            SIGCHLD | CLONE_NEWUTS as i32,
            self_fd as *mut c_void,
        )
    };
    assert!(pid > 0);
    let fd = pidfd_open(pid, 0).unwrap();
    assert_eq!(fcntl(fd, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    let alias = dup(fd).unwrap();
    close(fd).unwrap();
    let mut list = [PollFd::new(alias, POLLIN)];
    assert_eq!(poll(&mut list, 0), Ok(0));
    pidfd_send_signal(alias, 0, None, 0).unwrap();
    let info = signal::SigInfo {
        si_signo: SIGUSR1,
        si_code: signal::SI_QUEUE,
        si_pid: dcpu32_user::getpid().unwrap() as i32,
        si_uid: dcpu32_user::getuid().unwrap(),
        si_value: signal::SigValue { sival_int: 2718 },
        ..signal::SigInfo::EMPTY
    };
    pidfd_send_signal(alias, SIGUSR1, Some(&info), 0).unwrap();
    assert_eq!(poll(&mut list, 5000), Ok(1));
    assert_ne!(list[0].revents & POLLIN, 0);
    assert_eq!(waitpid(pid, 0), Ok((pid, 42 << 8)));
    assert_eq!(poll(&mut list, 0), Ok(1));
    assert_eq!(list[0].revents & (POLLIN | POLLHUP), POLLIN | POLLHUP);
    assert_eq!(pidfd_send_signal(alias, 0, None, 0), Err(ESRCH));
    close(alias).unwrap();
    let pid=unsafe {clone(fs_child,top,SIGCHLD|0x600,self_fd as *mut c_void)};
    assert!(pid>0);
    assert_eq!(waitpid(pid,0),Ok((pid,23<<8)));
    assert_eq!(dcpu32_user::getcwd(&mut [0;16]).unwrap(), b"/proc");
    assert_eq!(dcpu32_user::current_umask(), Ok(0o077));
    assert_eq!(close(self_fd),Err(dcpu32_user::EBADF));
    assert_eq!(dcpu32_user::utsname::uname().unwrap().nodename(), b"joined");
    assert_eq!(STATE.load(Ordering::SeqCst), 3);
    let result = b"Linux futex clone pidfd ok\n";
    i32::from(write(1, result) != Ok(result.len()))
}
