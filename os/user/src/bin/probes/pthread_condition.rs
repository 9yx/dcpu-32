use core::{ptr, sync::atomic::{AtomicU32, Ordering}};
use dcpu32_os_abi::sync::WAIT_WORD_RELEASE;

use dcpu32_user::{
    close, exit, fork, ftruncate, shm_open, shm_unlink, waitpid,
    pthread::{CondAttr, Condvar, Mutex, MutexAttr, MUTEX_ERRORCHECK, MUTEX_RECURSIVE, PROCESS_SHARED},
    signal::{kill, sigaction, SigAction, SIGUSR1},
    time::{Timespec, CLOCK_MONOTONIC, CLOCK_REALTIME},
    vm::{mmap, munmap, MAP_SHARED, PAGE_SIZE, PROT_READ, PROT_WRITE},
    EAGAIN, EBUSY, EDEADLK, EINVAL, ETIMEDOUT, O_CREAT, O_EXCL, O_RDWR, WNOHANG,
};

extern "C" fn caught(_: i32) {}

fn check_timeouts() {
    let mutex = Mutex::new();
    mutex.lock().unwrap();
    let mut attr = CondAttr::DEFAULT;
    attr.set_clock(CLOCK_MONOTONIC).unwrap();
    let cond = Condvar::with_attr(attr).unwrap();
    assert_eq!(cond.timed_wait(&mutex, Timespec::new(0, 1_000_000_000)), Err(EINVAL));
    assert_eq!(mutex.try_lock(), Err(EBUSY));
    assert_eq!(cond.timed_wait(&mutex, super::after_ten_milliseconds(CLOCK_MONOTONIC)), Err(ETIMEDOUT));
    assert_eq!(mutex.try_lock(), Err(EBUSY));
    assert_eq!(cond.clock_wait(&mutex, CLOCK_REALTIME, Timespec::default()), Err(ETIMEDOUT));
    assert_eq!(mutex.try_lock(), Err(EBUSY));
    mutex.unlock().unwrap();

    let mut mutex_attr = MutexAttr::DEFAULT;
    mutex_attr.set_kind(MUTEX_RECURSIVE).unwrap();
    let recursive = Mutex::with_attr(mutex_attr).unwrap();
    recursive.lock().unwrap();
    recursive.lock().unwrap();
    assert_eq!(cond.timed_wait(&recursive, Timespec::default()), Err(ETIMEDOUT));
    recursive.unlock().unwrap();
    assert_eq!(recursive.destroy(), Err(EBUSY));
    recursive.unlock().unwrap();
    recursive.destroy().unwrap();
    cond.destroy().unwrap();
    assert_eq!(cond.signal(), Err(EINVAL));
}

fn check_invalid_words() {
    let wait = AtomicU32::new(0);
    let release = AtomicU32::new(19);
    let request = [
        wait.as_ptr() as u32 + 1, release.as_ptr() as u32, 19, 0, 0, 0,
    ];
    let invalid = unsafe { dcpu32_guest::syscall(WAIT_WORD_RELEASE, request.as_ptr() as u32, [0; 4]) };
    assert_ne!(invalid.status, 0);
    assert_eq!(invalid.words[0], EINVAL);
    assert_eq!(release.load(Ordering::Relaxed), 19);
    let request = [wait.as_ptr() as u32, release.as_ptr() as u32, 20, 0, 0, 0];
    let stale = unsafe { dcpu32_guest::syscall(WAIT_WORD_RELEASE, request.as_ptr() as u32, [0; 4]) };
    assert_ne!(stale.status, 0);
    assert_eq!(stale.words[0], EAGAIN);
    assert_eq!(release.load(Ordering::Relaxed), 19);
}

#[repr(C)]
struct Shared {
    mutex: Mutex,
    cond: Condvar,
    permits: AtomicU32,
}

fn check_shared() {
    let name = b"/cond-probe";
    let page = PAGE_SIZE as usize;
    let rw = PROT_READ | PROT_WRITE;
    let fd = shm_open(name, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    ftruncate(fd, page as i64).unwrap();
    let original = unsafe { mmap(ptr::null_mut(), page, rw, MAP_SHARED, fd, 0) }.unwrap();
    let mut mutex_attr = MutexAttr::DEFAULT;
    mutex_attr.set_kind(MUTEX_ERRORCHECK).unwrap();
    mutex_attr.set_process_shared(PROCESS_SHARED).unwrap();
    let mut cond_attr = CondAttr::DEFAULT;
    cond_attr.set_process_shared(PROCESS_SHARED).unwrap();
    let address = original.cast::<Shared>();
    unsafe { address.write(Shared {
        mutex: Mutex::with_attr(mutex_attr).unwrap(),
        cond: Condvar::with_attr(cond_attr).unwrap(),
        permits: AtomicU32::new(0),
    }) };
    let shared = unsafe { &*address };
    sigaction(SIGUSR1, Some(SigAction::handler(caught, 0, 0))).unwrap();
    let mut children = [0; 3];
    for child in &mut children {
        *child = fork().unwrap();
        if *child == 0 {
            let alias = unsafe { mmap(ptr::null_mut(), page, rw, MAP_SHARED, fd, 0) }.unwrap();
            assert_ne!(alias, original);
            unsafe { munmap(original, page) }.unwrap();
            let shared = unsafe { &*alias.cast::<Shared>() };
            shared.mutex.lock().unwrap();
            while shared.permits.load(Ordering::Relaxed) == 0 {
                shared.cond.wait(&shared.mutex).unwrap();
                assert_eq!(shared.mutex.lock(), Err(EDEADLK));
            }
            shared.permits.fetch_sub(1, Ordering::Relaxed);
            shared.mutex.unlock().unwrap();
            unsafe { munmap(alias, page) }.unwrap();
            exit(0);
        }
        super::until_blocked(*child);
    }

    kill(children[0], SIGUSR1).unwrap();
    super::until_blocked(children[0]);
    shared.mutex.lock().unwrap();
    shared.permits.store(1, Ordering::Relaxed);
    shared.cond.signal().unwrap();
    shared.mutex.unlock().unwrap();
    let (first, status) = waitpid(-1, 0).unwrap();
    assert_eq!(status, 0);
    assert!(children.contains(&first));
    assert_eq!(waitpid(-1, WNOHANG), Ok((0, 0)));

    shared.mutex.lock().unwrap();
    shared.permits.store(2, Ordering::Relaxed);
    shared.cond.broadcast().unwrap();
    shared.cond.destroy().unwrap(); // Waiters may still be reacquiring the mutex.
    shared.mutex.unlock().unwrap();
    for pid in children.into_iter().filter(|&pid| pid != first) {
        assert_eq!(waitpid(pid, 0), Ok((pid, 0)));
    }
    assert_eq!(shared.permits.load(Ordering::Relaxed), 0);
    shared.mutex.destroy().unwrap();
    unsafe { munmap(original, page) }.unwrap();
    shm_unlink(name).unwrap();
    close(fd).unwrap();
}

pub(super) fn check() {
    check_invalid_words();
    check_timeouts();
    check_shared();
}
