#![no_std]
#![no_main]

use core::{mem::MaybeUninit, ptr};
use dcpu32_os_abi::sync::{NO_DEADLINE, RELEASE_WORD, WAIT_WORD, WAKE_WORD};
use dcpu32_user::{
    close, exit, ffi, fork, ftruncate, shm_open, shm_unlink, waitpid, write,
    process::{set_scheduling, snapshot_long, ProcessStatus, SchedParam, WaitChannel, MAX_TASKS,
              SCHED_FIFO, SCHED_OTHER, SCHED_RR},
    semaphore::{Semaphore, SEM_VALUE_MAX},
    signal::{kill, sigaction, SigAction, SIGUSR1},
    time::{clock_gettime, monotonic_micros, nanosleep, Timespec, CLOCK_MONOTONIC, CLOCK_REALTIME},
    vm::{mmap, mprotect, munmap, MAP_ANONYMOUS, MAP_PRIVATE, MAP_SHARED, PAGE_SIZE, PROT_READ, PROT_WRITE},
    EAGAIN, EINTR, EINVAL, EOVERFLOW, ETIMEDOUT, O_CREAT, O_EXCL, O_RDWR, WNOHANG,
};

dcpu32_user::entry!(run);

#[path = "probes/named_semaphores.rs"]
mod named_semaphores;
#[path = "probes/pthread_mutex.rs"]
mod pthread_mutex;
#[path = "probes/pthread_condition.rs"]
mod pthread_condition;

const PAGE: usize = PAGE_SIZE as usize;
const RW: u32 = PROT_READ | PROT_WRITE;
const EFAULT: u32 = 14;

fn until_blocked(pid: i32) {
    let start = monotonic_micros().unwrap();
    let mut tasks = [ProcessStatus::EMPTY; MAX_TASKS];
    loop {
        if waitpid(pid, WNOHANG) != Ok((0, 0)) {
            let _ = write(2, b"waiter exited before blocking\n");
            panic!();
        }
        let count = snapshot_long(&mut tasks).unwrap();
        if tasks[..count].iter().any(|task|
            task.pid == pid as u32 && task.detail.is_some_and(|detail| detail.wait == WaitChannel::Word)
        ) {
            return;
        }
        assert!(monotonic_micros().unwrap() - start < 1_000_000);
        nanosleep(Timespec::new(0, 1_000_000), None).unwrap();
    }
}

fn after_ten_milliseconds(clock: i32) -> Timespec {
    let now = clock_gettime(clock).unwrap();
    let nanos = now.tv_nsec + 10_000_000;
    Timespec::new(now.tv_sec + i64::from(nanos / 1_000_000_000), nanos % 1_000_000_000)
}

fn try_and_timed_operations() {
    assert!(matches!(Semaphore::new(SEM_VALUE_MAX + 1), Err(EINVAL)));
    let max = Semaphore::new(SEM_VALUE_MAX).unwrap();
    assert_eq!(max.post(), Err(EOVERFLOW));
    assert_eq!(max.value(), SEM_VALUE_MAX);

    let sem = Semaphore::new(1).unwrap();
    assert_eq!(sem.timed_wait(Timespec::new(-1, 0)), Ok(()));
    assert_eq!(sem.try_wait(), Err(EAGAIN));
    assert_eq!(sem.timed_wait(Timespec::new(-1, 0)), Err(ETIMEDOUT));
    assert_eq!(sem.timed_wait(Timespec::new(0, 1_000_000_000)), Err(EINVAL));
    assert_eq!(sem.clock_wait(-1, Timespec::default()), Err(EINVAL));
    for clock in [CLOCK_MONOTONIC, CLOCK_REALTIME] {
        let deadline = after_ten_milliseconds(clock);
        assert_eq!(sem.clock_wait(clock, deadline), Err(ETIMEDOUT));
        let now = clock_gettime(clock).unwrap();
        assert!((now.tv_sec, now.tv_nsec) >= (deadline.tv_sec, deadline.tv_nsec));
    }
    assert_eq!(sem.post(), Ok(()));
    assert_eq!(sem.wait(), Ok(()));

    let mut c_sem = MaybeUninit::uninit();
    let mut value = -1;
    unsafe {
        assert_eq!(ffi::sem_init(c_sem.as_mut_ptr(), 0, 1), 0);
        let sem = c_sem.as_mut_ptr();
        assert_eq!(ffi::sem_getvalue(sem, &mut value), 0);
        assert_eq!(value, 1);
        assert_eq!(ffi::sem_wait(sem), 0);
        assert_eq!(ffi::sem_trywait(sem), -1);
        assert_eq!(ffi::__dcpu_errno_location().read(), EAGAIN as i32);
        assert_eq!(ffi::sem_post(sem), 0);
        assert_eq!(ffi::sem_clockwait(sem, CLOCK_MONOTONIC, &Timespec::default()), 0);
        assert_eq!(ffi::sem_timedwait(sem, &Timespec::default()), -1);
        assert_eq!(ffi::__dcpu_errno_location().read(), ETIMEDOUT as i32);
        assert_eq!(ffi::sem_destroy(sem), 0);
    }
}

extern "C" fn caught(_: i32) {}

fn shared_waits() {
    let name = b"/semaphore-probe";
    let fd = shm_open(name, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    ftruncate(fd, PAGE as i64).unwrap();
    let original = unsafe { mmap(ptr::null_mut(), PAGE, RW, MAP_SHARED, fd, 0) }.unwrap();
    let address = original.cast::<Semaphore>();
    unsafe { address.write(Semaphore::new(0).unwrap()) };
    let sem = unsafe { &*address };
    sigaction(SIGUSR1, Some(SigAction::handler(caught, 0, 0))).unwrap();

    let mut children = [0; 3];
    for (index, child) in children.iter_mut().enumerate() {
        *child = fork().unwrap();
        if *child == 0 {
            let alias = unsafe { mmap(ptr::null_mut(), PAGE, RW, MAP_SHARED, fd, 0) }.unwrap();
            assert_ne!(alias, original);
            unsafe { munmap(original, PAGE) }.unwrap();
            close(fd).unwrap();
            let parent_sem = unsafe { &*alias.cast::<Semaphore>() };
            let distant = Timespec::new(i64::MAX, 999_999_999);
            match index {
                0 => assert_eq!(parent_sem.clock_wait(CLOCK_MONOTONIC, distant), Ok(())),
                1 => assert_eq!(parent_sem.wait(), Err(EINTR)),
                _ => assert_eq!(unsafe { ffi::sem_timedwait(parent_sem, &distant) }, 0),
            }
            unsafe { munmap(alias, PAGE) }.unwrap();
            exit(0);
        }
        until_blocked(*child);
    }
    shm_unlink(name).unwrap();
    close(fd).unwrap();
    let [monotonic, interrupted, realtime] = children;
    kill(interrupted, SIGUSR1).unwrap();
    assert_eq!(waitpid(interrupted, 0), Ok((interrupted, 0)));
    assert_eq!(set_scheduling(monotonic, Some(SCHED_RR), SchedParam { sched_priority: 5 }), Ok(SCHED_OTHER));
    assert_eq!(set_scheduling(realtime, Some(SCHED_FIFO), SchedParam { sched_priority: 10 }), Ok(SCHED_OTHER));
    assert_eq!(set_scheduling(0, Some(SCHED_FIFO), SchedParam { sched_priority: 15 }), Ok(SCHED_OTHER));
    sem.post().unwrap();
    let stolen = sem.try_wait();
    set_scheduling(0, Some(SCHED_OTHER), SchedParam { sched_priority: 0 }).unwrap();
    if stolen.is_ok() {
        // Let both children exit so a regression reports failure without leaving a blocked child.
        let _ = write(2, b"sem_trywait took a posted waiter token\n");
        sem.post().unwrap();
    }
    let (first, status) = waitpid(-1, 0).unwrap();
    assert_eq!(status, 0);
    assert_eq!(first, realtime);
    until_blocked(monotonic);
    assert_eq!(waitpid(monotonic, WNOHANG), Ok((0, 0)));
    sem.post().unwrap();
    assert_eq!(waitpid(monotonic, 0), Ok((monotonic, 0)));
    assert_eq!(stolen, Err(EAGAIN));
    assert_eq!(sem.value(), 0);
    sem.post().unwrap();
    assert_eq!(sem.try_wait(), Ok(()));
    unsafe { munmap(original, PAGE) }.unwrap();
}

fn raw_word_validation() {
    let page = unsafe { mmap(ptr::null_mut(), PAGE, RW, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) }.unwrap();
    let address = page as u32;
    let compare = unsafe { dcpu32_guest::syscall(WAIT_WORD, address, [1, NO_DEADLINE, 0, 0]) };
    assert_ne!(compare.status, 0);
    assert_eq!(compare.words[0], EAGAIN);
    let misaligned = unsafe { dcpu32_guest::syscall(WAKE_WORD, address + 1, [1, 0, 0, 0]) };
    assert_ne!(misaligned.status, 0);
    assert_eq!(misaligned.words[0], EINVAL);
    unsafe { page.cast::<u32>().write_volatile(19) };
    unsafe { mprotect(page, PAGE, PROT_READ) }.unwrap();
    let readonly = unsafe { dcpu32_guest::syscall(WAKE_WORD, address, [1, 0, 0, 0]) };
    assert_ne!(readonly.status, 0);
    assert_eq!(readonly.words[0], EFAULT);
    let release = unsafe { dcpu32_guest::syscall(RELEASE_WORD, address, [19, 0, 0, 0]) };
    assert_ne!(release.status, 0);
    assert_eq!(release.words[0], EFAULT);
    assert_eq!(unsafe { page.cast::<u32>().read_volatile() }, 19);
    unsafe { munmap(page, PAGE) }.unwrap();
    let absent = unsafe { dcpu32_guest::syscall(WAKE_WORD, address, [1, 0, 0, 0]) };
    assert_ne!(absent.status, 0);
    assert_eq!(absent.words[0], EFAULT);
}

fn check_worker_names(dir: i32) {
    use dcpu32_user::{
        config::{fpathconf, pathconf, PC_NAME_MAX},
        fstat, fstatvfs, linkat, mkdirat, openat, readlinkat, renameat, statvfs, symlinkat, unlinkat,
        AT_REMOVEDIR,
    };

    let initial = fstatvfs(dir).unwrap();
    assert_eq!(statvfs(b"/tmp"), Ok(initial));
    let name_max = Some(initial.f_namemax as i32);
    assert_eq!(pathconf(b"/tmp", PC_NAME_MAX), Ok(name_max));
    assert_eq!(fpathconf(dir, PC_NAME_MAX), Ok(name_max));
    assert_eq!(fpathconf(-1, PC_NAME_MAX), Err(dcpu32_user::EBADF));
    mkdirat(dir, b"worker-names", 0o755).unwrap();
    let subdir = openat(dir, b"worker-names", dcpu32_user::O_DIRECTORY, 0).unwrap();
    renameat(dir, b"worker-io", subdir, b"shared").unwrap();
    linkat(subdir, b"shared", dir, b"worker-io", 0).unwrap();
    unlinkat(subdir, b"shared", 0).unwrap();
    let fd = openat(subdir, b"old", O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    write(fd, b"x").unwrap();
    renameat(subdir, b"old", subdir, b"new").unwrap();
    linkat(subdir, b"new", subdir, b"alias", 0).unwrap();
    assert_eq!(fstat(fd).unwrap().st_nlink, 2);
    symlinkat(b"new", subdir, b"sym").unwrap();
    let mut target = [0; 3];
    assert_eq!(readlinkat(subdir, b"sym", &mut target), Ok(3));
    assert_eq!(&target, b"new");
    let mut resolved = [0; 64];
    assert_eq!(dcpu32_user::realpath(b"worker-names/sym", &mut resolved).unwrap(), b"/tmp/worker-names/new");
    assert_eq!(dcpu32_user::realpath(b"worker-names/missing", &mut resolved), Err(dcpu32_user::ENOENT));
    assert_eq!(dcpu32_user::realpath_allow_missing(b"worker-names/missing", &mut resolved).unwrap(),
               b"/tmp/worker-names/missing");
    assert_eq!(dcpu32_user::realpath_allow_missing(b"worker-names/missing/child", &mut resolved), Err(dcpu32_user::ENOENT));
    dcpu32_user::unlink(b"/tmp/worker-names/sym").unwrap();
    unlinkat(subdir, b"new", 0).unwrap();
    dcpu32_user::remove(b"/tmp/worker-names/alias").unwrap();
    assert_eq!(fstat(fd).unwrap().st_nlink, 0);
    assert_eq!(fstatvfs(fd).unwrap().f_bfree + 1, initial.f_bfree);
    let mut byte = [0];
    assert_eq!(dcpu32_user::pread(fd, &mut byte, 0), Ok(1));
    assert_eq!(&byte, b"x");
    close(fd).unwrap();
    close(subdir).unwrap();
    unlinkat(dir, b"worker-names", AT_REMOVEDIR).unwrap();
    assert_eq!(fstatvfs(dir), Ok(initial));
}

fn check_worker_advice(dir: i32, file: i32) {
    use dcpu32_user::{mkfifoat, openat, read, unlinkat, O_NONBLOCK, O_RDONLY, O_WRONLY, POSIX_FADV_NORMAL};

    mkfifoat(dir, b"worker-fifo", 0o666).unwrap();
    let reader = openat(dir, b"worker-fifo", O_RDONLY | O_NONBLOCK, 0).unwrap();
    let writer = openat(dir, b"worker-fifo", O_WRONLY | O_NONBLOCK, 0).unwrap();
    unlinkat(dir, b"worker-fifo", 0).unwrap();
    let errno = ffi::__dcpu_errno_location();
    let saved = unsafe { errno.replace(dcpu32_user::ENOENT as i32) };
    assert_eq!(ffi::posix_fadvise(file, 1 << 32, 1 << 33, POSIX_FADV_NORMAL), 0);
    assert_eq!(ffi::posix_fadvise(file, 0, -(1i64 << 32), POSIX_FADV_NORMAL), EINVAL as i32);
    assert_eq!(ffi::posix_fadvise(reader, 0, 0, POSIX_FADV_NORMAL), dcpu32_user::ESPIPE as i32);
    assert_eq!(write(writer, b"F"), Ok(1));
    let mut byte = [0];
    assert_eq!(read(reader, &mut byte), Ok(1));
    assert_eq!(byte, *b"F");
    close(reader).unwrap();
    assert_eq!(ffi::posix_fadvise(reader, 0, 0, POSIX_FADV_NORMAL), dcpu32_user::EBADF as i32);
    assert_eq!(unsafe { errno.replace(saved) }, dcpu32_user::ENOENT as i32);
    close(writer).unwrap();
}

unsafe extern "C" fn file_worker(argument: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    use dcpu32_user::{lseek, pread, pwrite, read, SEEK_SET};
    assert_eq!((ffi::getuid(), ffi::geteuid()), (11, 0));
    assert_eq!((ffi::getgid(), ffi::getegid()), (10, 20));
    assert_eq!(dcpu32_user::getresuid(), Ok([11, 0, 31]));
    assert_eq!(dcpu32_user::getresgid(), Ok([10, 20, 30]));
    let mut groups = [0; 2];
    assert_eq!(dcpu32_user::getgroups(&mut []), Ok(2));
    assert_eq!(dcpu32_user::getgroups(&mut groups[..1]), Err(EINVAL));
    assert_eq!(dcpu32_user::getgroups(&mut groups), Ok(2));
    assert_eq!(groups, [42, 43]);
    assert_eq!(dcpu32_user::current_umask(), Ok(0o027));
    assert_eq!(ffi::umask(0o077), 0o027);
    let original = unsafe { *argument.cast::<i32>() };
    dcpu32_user::fchmod(original, 0o640).unwrap();
    assert_eq!(dcpu32_user::fstat(original).unwrap().st_mode & 0o777, 0o640);
    let dir = dcpu32_user::open(b"/tmp", dcpu32_user::O_SEARCH | dcpu32_user::O_DIRECTORY).unwrap();
    check_worker_names(dir);
    check_worker_advice(dir, original);
    dcpu32_user::mkdir(b"/tmp/worker-protected", 0o700).unwrap();
    use dcpu32_user::{access, faccessat, fchown, fchownat, AT_EACCESS, EACCES, R_OK, W_OK};
    assert_eq!(access(b"/tmp/worker-io", R_OK), Err(EACCES));
    assert_eq!(faccessat(dir, b"worker-io", W_OK, 0), Err(EACCES));
    assert_eq!(faccessat(dir, b"worker-io", W_OK, AT_EACCESS), Ok(()));
    fchown(original, u32::MAX, 42).unwrap();
    assert_eq!(access(b"/tmp/worker-io", R_OK), Ok(()));
    assert_eq!(access(b"/tmp/worker-io", W_OK), Err(EACCES));
    fchownat(dir, b"worker-io", u32::MAX, 43, 0).unwrap();
    dcpu32_user::fchmodat(dir, b"worker-io", 0o604, 0).unwrap();
    let accessed = Timespec::new(-7, 123);
    let modified = Timespec::new(4_400_000_123, 456);
    dcpu32_user::futimens(original, Some([accessed; 2])).unwrap();
    let omit = Timespec::new(0, dcpu32_user::stat::UTIME_OMIT);
    dcpu32_user::utimensat(dir, b"worker-io", Some([omit, modified]), 0).unwrap();
    let metadata = dcpu32_user::fstat(original).unwrap();
    assert_eq!((metadata.st_atim, metadata.st_mtim), (accessed, modified));
    close(dir).unwrap();
    let fd = dcpu32_user::dup3(original, 21, dcpu32_user::O_CLOEXEC).unwrap();
    assert_eq!(dcpu32_user::fcntl(fd, dcpu32_user::F_GETFD, 0), Ok(dcpu32_user::FD_CLOEXEC as i32));
    assert_eq!(dcpu32_user::dup2(original, fd), Ok(fd));
    assert_eq!(write(fd, b"worker payload"), Ok(14));
    assert_eq!(pwrite(fd, b"W", 0), Ok(1));
    let mut prefix = [0; 6];
    assert_eq!(pread(fd, &mut prefix, 0), Ok(6));
    assert_eq!(&prefix, b"Worker");
    assert_eq!(dcpu32_user::writev(fd, &[b"+", b"end"]), Ok(4));
    assert_eq!(dcpu32_user::pwritev(fd, &[b"L", b"O"], 10), Ok(2));
    let mut left = [0; 2];
    let mut right = [0; 2];
    assert_eq!(dcpu32_user::preadv(fd, &mut [&mut left, &mut right], 10), Ok(4));
    assert_eq!((&left, &right), (b"LO", b"ad"));
    assert_eq!(lseek(fd, 0, dcpu32_user::SEEK_CUR), Ok(18));
    assert_eq!(pwrite(fd, b"discard", 18), Ok(7));
    ftruncate(fd, 20).unwrap();
    assert_eq!(dcpu32_user::fstat(original).unwrap().st_size, 20);
    dcpu32_user::truncate(b"/tmp/worker-io", 18).unwrap();
    dcpu32_user::posix_fallocate(fd, 18, 7).unwrap();
    assert_eq!(lseek(original, 0, dcpu32_user::SEEK_CUR), Ok(18));
    assert_eq!(lseek(fd, 0, SEEK_SET), Ok(0));
    let mut bytes = [0; 10];
    assert_eq!(read(fd, &mut bytes), Ok(10));
    assert_eq!(&bytes, b"Worker pay");
    assert_eq!(dcpu32_user::fcntl(fd, dcpu32_user::F_SETFL, dcpu32_user::O_APPEND), Ok(0));
    argument
}

fn check_last_thread_exit() {
    static OUTPUT: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(-1);
    extern "C" fn on_exit() {
        let fd = OUTPUT.load(core::sync::atomic::Ordering::Relaxed);
        assert_eq!(write(fd, b"E"), Ok(1));
    }

    extern "C" fn join_initial(argument: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        let initial = argument as u32;
        let mut result = ptr::null_mut();
        assert_eq!(unsafe { ffi::pthread_join(initial, &mut result) }, 0);
        assert_eq!(result as u32, 123);
        assert_eq!(ffi::getpid(), initial as i32);
        assert_eq!(ffi::pthread_kill(initial, 0), dcpu32_user::ESRCH as i32);
        let fd = OUTPUT.load(core::sync::atomic::Ordering::Relaxed);
        assert_eq!(write(fd, b"J"), Ok(1));
        ptr::null_mut()
    }

    let (reader, writer) = dcpu32_user::pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(reader).unwrap();
        OUTPUT.store(writer, core::sync::atomic::Ordering::Relaxed);
        assert_eq!(unsafe { ffi::atexit(Some(on_exit)) }, 0);
        let initial = ffi::pthread_self();
        let mut worker = 0;
        assert_eq!(unsafe { ffi::pthread_create(&mut worker, ptr::null(), join_initial, initial as _) }, 0);
        ffi::pthread_exit(123 as _);
    }
    close(writer).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    let mut marker = [0; 1];
    assert_eq!(dcpu32_user::read(reader, &mut marker), Ok(1));
    assert_eq!(marker, *b"J");
    assert_eq!(dcpu32_user::read(reader, &mut marker), Ok(1));
    assert_eq!(marker, *b"E");
    assert_eq!(dcpu32_user::read(reader, &mut marker), Ok(0));
    close(reader).unwrap();
}

fn check_worker_directory(stack: *mut u8) {
    use dcpu32_user::{dirent::DirEntry, read_dir};

    unsafe extern "C" fn enumerate(argument: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        use dcpu32_os_abi::{CALL_WRITE_BUFFER, SERVER_PID};

        let fd = unsafe { *argument.cast::<i32>() };
        let mut entry = DirEntry::EMPTY;
        let size = core::mem::size_of_val(&entry);
        let count = unsafe { ffi::posix_getdents(fd, ptr::addr_of_mut!(entry).cast(), size, 0) };
        assert_eq!(count, size as isize);
        assert_eq!(entry.name(), b".");
        // The original ABI returns one 272-byte record from the same directory position.
        const LEGACY_GETDENTS: u32 = 27;
        let mut record = [0u8; 272];
        let reply = unsafe { dcpu32_guest::syscall(CALL_WRITE_BUFFER, SERVER_PID, [
            LEGACY_GETDENTS, fd as u32, record.as_mut_ptr() as u32, record.len() as u32,
        ]) };
        assert_eq!(reply.words[..2], [0, record.len() as u32]);
        assert_eq!(&record[16..19], b"..\0");
        ptr::null_mut()
    }

    let path = b"/tmp/worker-enumerate";
    dcpu32_user::mkdir(path, 0o700).unwrap();
    let dir = dcpu32_user::open(path, dcpu32_user::O_DIRECTORY).unwrap();
    let child = dcpu32_user::openat(dir, b"child", O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    close(child).unwrap();
    let mut alias = dcpu32_user::dup(dir).unwrap();
    let thread = unsafe {
        dcpu32_user::pthread::create_on_stack(stack, 16384, enumerate, ptr::addr_of_mut!(alias).cast(), false)
    }.unwrap();
    assert_eq!(unsafe { ffi::pthread_join(thread, ptr::null_mut()) }, 0);
    let mut entry = DirEntry::EMPTY;
    assert_eq!(read_dir(dir, core::slice::from_mut(&mut entry), 0), Ok(1));
    assert_eq!(entry.name(), b"child");
    assert_eq!(read_dir(dir, core::slice::from_mut(&mut entry), 0), Ok(0));
    dcpu32_user::unlinkat(dir, b"child", 0).unwrap();
    close(alias).unwrap();
    close(dir).unwrap();
    dcpu32_user::rmdir(path).unwrap();
}

fn check_worker() {
    #[repr(align(16))]
    struct Stack([u8; 16384]);
    static mut STACK: Stack = Stack([0; 16384]);
    let stack = unsafe { core::ptr::addr_of_mut!(STACK.0).cast::<u8>() };
    check_last_thread_exit();
    check_worker_directory(stack);
    let path = b"/tmp/worker-io";
    let mut fd = dcpu32_user::open(path, O_CREAT | O_EXCL | O_RDWR).unwrap();
    let original_inode = dcpu32_user::fstat(fd).unwrap().st_ino;
    dcpu32_user::setgroups(&[42, 43]).unwrap();
    dcpu32_user::setresgid(10, 20, 30).unwrap();
    dcpu32_user::setresuid(11, 0, 31).unwrap();
    let saved_mask = dcpu32_user::umask(0o027).unwrap();
    let saved_directory = dcpu32_user::open(b".", dcpu32_user::O_DIRECTORY).unwrap();
    dcpu32_user::chdir(b"/tmp").unwrap();
    let argument = core::ptr::addr_of_mut!(fd).cast();
    assert_eq!(unsafe { dcpu32_user::pthread::create_on_stack(stack, 16, file_worker, argument, false) }, Err(EINVAL));
    let thread = unsafe { dcpu32_user::pthread::create_on_stack(stack, 16384, file_worker, argument, false) }.unwrap();
    let mut result = ptr::null_mut();
    assert_eq!(unsafe { ffi::pthread_join(thread, &mut result) }, 0);
    assert_eq!(result, argument);
    dcpu32_user::fchdir(saved_directory).unwrap();
    close(saved_directory).unwrap();
    let grown = dcpu32_user::stat(path).unwrap();
    assert_eq!((grown.st_ino, grown.st_size), (original_inode, 25));
    let mut extension = [0xff; 7];
    assert_eq!(dcpu32_user::pread(fd, &mut extension, 18), Ok(7));
    assert_eq!(extension, [0; 7]);
    assert_eq!(dcpu32_user::fstat(fd).unwrap().st_ino, original_inode);
    assert_eq!(dcpu32_user::umask(saved_mask), Ok(0o077));
    dcpu32_user::setresuid(0, 0, 0).unwrap();
    dcpu32_user::setresgid(0, 0, 0).unwrap();
    dcpu32_user::setgroups(&[]).unwrap();
    assert_eq!(dcpu32_user::fstat(fd).unwrap().st_mode & 0o777, 0o604);
    unsafe extern "C" fn nonowner(argument: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        let fd = unsafe { *argument.cast::<i32>() };
        assert_eq!(dcpu32_user::truncate(b"/tmp/worker-io", 0), Err(dcpu32_user::EACCES));
        let reader = dcpu32_user::open(b"/tmp/worker-io", dcpu32_user::O_RDONLY).unwrap();
        assert_eq!(ftruncate(reader, 0), Err(dcpu32_user::EBADF));
        assert_eq!(dcpu32_user::posix_fallocate(reader, 0, 40), Err(dcpu32_user::EBADF));
        close(reader).unwrap();
        assert_eq!(dcpu32_user::fstat(fd).unwrap().st_size, 25);
        let hidden = b"/tmp/worker-protected/child";
        assert_eq!(dcpu32_user::realpath_allow_missing(hidden, &mut [0; 64]), Err(dcpu32_user::EACCES));
        assert_eq!(dcpu32_user::mkdir(hidden, 0o700), Err(dcpu32_user::EACCES));
        assert_eq!(dcpu32_user::statvfs(hidden), Err(dcpu32_user::EACCES));
        assert_eq!(dcpu32_user::config::pathconf(hidden, dcpu32_user::config::PC_NAME_MAX), Err(dcpu32_user::EACCES));
        let before = dcpu32_user::fstat(fd).unwrap();
        let times = Some([Timespec::new(1, 0); 2]);
        assert_eq!(dcpu32_user::futimens(fd, times), Err(dcpu32_user::EPERM));
        assert_eq!(dcpu32_user::fstat(fd).unwrap(), before);
        assert_eq!(dcpu32_user::fchown(fd, 11, u32::MAX), Err(dcpu32_user::EPERM));
        assert_eq!(dcpu32_user::chown(b"/tmp/worker-io", 11, u32::MAX), Err(dcpu32_user::EPERM));
        assert_eq!(dcpu32_user::fchmod(fd, 0o777), Err(dcpu32_user::EPERM));
        assert_eq!(dcpu32_user::chmod(b"/tmp/worker-io", 0o777), Err(dcpu32_user::EPERM));
        let own = dcpu32_user::open_mode(b"/tmp/worker-owned", O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
        dcpu32_user::fchmod(own, 0o644).unwrap();
        close(own).unwrap();
        ptr::null_mut()
    }
    dcpu32_user::seteuid(11).unwrap();
    let thread = unsafe { dcpu32_user::pthread::create_on_stack(stack, 16384, nonowner, argument, false) }.unwrap();
    assert_eq!(unsafe { ffi::pthread_join(thread, &mut result) }, 0);
    assert!(result.is_null());
    let owned = dcpu32_user::stat(b"/tmp/worker-owned").unwrap();
    assert_eq!((owned.st_uid, owned.st_mode & 0o777), (11, 0o644));
    dcpu32_user::unlink(b"/tmp/worker-owned").unwrap();
    dcpu32_user::seteuid(0).unwrap();
    dcpu32_user::rmdir(b"/tmp/worker-protected").unwrap();
    let shared = dcpu32_user::fstat(fd).unwrap();
    assert_eq!((shared.st_uid, shared.st_gid, shared.st_mode & 0o777), (0, 43, 0o604));

    // Capture an address on the worker stack so we can query its mapping after exit.
    unsafe extern "C" fn capture(arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        let local = 1u32;
        unsafe { (*arg.cast::<core::sync::atomic::AtomicUsize>()).store(core::ptr::addr_of!(local).addr(), core::sync::atomic::Ordering::Release) };
        arg
    }
    let mut address = core::sync::atomic::AtomicUsize::new(0);
    let arg = core::ptr::addr_of_mut!(address).cast();
    let mut tid = 0;
    let mut attr = ffi::PthreadAttr::default();
    unsafe {
        assert_eq!(ffi::pthread_attr_init(&mut attr), 0);
        for detached in [false, true] {
            assert_eq!(ffi::pthread_attr_setdetachstate(&mut attr, i32::from(detached)), 0);
            let attributes = if detached { &raw const attr } else { ptr::null() };
            assert_eq!(ffi::pthread_create(&mut tid, attributes, capture, arg), 0);
            if detached {
                while dcpu32_user::signal::pthread_kill(tid, 0).is_ok() { dcpu32_user::process::sched_yield().unwrap(); }
            } else {
                assert_eq!(ffi::pthread_join(tid, &mut result), 0);
                assert_eq!(result, arg);
            }
            let observed = address.swap(0, core::sync::atomic::Ordering::Acquire);
            assert_ne!(observed, 0);
            let page = observed & !(PAGE - 1);
            assert_eq!(mprotect(page as *mut u8, PAGE, PROT_READ), Err(dcpu32_user::ENOMEM));
        }
        assert_eq!(ffi::pthread_attr_destroy(&mut attr), 0);
    }
    assert_eq!(dcpu32_user::lseek(fd, 0, dcpu32_user::SEEK_CUR), Ok(10));
    let mut tail = [0; 4];
    assert_eq!(dcpu32_user::read(fd, &mut tail), Ok(4));
    assert_eq!(&tail, b"LOad");
    assert_eq!(dcpu32_user::read(fd, &mut tail), Ok(4));
    assert_eq!(&tail, b"+end");
    assert_eq!(dcpu32_user::fcntl(21, dcpu32_user::F_GETFD, 0), Ok(0));
    let flags = dcpu32_user::fcntl(fd, dcpu32_user::F_GETFL, 0).unwrap();
    assert_ne!(flags as u32 & dcpu32_user::O_APPEND, 0);
    close(21).unwrap();
    close(fd).unwrap();
    dcpu32_user::unlink(path).unwrap();
}

fn run() -> i32 {
    check_worker();
    try_and_timed_operations();
    raw_word_validation();
    shared_waits();
    named_semaphores::check();
    pthread_mutex::check();
    pthread_condition::check();
    write(1, b"POSIX semaphores ok\n").unwrap();
    0
}
