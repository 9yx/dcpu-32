use core::ptr;
use dcpu32_user::{
    close, exit, ffi, fork, open_mode, setuid, shm_open, shm_unlink, statvfs, umask, unlink, waitpid,
    config::{sysconf, SC_SEM_NSEMS_MAX, SC_SEM_VALUE_MAX},
    resource::{getrlimit, setrlimit, Rlimit, RLIMIT_AS},
    semaphore::{NamedSemaphore, Semaphore, SEM_VALUE_MAX},
    vm::{mmap, munmap, MAP_ANONYMOUS, MAP_FIXED, MAP_PRIVATE, PROT_READ},
    EACCES, EEXIST, EINVAL, EMFILE, ENOENT, ENOMEM, O_CREAT, O_EXCL, O_RDWR,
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

fn capacity_and_reuse() {
    const POSIX_MINIMUM: usize = 256;
    fn name(index: usize) -> [u8; 5] {
        [
            b'/', b'n',
            b'0' + (index / 100) as u8,
            b'0' + (index / 10 % 10) as u8,
            b'0' + (index % 10) as u8,
        ]
    }
    fn file_name(index: usize) -> [u8; 9] {
        let semaphore = name(index);
        [b'/', b't', b'm', b'p', b'/', b'f', semaphore[2], semaphore[3], semaphore[4]]
    }

    let reported = sysconf(SC_SEM_NSEMS_MAX).unwrap();
    assert!(reported.is_none_or(|count| count >= POSIX_MINIMUM as i32));
    let file_count = statvfs(b"/tmp").unwrap().f_blocks as usize;
    for index in 0..file_count {
        close(open_mode(&file_name(index), CREATE | O_RDWR, 0o600).unwrap()).unwrap();
    }
    let mut handles = [const { None }; POSIX_MINIMUM];
    for (index, handle) in handles.iter_mut().enumerate() {
        *handle = Some(NamedSemaphore::open(&name(index), CREATE, 0o600, index as u32).unwrap());
    }
    let last = POSIX_MINIMUM - 1;
    let original = handles[last].as_ref().unwrap();
    let alias = NamedSemaphore::open(&name(last), 0, 0, 0).unwrap();
    assert!(ptr::eq::<Semaphore>(&**original, &*alias));
    drop(alias);
    NamedSemaphore::unlink(&name(last)).unwrap();
    original.post().unwrap();
    assert_eq!(original.value(), POSIX_MINIMUM as u32);
    if reported == Some(POSIX_MINIMUM as i32) {
        assert!(matches!(NamedSemaphore::open(&name(last), CREATE, 0o600, 0), Err(EMFILE)));
    }
    drop(handles[last].take());
    handles[last] = Some(NamedSemaphore::open(&name(last), CREATE, 0o600, 7).unwrap());
    assert_eq!(handles[last].as_ref().unwrap().value(), 7);
    for (index, handle) in handles.iter_mut().enumerate() {
        NamedSemaphore::unlink(&name(index)).unwrap();
        drop(handle.take());
    }
    for index in 0..file_count {
        unlink(&file_name(index)).unwrap();
    }
}

pub(super) fn check() {
    assert_eq!(sysconf(SC_SEM_VALUE_MAX), Ok(Some(SEM_VALUE_MAX as i32)));
    lifecycle_and_permissions();
    thread_references();
    c_open_close_and_wait();
    exclusive_and_failed_creation();
    capacity_and_reuse();
}
