use core::ptr;
use dcpu32_user::{
    close, exit, ffi, fork, setuid, shm_open, shm_unlink, umask, waitpid,
    config::{sysconf, SC_SEM_NSEMS_MAX, SC_SEM_VALUE_MAX},
    resource::{getrlimit, setrlimit, Rlimit, RLIMIT_AS},
    semaphore::{NamedSemaphore, Semaphore, SEM_VALUE_MAX},
    vm::{mmap, munmap, MAP_ANONYMOUS, MAP_FIXED, MAP_PRIVATE, PROT_READ},
    EACCES, EEXIST, EINVAL, ENOENT, ENOMEM, O_CREAT, O_EXCL, O_RDWR,
};

const CREATE: u32 = O_CREAT | O_EXCL;

fn lifecycle_and_permissions() {
    let name = b"/shared-name";
    let shared = shm_open(name, CREATE | O_RDWR, 0o600).unwrap();
    assert_eq!(NamedSemaphore::unlink(name), Err(ENOENT));
    assert!(matches!(NamedSemaphore::open(name, 0, 0, 0), Err(ENOENT)));
    assert!(matches!(NamedSemaphore::open(name, CREATE, 0o600, SEM_VALUE_MAX + 1), Err(EINVAL)));
    let old_mask = umask(0o077).unwrap();
    let old = NamedSemaphore::open(name, CREATE, 0o666, 2).unwrap();
    umask(old_mask).unwrap();
    let duplicate = NamedSemaphore::open(name, O_CREAT, 0, u32::MAX).unwrap();
    assert!(ptr::eq::<Semaphore>(&*old, &*duplicate));
    assert_eq!(duplicate.value(), 2);
    assert!(matches!(NamedSemaphore::open(name, CREATE, 0o600, 0), Err(EEXIST)));

    let child = fork().unwrap();
    if child == 0 {
        setuid(2000).unwrap();
        assert!(matches!(NamedSemaphore::open(name, 0, 0, 0), Err(EACCES)));
        assert_eq!(NamedSemaphore::unlink(name), Err(EACCES));
        assert_eq!(old.try_wait(), Ok(()));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(old.value(), 1);
    NamedSemaphore::unlink(name).unwrap();
    assert!(matches!(NamedSemaphore::open(name, 0, 0, 0), Err(ENOENT)));
    let new = NamedSemaphore::open(name, CREATE, 0o600, 5).unwrap();
    assert!(!ptr::eq::<Semaphore>(&*old, &*new));
    drop(old);
    duplicate.wait().unwrap();
    assert_eq!(duplicate.value(), 0);
    assert_eq!(new.value(), 5);
    NamedSemaphore::unlink(name).unwrap();
    close(shared).unwrap();
    shm_unlink(name).unwrap();
}

fn thread_references() {
    const NAME: &[u8] = b"/thread-semaphore";
    extern "C" fn reopen(expected: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        for _ in 0..24 {
            let reference = NamedSemaphore::open(NAME, 0, 0, 0).unwrap();
            assert!(ptr::eq(&*reference, expected.cast::<Semaphore>()));
            reference.post().unwrap();
        }
        ptr::null_mut()
    }
    extern "C" fn replace(_: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        NamedSemaphore::unlink(NAME).unwrap();
        let replacement = NamedSemaphore::open(NAME, CREATE, 0o600, 7).unwrap();
        assert_eq!(replacement.value(), 7);
        ptr::null_mut()
    }

    let original = NamedSemaphore::open(NAME, CREATE, 0o600, 0).unwrap();
    let address = ptr::from_ref(&*original).cast_mut().cast();
    let mut threads = [0; 2];
    unsafe {
        for thread in &mut threads {
            assert_eq!(ffi::pthread_create(thread, ptr::null(), reopen, address), 0);
        }
        for thread in threads {
            assert_eq!(ffi::pthread_join(thread, ptr::null_mut()), 0);
        }
        let mut thread = 0;
        assert_eq!(ffi::pthread_create(&mut thread, ptr::null(), replace, ptr::null_mut()), 0);
        assert_eq!(ffi::pthread_join(thread, ptr::null_mut()), 0);
    }
    let replacement = NamedSemaphore::open(NAME, 0, 0, 0).unwrap();
    assert!(!ptr::eq(&*replacement, &*original));
    assert_eq!(original.value(), 48);
    original.try_wait().unwrap();
    assert_eq!(replacement.value(), 7);
    NamedSemaphore::unlink(NAME).unwrap();
}

fn c_open_close_and_wait() {
    let name = c"/variadic-semaphore";
    unsafe {
        let parent = ffi::sem_open(name.as_ptr(), CREATE as i32, 0o600u32, 0u32);
        assert!(!parent.is_null());
        let duplicate = ffi::sem_open(name.as_ptr(), 0);
        assert_eq!(duplicate, parent);
        assert_eq!(ffi::sem_close(duplicate), 0);

        let child = fork().unwrap();
        if child == 0 {
            assert_eq!(ffi::sem_close(parent), 0);
            let reserved = mmap(
                parent.cast(), super::PAGE, PROT_READ, MAP_FIXED | MAP_ANONYMOUS | MAP_PRIVATE, -1, 0,
            ).unwrap();
            let alias = ffi::sem_open(name.as_ptr(), 0);
            assert!(!alias.is_null());
            assert_ne!(alias, parent);
            assert_eq!(ffi::sem_wait(alias), 0);
            assert_eq!(ffi::sem_close(alias), 0);
            munmap(reserved, super::PAGE).unwrap();
            exit(0);
        }
        super::until_blocked(child);
        assert_eq!(ffi::sem_unlink(name.as_ptr()), 0);
        assert!(ffi::sem_open(name.as_ptr(), 0).is_null());
        assert_eq!(ffi::__dcpu_errno_location().read(), ENOENT as i32);
        assert_eq!(ffi::sem_post(parent), 0);
        assert_eq!(waitpid(child, 0), Ok((child, 0)));
        assert_eq!(ffi::sem_close(parent), 0);
    }
}

fn exclusive_and_failed_creation() {
    let name = b"/exclusive-semaphore";
    let child = fork().unwrap();
    let value = if child == 0 { 4 } else { 6 };
    let attempt = NamedSemaphore::open(name, CREATE, 0o600, value);
    if child == 0 {
        exit(match attempt { Ok(_) => 0, Err(EEXIST) => 1, Err(_) => 2 });
    }
    let (_, status) = waitpid(child, 0).unwrap();
    let expected = match (attempt, status) {
        (Ok(handle), 256) => {
            assert_eq!(handle.value(), 6);
            6
        }
        (Err(EEXIST), 0) => 4,
        _ => panic!("creation was not exclusive"),
    };
    let handle = NamedSemaphore::open(name, 0, 0, 0).unwrap();
    assert_eq!(handle.value(), expected);
    drop(handle);
    NamedSemaphore::unlink(name).unwrap();

    let name = b"/failed-semaphore";
    let limit = getrlimit(RLIMIT_AS).unwrap();
    setrlimit(RLIMIT_AS, Rlimit { rlim_cur: 0, ..limit }).unwrap();
    assert!(matches!(NamedSemaphore::open(name, CREATE, 0o600, 99), Err(ENOMEM)));
    setrlimit(RLIMIT_AS, limit).unwrap();
    assert!(matches!(NamedSemaphore::open(name, 0, 0, 0), Err(ENOENT)));
    let handle = NamedSemaphore::open(name, CREATE, 0o600, 7).unwrap();
    assert_eq!(handle.value(), 7);
    NamedSemaphore::unlink(name).unwrap();
}

pub(super) fn check() {
    assert_eq!(sysconf(SC_SEM_VALUE_MAX), Ok(Some(SEM_VALUE_MAX as i32)));
    assert_eq!(sysconf(SC_SEM_NSEMS_MAX), Ok(Some(16)));
    lifecycle_and_permissions();
    thread_references();
    c_open_close_and_wait();
    exclusive_and_failed_creation();
}
