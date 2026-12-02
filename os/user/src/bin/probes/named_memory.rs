use core::ptr;
use dcpu32_user::{
    close, execve, exit, fcntl, fork, fstat, ftruncate, open, open_mode, setuid, shm_open, shm_unlink,
    umask, unlink, waitpid, EACCES, EBADF, EEXIST, EINVAL, ENAMETOOLONG, ENOENT, FD_CLOEXEC,
    F_GETFD, O_CREAT, O_EXCL, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY,
    vm::{mmap, munmap, MAP_SHARED, PAGE_SIZE, PROT_READ, PROT_WRITE},
};

const NAME: &[u8] = b"/shared-probe";
const PAGE: usize = PAGE_SIZE as usize;
const RW: u32 = PROT_READ | PROT_WRITE;
const CREATE: u32 = O_RDWR | O_CREAT | O_EXCL;

pub(super) fn after_exec() {
    assert_eq!(fcntl(3, F_GETFD, 0), Err(EBADF));
    close(shm_open(NAME, O_RDONLY, 0).unwrap()).unwrap();
}

pub(super) unsafe fn check() {
    for bad in [b"".as_slice(), b"no-slash", b"/", b"/.", b"/..", b"/a/b", b"//a", b"/a\0b"] {
        assert_eq!(shm_open(bad, CREATE, 0o600), Err(EINVAL));
        assert_eq!(shm_unlink(bad), Err(EINVAL));
    }
    let mut long = [b'a'; 257];
    long[0] = b'/';
    assert_eq!(shm_open(&long, CREATE, 0o600), Err(ENAMETOOLONG));
    close(shm_open(&long[..256], CREATE, 0o600).unwrap()).unwrap();
    shm_unlink(&long[..256]).unwrap();
    assert_eq!(shm_open(NAME, O_WRONLY | O_CREAT, 0o600), Err(EINVAL));
    assert_eq!(shm_open(NAME, O_RDONLY | O_TRUNC, 0), Err(EINVAL));
    assert_eq!(shm_unlink(NAME), Err(ENOENT));
    exclusive_creation();

    let old_mask = umask(0o077).unwrap();
    let fd = shm_open(NAME, CREATE, 0o666).unwrap();
    umask(old_mask).unwrap();
    assert_eq!(fd, 3);
    assert_eq!(fcntl(fd, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    let stat = fstat(fd).unwrap();
    assert_eq!((stat.st_mode & 0o777, stat.st_size), (0o600, 0));
    assert_eq!(shm_open(NAME, CREATE, 0o666), Err(EEXIST));
    let tmp = b"/tmp/shared-probe";
    assert_eq!(open(tmp, O_RDONLY), Err(ENOENT));
    close(open_mode(tmp, CREATE, 0o600).unwrap()).unwrap();
    ftruncate(fd, PAGE as i64).unwrap();

    let child = fork().unwrap();
    if child == 0 {
        close(fd).unwrap();
        let opened = shm_open(NAME, O_RDWR, 0).unwrap();
        let page = mmap(ptr::null_mut(), PAGE, RW, MAP_SHARED, opened, 0).unwrap();
        close(opened).unwrap();
        page.write_volatile(52);
        munmap(page, PAGE).unwrap();
        setuid(1234).unwrap();
        assert_eq!(shm_open(NAME, O_RDONLY, 0), Err(EACCES));
        assert_eq!(shm_unlink(NAME), Err(EACCES));
        exit(0);
    }
    let page = mmap(ptr::null_mut(), PAGE, RW, MAP_SHARED, fd, 0).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(page.read_volatile(), 52);

    let child = fork().unwrap();
    if child == 0 {
        match execve(b"/bin/vm-probe", &[b"vm-probe", b"shm-cloexec"], &[]) {
            Ok(never) => match never {},
            Err(error) => panic!("shm exec: {error}"),
        }
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    let reader = shm_open(NAME, O_RDONLY, 0).unwrap();
    assert_eq!(mmap(ptr::null_mut(), PAGE, RW, MAP_SHARED, reader, 0), Err(EACCES));
    close(reader).unwrap();
    close(fd).unwrap();
    extern "C" fn replace(out: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        assert_eq!(shm_open(NAME, CREATE, 0o600), Err(EEXIST));
        shm_unlink(NAME).unwrap();
        assert_eq!(shm_open(NAME, O_RDONLY, 0), Err(ENOENT));
        let fd = unsafe { dcpu32_user::ffi::shm_open(c"/shared-probe".as_ptr(), CREATE as i32, 0o600) };
        assert!(fd >= 0);
        unsafe { out.cast::<i32>().write(fd) };
        ptr::null_mut()
    }

    let mut new_fd = -1i32;
    let mut thread = 0;
    assert_eq!(dcpu32_user::ffi::pthread_create(&mut thread, ptr::null(), replace, ptr::addr_of_mut!(new_fd).cast()), 0);
    assert_eq!(dcpu32_user::ffi::pthread_join(thread, ptr::null_mut()), 0);
    assert_eq!(page.read_volatile(), 52);
    assert_eq!(fcntl(new_fd, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_ne!(fstat(new_fd).unwrap().st_ino, stat.st_ino);
    assert_eq!(fstat(new_fd).unwrap().st_size, 0);
    ftruncate(new_fd, PAGE as i64).unwrap();
    let replacement = mmap(ptr::null_mut(), PAGE, RW, MAP_SHARED, new_fd, 0).unwrap();
    assert_eq!(replacement.read_volatile(), 0);
    page.write_volatile(19);
    assert_eq!(replacement.read_volatile(), 0);
    munmap(replacement, PAGE).unwrap();
    munmap(page, PAGE).unwrap();
    close(new_fd).unwrap();
    let truncated = shm_open(NAME, O_RDWR | O_TRUNC, 0).unwrap();
    assert_eq!(fstat(truncated).unwrap().st_size, 0);
    close(truncated).unwrap();
    assert_eq!(dcpu32_user::ffi::shm_unlink(c"/shared-probe".as_ptr()), 0);
    close(open(tmp, O_RDONLY).unwrap()).unwrap();
    unlink(tmp).unwrap();
}

fn exclusive_creation() {
    let name = b"/shared-race";
    let child = fork().unwrap();
    let result = shm_open(name, CREATE, 0o600);
    if child == 0 {
        exit(match result {
            Ok(fd) => { close(fd).unwrap(); 0 }
            Err(EEXIST) => 1,
            other => panic!("unexpected exclusive result: {other:?}"),
        });
    }
    let (_, status) = waitpid(child, 0).unwrap();
    match (result, status) {
        (Ok(fd), 256) => close(fd).unwrap(),
        (Err(EEXIST), 0) => (),
        other => panic!("creation was not exclusive: {other:?}"),
    }
    shm_unlink(name).unwrap();
}
