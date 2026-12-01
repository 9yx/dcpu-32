use dcpu32_user::{
    close, dup, ffi, fstat, lseek, open, open_mode, pipe, posix_fallocate, pread, preadv, pwritev, write,
    EBADF, EFBIG, EINVAL, ESPIPE, O_APPEND, O_CREAT, O_EXCL, O_RDONLY, O_RDWR, SEEK_CUR,
};

const END: i64 = 4103;

pub fn create(path: &[u8]) {
    let fd = open_mode(path, O_CREAT | O_EXCL | O_RDWR | O_APPEND, 0o600).unwrap();
    assert_eq!(write(fd, b"seed"), Ok(4));
    let alias = dup(fd).unwrap();
    let reader = open(path, O_RDONLY).unwrap();
    assert_eq!(posix_fallocate(reader, 0, 1), Err(EBADF));
    close(reader).unwrap();
    assert_eq!(posix_fallocate(-1, 0, 1), Err(EBADF));
    assert_eq!(posix_fallocate(fd, -1, 1), Err(EINVAL));
    assert_eq!(posix_fallocate(fd, 0, -1), Err(EINVAL));
    assert_eq!(posix_fallocate(fd, i64::MAX, 1), Err(EFBIG));
    let (source, sink) = pipe().unwrap();
    assert_eq!(posix_fallocate(source, 0, 1), Err(ESPIPE));
    assert_eq!(posix_fallocate(sink, 0, 1), Err(ESPIPE));
    close(source).unwrap();
    close(sink).unwrap();

    let errno = ffi::__dcpu_errno_location();
    unsafe { errno.write(73) };
    assert_eq!(ffi::posix_fallocate(fd, 0, 0), EINVAL as i32);
    assert_eq!(unsafe { errno.read() }, 73);
    assert_eq!(ffi::posix_fallocate(alias, 4096, END - 4096), 0);
    assert_eq!(unsafe { errno.read() }, 73);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(4));
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(4));
    assert_eq!(fstat(fd).unwrap().st_size, END);
    let before = fstat(fd).unwrap();
    assert_eq!(posix_fallocate(alias, 2, 1), Ok(()));
    assert_eq!(fstat(fd), Ok(before));
    close(alias).unwrap();
    close(fd).unwrap();
    let writer = open(path, O_RDWR).unwrap();
    let mut tail = [0xff; 8];
    assert_eq!(pread(writer, &mut tail, END - 8), Ok(8));
    assert_eq!(tail, [0; 8]);
    assert_eq!(pwritev(writer, &[b"", b"Z"], END - 1), Ok(1));
    close(writer).unwrap();
    verify(path);
}

pub fn verify(path: &[u8]) {
    let fd = open(path, O_RDONLY).unwrap();
    assert_eq!(fstat(fd).unwrap().st_size, END);
    let mut prefix = [0xff; 5];
    let mut tail = [0xff; 9];
    assert_eq!(pread(fd, &mut prefix, 0), Ok(5));
    assert_eq!(&prefix, b"seed\0");
    let (a, b) = tail.split_at_mut(4);
    assert_eq!(preadv(fd, &mut [a, b], END - 8), Ok(8));
    assert_eq!(&tail, b"\0\0\0\0\0\0\0Z\xff");
    close(fd).unwrap();
}
