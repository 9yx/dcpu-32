#![no_std]
#![no_main]

use dcpu32_os_abi::{CALL_READ_BUFFER, IO_BUFFER_MAX, SERVER_PID};
use dcpu32_user::{
    close, dup, exit, fchdir, fcntl, fork, fstat, getcwd, lseek, open, open_mode, read, read_dir,
    stat, waitpid, write, EBADF, EEXIST, EFBIG, EMFILE, ENOENT, ENOSPC, F_GETFL, F_SETFL, O_APPEND,
    O_CREAT, O_DIRECTORY, O_EXCL, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY, SEEK_CUR, SEEK_END, SEEK_SET,
};
use dcpu32_user::{dirent::{DirEntry, DT_DIR}, stat::S_IFREG};

dcpu32_user::entry!(run);

fn check_mount() {
    assert_eq!(stat(b"/tmp/hidden"), Err(ENOENT));
    let root = open(b"/", O_RDONLY | O_DIRECTORY).unwrap();
    let mut entries = [DirEntry::EMPTY; 2];
    let mut mounts = 0;
    loop {
        let count = read_dir(root, &mut entries, 0).unwrap();
        if count == 0 {
            break;
        }
        for entry in &entries[..count] {
            if entry.name() == b"tmp" {
                assert_eq!(entry.d_type, DT_DIR);
                assert_eq!(entry.d_ino, stat(b"/tmp").unwrap().st_ino);
                mounts += 1;
            }
        }
    }
    assert_eq!(mounts, 1);
    close(root).unwrap();
}

fn check_append(fd: i32) {
    let append = open(b"record", O_WRONLY | O_APPEND).unwrap();
    let other = open(b"record", O_WRONLY).unwrap();
    let alias = dup(other).unwrap();
    assert_eq!(fcntl(other, F_SETFL, O_APPEND), Ok(0));
    assert_eq!(fcntl(alias, F_GETFL, 0), Ok((O_APPEND | O_WRONLY) as i32));
    assert_eq!(lseek(append, 0, SEEK_SET), Ok(0));
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(write(alias, &[b'c'; 64]), Ok(64));
        exit(0);
    }
    assert_eq!(write(append, &[b'p'; 64]), Ok(64));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(fstat(fd).unwrap().st_size, 132);
    let mut bytes = [0; 128];
    assert_eq!(lseek(fd, 4, SEEK_SET), Ok(4));
    assert_eq!(read(fd, &mut bytes), Ok(128));
    assert!(bytes.as_slice() == [[b'c'; 64], [b'p'; 64]].as_flattened()
        || bytes.as_slice() == [[b'p'; 64], [b'c'; 64]].as_flattened());
    assert_eq!(read(other, &mut bytes), Err(EBADF));
    for fd in [append, other, alias] {
        close(fd).unwrap();
    }
}

fn run() -> i32 {
    const WRITE_FILE_BUFFER: u32 = 32;
    check_mount();
    let dir = open(b"/tmp", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(fchdir(dir), Ok(()));
    assert_eq!(getcwd(&mut [0; 5]).unwrap(), b"/tmp");
    let fd = open_mode(b"record", O_CREAT | O_EXCL | O_RDWR, 0o640).unwrap();
    assert_eq!(open(b"record", O_CREAT | O_EXCL | O_RDWR), Err(EEXIST));
    assert_eq!(open(b"missing/child", O_CREAT | O_RDWR), Err(ENOENT));
    assert_eq!(open(b"/outside", O_CREAT | O_RDWR), Err(30));
    assert_eq!(fstat(fd).unwrap().st_mode, S_IFREG | 0o640);
    assert_eq!(write(fd, b"seed"), Ok(4));
    for (call, address, errno) in [(1, 0, 22), (CALL_READ_BUFFER, 0x7fff_fff8, 14)] {
        let reply = unsafe { dcpu32_guest::syscall(call, SERVER_PID, [WRITE_FILE_BUFFER, fd as u32, address, 16]) };
        assert_eq!(reply.words[0], errno);
        assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(4));
        assert_eq!(fstat(fd).unwrap().st_size, 4);
    }
    check_append(fd);
    let read_only = open(b"record", O_RDONLY).unwrap();
    assert_eq!(write(read_only, &[7; 16]), Err(EBADF));
    close(read_only).unwrap();

    let mut aliases = [0; 27];
    for alias in &mut aliases {
        *alias = dup(fd).unwrap();
    }
    assert_eq!(open(b"absent", O_CREAT | O_RDWR), Err(EMFILE));
    assert_eq!(open(b"record", O_TRUNC | O_RDWR), Err(EMFILE));
    assert_eq!(fstat(fd).unwrap().st_size, 132);
    assert_eq!(stat(b"absent"), Err(ENOENT));
    for alias in aliases {
        close(alias).unwrap();
    }

    let truncate = open(b"record", O_TRUNC | O_WRONLY).unwrap();
    assert_eq!(lseek(fd, 0, SEEK_END), Ok(0));
    assert_eq!(lseek(truncate, 4, SEEK_SET), Ok(4));
    let pattern = &[0xa5; IO_BUFFER_MAX + 1];
    assert_eq!(write(truncate, pattern), Ok(IO_BUFFER_MAX));
    assert_eq!(lseek(fd, 0, SEEK_SET), Ok(0));
    let mut bytes = [0xff; 13];
    assert_eq!(read(fd, &mut bytes), Ok(13));
    assert_eq!(&bytes[..4], &[0; 4]);
    assert_eq!(&bytes[4..], &[0xa5; 9]);
    assert_eq!(lseek(truncate, 65535, SEEK_SET), Ok(65535));
    assert_eq!(write(truncate, b"end"), Ok(1));
    assert_eq!(write(truncate, b"x"), Err(EFBIG));
    assert_eq!(fstat(fd), stat(b"record"));
    assert_eq!(fstat(fd).unwrap().st_size, 65536);
    close(truncate).unwrap();
    close(fd).unwrap();

    let mut entries = [DirEntry::EMPTY; 4];
    assert_eq!(read_dir(dir, &mut entries, 0), Ok(3));
    assert_eq!(entries[2].name(), b"record");
    assert_eq!(entries[2].d_ino, stat(b"record").unwrap().st_ino);
    close(dir).unwrap();
    for suffix in b'a'..=b'o' {
        close(open(&[suffix], O_CREAT | O_WRONLY).unwrap()).unwrap();
    }
    assert_eq!(open(b"extra", O_CREAT | O_WRONLY), Err(ENOSPC));
    assert_eq!(stat(b"extra"), Err(ENOENT));
    i32::from(write(1, b"tmpfs ok\n") != Ok(9))
}
