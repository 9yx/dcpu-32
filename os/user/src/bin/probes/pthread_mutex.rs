use core::{mem::MaybeUninit, ptr, sync::atomic::{AtomicU32, Ordering}};
use dcpu32_os_abi::sync::RELEASE_WORD;

use dcpu32_user::{
    close, exit, ffi, fork, ftruncate, shm_open, shm_unlink, waitpid,
    pthread::{Mutex, MutexAttr, MUTEX_ERRORCHECK, MUTEX_RECURSIVE, PROCESS_SHARED},
    signal::{kill, sigaction, SigAction, SIGUSR1},
    time::{Timespec, CLOCK_MONOTONIC, CLOCK_REALTIME},
    vm::{mmap, munmap, MAP_SHARED, PAGE_SIZE, PROT_READ, PROT_WRITE},
    EAGAIN, EBUSY, EDEADLK, EINVAL, EPERM, ETIMEDOUT, O_CREAT, O_EXCL, O_RDWR, WNOHANG,
};

fn check_types() {
    let mutex = Mutex::new();
    mutex.timed_lock(Timespec::new(0, 1_000_000_000)).unwrap();
    assert_eq!(mutex.timed_lock(Timespec::new(0, 1_000_000_000)), Err(EINVAL));
    assert_eq!(mutex.try_lock(), Err(EBUSY));
    assert_eq!(mutex.destroy(), Err(EBUSY));
    for clock in [CLOCK_MONOTONIC, CLOCK_REALTIME] {
        assert_eq!(mutex.clock_lock(clock, super::after_ten_milliseconds(clock)), Err(ETIMEDOUT));
    }
    mutex.unlock().unwrap();
    mutex.destroy().unwrap();
    assert_eq!(mutex.lock(), Err(EINVAL));

    let mut attr = MutexAttr::DEFAULT;
    attr.set_kind(MUTEX_ERRORCHECK).unwrap();
    let mutex = Mutex::with_attr(attr).unwrap();
    assert_eq!(mutex.unlock(), Err(EPERM));
    mutex.lock().unwrap();
    assert_eq!(mutex.lock(), Err(EDEADLK));
    assert_eq!(mutex.try_lock(), Err(EBUSY));
    mutex.unlock().unwrap();

    let mut c_attr = MaybeUninit::uninit();
    let mut c_mutex = MaybeUninit::uninit();
    unsafe {
        let errno = ffi::__dcpu_errno_location();
        let old_errno = errno.read();
        errno.write(53);
        let thread = ffi::pthread_self();
        let mut result = errno.cast();
        assert_eq!(ffi::pthread_join(thread, &mut result), EDEADLK as i32);
        assert_eq!(result, errno.cast());
        assert_eq!(ffi::pthread_join(0, ptr::null_mut()), dcpu32_user::ESRCH as i32);
        assert_eq!(ffi::pthread_detach(0), dcpu32_user::ESRCH as i32);
        assert_ne!(ffi::pthread_equal(thread, dcpu32_user::pthread::thread_self()), 0);
        assert_eq!(errno.read(), 53);
        assert_eq!(ffi::pthread_mutexattr_init(c_attr.as_mut_ptr()), 0);
        assert_eq!(ffi::pthread_mutexattr_settype(c_attr.as_mut_ptr(), MUTEX_RECURSIVE as i32), 0);
        assert_eq!(ffi::pthread_mutex_init(c_mutex.as_mut_ptr(), c_attr.as_ptr()), 0);
        let mutex = c_mutex.as_mut_ptr();
        assert_eq!(ffi::pthread_mutex_lock(mutex), 0);
        assert_eq!(ffi::pthread_mutex_trylock(mutex), 0);
        assert_eq!(ffi::pthread_mutex_unlock(mutex), 0);
        assert_eq!(ffi::pthread_mutex_destroy(mutex), EBUSY as i32);
        assert_eq!(ffi::pthread_mutex_unlock(mutex), 0);
        assert_eq!(ffi::pthread_mutex_unlock(mutex), EPERM as i32);
        assert_eq!(ffi::pthread_mutex_destroy(mutex), 0);
        assert_eq!(ffi::pthread_mutexattr_destroy(c_attr.as_mut_ptr()), 0);
        assert_eq!(errno.read(), 53);
        errno.write(old_errno);
    }
}

extern "C" fn caught(_: i32) {}

fn check_shared() {
    let name = b"/mutex-probe";
    let page = PAGE_SIZE as usize;
    let rw = PROT_READ | PROT_WRITE;
    let fd = shm_open(name, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    ftruncate(fd, page as i64).unwrap();
    let original = unsafe { mmap(ptr::null_mut(), page, rw, MAP_SHARED, fd, 0) }.unwrap();
    let mut attr = MutexAttr::DEFAULT;
    attr.set_process_shared(PROCESS_SHARED).unwrap();
    attr.set_kind(MUTEX_ERRORCHECK).unwrap();
    let address = original.cast::<Mutex>();
    let payload = unsafe { address.add(1).cast::<AtomicU32>() };
    unsafe { address.write(Mutex::with_attr(attr).unwrap()); }
    unsafe { payload.write(AtomicU32::new(0)); }
    let mutex = unsafe { &*address };
    mutex.lock().unwrap();
    sigaction(SIGUSR1, Some(SigAction::handler(caught, 0, 0))).unwrap();

    let parent_thread = ffi::pthread_self();
    let child = fork().unwrap();
    if child == 0 {
        // DCPU task IDs also distinguish concurrently live tasks across fork.
        assert_ne!(ffi::pthread_self(), parent_thread);
        let alias = unsafe { mmap(ptr::null_mut(), page, rw, MAP_SHARED, fd, 0) }.unwrap();
        assert_ne!(alias, original);
        unsafe { munmap(original, page) }.unwrap();
        let other = unsafe { &*alias.cast::<Mutex>() };
        let payload = unsafe { &*alias.cast::<Mutex>().add(1).cast::<AtomicU32>() };
        assert_eq!(other.unlock(), Err(EPERM));
        assert_eq!(other.try_lock(), Err(EBUSY));
        other.lock().unwrap();
        assert_eq!(payload.load(Ordering::Relaxed), 17);
        payload.store(18, Ordering::Relaxed);
        other.unlock().unwrap();
        unsafe { munmap(alias, page) }.unwrap();
        exit(0);
    }
    super::until_blocked(child);
    kill(child, SIGUSR1).unwrap();
    super::until_blocked(child);
    let stale = unsafe { dcpu32_guest::syscall(RELEASE_WORD, address as u32, [0; 4]) };
    assert_ne!(stale.status, 0);
    assert_eq!(stale.words[0], EAGAIN);
    assert_eq!(waitpid(child, WNOHANG), Ok((0, 0)));
    unsafe { &*payload }.store(17, Ordering::Relaxed);
    mutex.unlock().unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    mutex.try_lock().unwrap();
    assert_eq!(unsafe { &*payload }.load(Ordering::Relaxed), 18);
    mutex.unlock().unwrap();
    mutex.destroy().unwrap();
    unsafe { munmap(original, page) }.unwrap();
    shm_unlink(name).unwrap();
    close(fd).unwrap();
}

pub(super) fn check() {
    check_types();
    check_shared();
}
