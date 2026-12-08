use dcpu32_os_abi::IO_BUFFER_MAX;
use dcpu32_user::resource::{getrlimit, setrlimit, Rlimit, RLIMIT_FSIZE};
use dcpu32_user::signal::{sigpending, sigprocmask, signal_bit, sigwait, SIGXFSZ, SIG_BLOCK, SIG_SETMASK};
use dcpu32_user::{
    close, exit, ffi, fork, fstat, ftruncate, lseek, open_mode, posix_fallocate, pread, pwrite, truncate,
    unlink, waitpid, write, writev, EBADF, EFBIG, O_APPEND, O_CREAT, O_EXCL, O_RDWR, SEEK_CUR, SEEK_SET,
};

pub fn check(path: &[u8]) {
    let original = getrlimit(RLIMIT_FSIZE).unwrap();
    let limit = Rlimit { rlim_cur: 4, ..original };
    setrlimit(RLIMIT_FSIZE, limit).unwrap();
    let bit = signal_bit(SIGXFSZ).unwrap();
    let mask = sigprocmask(SIG_BLOCK, Some(bit)).unwrap();
    let file = open_mode(path, O_CREAT | O_EXCL | O_APPEND | O_RDWR, 0o600).unwrap();
    assert_eq!(write(file, b"abc"), Ok(3));
    assert_eq!(lseek(file, 0, SEEK_SET), Ok(0));
    assert_eq!(write(file, b"de"), Ok(1)); // Append starts at the actual EOF.
    assert_eq!(write(file, b""), Ok(0));
    assert_eq!(pwrite(file, b"xy", 3), Ok(1));
    let mut data = [0; 4];
    assert_eq!(pread(file, &mut data, 0), Ok(4));
    assert_eq!(&data, b"abcx");
    assert_eq!(sigpending().unwrap() & bit, 0);

    assert_eq!(write(file, b"!"), Err(EFBIG));
    assert_eq!(sigwait(bit), Ok(SIGXFSZ));
    assert_eq!(pwrite(file, b"!", 9), Err(EFBIG));
    assert_eq!(sigwait(bit), Ok(SIGXFSZ));
    assert_eq!(ftruncate(file, 5), Err(EFBIG));
    assert_eq!(sigwait(bit), Ok(SIGXFSZ));
    assert_eq!(posix_fallocate(file, 1, 4), Err(EFBIG));
    assert_eq!(sigwait(bit), Ok(SIGXFSZ));
    setrlimit(RLIMIT_FSIZE, Rlimit { rlim_cur: 2, ..limit }).unwrap();
    assert_eq!(posix_fallocate(file, 1, 1), Ok(()));
    assert_eq!(sigpending().unwrap() & bit, 0);
    let before = fstat(file).unwrap();
    let errno = ffi::__dcpu_errno_location();
    unsafe { errno.write(EBADF as i32) };
    assert_eq!(ffi::posix_fallocate(file, 1, 3), EFBIG as i32);
    assert_eq!(unsafe { errno.read() }, EBADF as i32);
    assert_eq!(sigpending().unwrap() & bit, bit);
    assert_eq!(sigwait(bit), Ok(SIGXFSZ));
    assert_eq!(fstat(file), Ok(before));
    assert_eq!(pread(file, &mut data, 0), Ok(4));
    assert_eq!(&data, b"abcx");
    setrlimit(RLIMIT_FSIZE, limit).unwrap();
    assert_eq!(truncate(path, 5), Err(EFBIG));
    assert_eq!(sigwait(bit), Ok(SIGXFSZ));
    assert_eq!(fstat(file).unwrap().st_size, 4);
    assert_eq!(lseek(file, 0, SEEK_CUR), Ok(4));
    truncate(path, 0).unwrap();
    assert_eq!(lseek(file, 0, SEEK_CUR), Ok(4));

    let scalar_limit = IO_BUFFER_MAX + 137;
    setrlimit(RLIMIT_FSIZE, Rlimit { rlim_cur: scalar_limit as u32, ..limit }).unwrap();
    assert_eq!(write(file, &[b'a'; IO_BUFFER_MAX + 300]), Ok(scalar_limit));
    assert_eq!(fstat(file).unwrap().st_size, scalar_limit as i64);
    assert_eq!(lseek(file, 0, SEEK_CUR), Ok(scalar_limit as i64));
    assert_eq!(sigpending().unwrap() & bit, 0);
    truncate(path, 0).unwrap();

    let limit = Rlimit { rlim_cur: IO_BUFFER_MAX as u32, ..limit };
    setrlimit(RLIMIT_FSIZE, limit).unwrap();
    assert_eq!(writev(file, &[&[b'a'; IO_BUFFER_MAX], b"x"]), Ok(IO_BUFFER_MAX));
    assert_eq!(sigpending().unwrap() & bit, 0);
    assert_eq!(fstat(file).unwrap().st_size, IO_BUFFER_MAX as i64);

    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(getrlimit(RLIMIT_FSIZE), Ok(limit));
        sigprocmask(SIG_SETMASK, Some(mask)).unwrap();
        let _ = write(file, b"!");
        exit(1);
    }
    assert_eq!(waitpid(child, 0), Ok((child, SIGXFSZ)));
    sigprocmask(SIG_SETMASK, Some(mask)).unwrap();
    setrlimit(RLIMIT_FSIZE, original).unwrap();
    close(file).unwrap();
    unlink(path).unwrap();
}
