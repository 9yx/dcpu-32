#![no_std]
#![no_main]

use dcpu32_os_abi::{CALL_READ_BUFFER, IO_BUFFER_MAX, SERVER_PID};
use dcpu32_user::{
    close, dup, exit, fchdir, fcntl, fork, fstat, ftruncate, getcwd, link, lseek, open, open_mode,
    read, read_dir, rename, stat, unlink, waitpid, write, EBADF, EBUSY, EEXIST, EFBIG, EMFILE,
    ENAMETOOLONG, ENOENT, ENOSPC, ENOTDIR, EPERM, EXDEV, F_GETFL, F_SETFL, O_APPEND,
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

fn check_resize(fd: i32) {
    let offset = lseek(fd, 0, SEEK_CUR).unwrap();
    let before = fstat(fd).unwrap();
    assert_eq!(ftruncate(fd, -1), Err(22));
    assert_eq!(ftruncate(fd, 1 << 40), Err(EFBIG));
    assert_eq!(fstat(fd), Ok(before));

    assert_eq!(ftruncate(fd, 8), Ok(()));
    assert_eq!(fstat(fd).unwrap().st_size, 8);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(offset));
    assert_eq!(ftruncate(fd, 16), Ok(()));
    assert_eq!(stat(b"record").unwrap().st_size, 16);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(offset));
    assert_eq!(lseek(fd, 4, SEEK_SET), Ok(4));
    let mut bytes = [0xff; 12];
    assert_eq!(read(fd, &mut bytes), Ok(12));
    assert_eq!(&bytes[..4], &[0xa5; 4]);
    assert_eq!(&bytes[4..], &[0; 8]);
}

fn check_unlink(dir: i32) {
    assert_eq!(unlink(b"/tmp"), Err(EBUSY));
    assert_eq!(unlink(b"/"), Err(EPERM));
    assert_eq!(unlink(b"record/"), Err(ENOTDIR));
    let old = open(b"record", O_RDWR).unwrap();
    let alias = dup(old).unwrap();
    let independent = open(b"record", O_RDONLY).unwrap();
    let inode = fstat(old).unwrap().st_ino;
    assert_eq!(write(old, b"old"), Ok(3));
    assert_eq!(unlink(b"record"), Ok(()));
    assert_eq!(unlink(b"record"), Err(ENOENT));
    assert_eq!(stat(b"record"), Err(ENOENT));
    assert_eq!(fstat(alias).unwrap().st_nlink, 0);
    assert_eq!(open(b"record", O_CREAT | O_EXCL | O_RDWR), Err(ENOSPC));

    assert_eq!(lseek(dir, 0, SEEK_SET), Ok(0));
    let mut entries = [DirEntry::EMPTY; 4];
    loop {
        let count = read_dir(dir, &mut entries, 0).unwrap();
        if count == 0 {
            break;
        }
        assert!(entries[..count].iter().all(|entry| entry.name() != b"record"));
    }

    assert_eq!(unlink(b"a"), Ok(()));
    let new = open(b"record", O_CREAT | O_EXCL | O_RDWR).unwrap();
    let info = fstat(new).unwrap();
    assert_eq!((info.st_nlink, info.st_size), (1, 0));
    assert_ne!(info.st_ino, inode);
    assert_eq!(write(new, b"new"), Ok(3));
    assert_eq!(ftruncate(alias, 3), Ok(()));
    close(old).unwrap();
    close(alias).unwrap();
    assert_eq!(open(b"fresh", O_CREAT | O_RDWR), Err(ENOSPC));
    let mut bytes = [0; 4];
    assert_eq!(read(independent, &mut bytes), Ok(3));
    assert_eq!(&bytes[..3], b"old");
    close(independent).unwrap();

    let fresh = open(b"fresh", O_CREAT | O_RDWR).unwrap();
    assert_eq!(fstat(fresh).unwrap().st_size, 0);
    assert_eq!(ftruncate(fresh, 4), Ok(()));
    assert_eq!(read(fresh, &mut bytes), Ok(4));
    assert_eq!(bytes, [0; 4]);
    assert_eq!(lseek(new, 0, SEEK_SET), Ok(0));
    assert_eq!(read(new, &mut bytes), Ok(3));
    assert_eq!(&bytes[..3], b"new");
    close(fresh).unwrap();
    close(new).unwrap();
}

fn check_names() {
    const RENAME_OP: u32 = 36;
    const EFAULT: u32 = 14;
    const EINVAL: u32 = 22;
    let source = open(b"source", O_CREAT | O_EXCL | O_RDWR).unwrap();
    let target = open(b"target", O_CREAT | O_EXCL | O_RDWR).unwrap();
    assert_eq!(write(source, b"src"), Ok(3));
    assert_eq!(write(target, b"old"), Ok(3));
    let old_target = fstat(target).unwrap();

    // A split that lies, an ordinary call without a grant and a range
    // crossing into an unmapped page must all leave both names intact.
    let pair = b"sourcetarget";
    for (call, split, address, errno) in [
        (CALL_READ_BUFFER, 13, pair.as_ptr() as u32, EINVAL),
        (1, 6, pair.as_ptr() as u32, EINVAL),
        (CALL_READ_BUFFER, 6, 0x7fff_fff8, EFAULT),
    ] {
        let reply = unsafe {
            dcpu32_guest::syscall(call, SERVER_PID, [RENAME_OP, split, address, pair.len() as u32])
        };
        assert_eq!(reply.words[0], errno);
        assert_eq!(stat(b"source"), fstat(source));
        assert_eq!(stat(b"target"), Ok(old_target));
    }
    assert_eq!(rename(b"absent", b"target"), Err(ENOENT));
    assert_eq!(rename(b"source", b"absent/child"), Err(ENOENT));
    assert_eq!(rename(b"source", b"missing/"), Err(ENOTDIR));
    assert_eq!(rename(b"source", b"../tmp/."), Err(EINVAL));
    assert_eq!(rename(b"source", b"bad\0name"), Err(EINVAL));
    assert_eq!(rename(b"source", b"/other"), Err(EXDEV));
    assert_eq!(link(b"source", b"/other"), Err(EXDEV));
    assert_eq!(link(b"/tmp", b"directory-link"), Err(EPERM));
    assert_eq!(link(b"source", &[b'x'; 258]), Err(ENAMETOOLONG));
    assert_eq!(stat(b"target"), Ok(old_target));

    assert_eq!(link(b"source", b"alias"), Ok(()));
    assert_eq!(link(b"source", b"alias"), Err(EEXIST));
    assert_eq!(rename(b"source", b"alias"), Ok(()));
    assert_eq!(stat(b"source"), stat(b"alias"));
    assert_eq!(stat(b"alias").unwrap().st_nlink, 2);
    assert_eq!(rename(b"./source", b"/tmp/target"), Ok(()));
    assert_eq!(stat(b"source"), Err(ENOENT));
    assert_eq!(stat(b"target"), fstat(source));
    assert_eq!(stat(b"target"), stat(b"alias"));
    assert_eq!(fstat(target).unwrap().st_nlink, 0);

    let dir = open(b".", O_RDONLY | O_DIRECTORY).unwrap();
    let mut entries = [DirEntry::EMPTY; 4];
    assert_eq!(read_dir(dir, &mut entries, 0), Ok(4));
    assert_eq!(entries[2].name(), b"target");
    assert_eq!(entries[3].name(), b"alias");
    assert_eq!(entries[2].d_ino, entries[3].d_ino);
    assert_eq!(entries[2].d_ino, fstat(source).unwrap().st_ino);
    close(dir).unwrap();

    let mut bytes = [0; 3];
    assert_eq!(lseek(target, 0, SEEK_SET), Ok(0));
    assert_eq!(read(target, &mut bytes), Ok(3));
    assert_eq!(&bytes, b"old");
    let current = open(b"target", O_RDONLY).unwrap();
    assert_eq!(read(current, &mut bytes), Ok(3));
    assert_eq!(&bytes, b"src");
    assert_eq!(unlink(b"alias"), Ok(()));
    assert_eq!(fstat(source).unwrap().st_nlink, 1);
    assert_eq!(unlink(b"target"), Ok(()));
    assert_eq!(fstat(source).unwrap().st_nlink, 0);
    for fd in [source, target, current] {
        close(fd).unwrap();
    }
}

fn check_full_namespace() {
    let name = |index: u8| [b'l', b'a' + index / 26, b'a' + index % 26];
    let fd = open(b"full", O_CREAT | O_EXCL | O_RDWR).unwrap();
    for index in 0..31 {
        assert_eq!(link(b"full", &name(index)), Ok(()));
    }
    assert_eq!(link(b"full", b"extra"), Err(ENOSPC));
    assert_eq!(open(b"extra", O_CREAT | O_RDWR), Err(ENOSPC));
    assert_eq!(stat(b"extra"), Err(ENOENT));
    assert_eq!(fstat(fd).unwrap().st_nlink, 32);
    assert_eq!(rename(b"full", b"renamed"), Ok(()));
    assert_eq!(rename(b"renamed", &name(0)), Ok(()));
    assert_eq!(stat(b"full"), Err(ENOENT));
    assert_eq!(stat(b"renamed"), fstat(fd));
    assert_eq!(fstat(fd).unwrap().st_nlink, 32);
    for index in 0..31 {
        unlink(&name(index)).unwrap();
    }
    unlink(b"renamed").unwrap();
    close(fd).unwrap();
}

fn run() -> i32 {
    const WRITE_FILE_BUFFER: u32 = 32;
    check_mount();
    let dir = open(b"/tmp", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(fchdir(dir), Ok(()));
    assert_eq!(getcwd(&mut [0; 5]).unwrap(), b"/tmp");
    check_names();
    check_full_namespace();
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
    assert_eq!(ftruncate(read_only, 0), Err(EBADF));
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
    check_resize(fd);
    close(truncate).unwrap();
    close(fd).unwrap();

    let mut entries = [DirEntry::EMPTY; 4];
    assert_eq!(read_dir(dir, &mut entries, 0), Ok(3));
    assert_eq!(entries[2].name(), b"record");
    assert_eq!(entries[2].d_ino, stat(b"record").unwrap().st_ino);
    for suffix in b'a'..=b'o' {
        close(open(&[suffix], O_CREAT | O_WRONLY).unwrap()).unwrap();
    }
    assert_eq!(open(b"extra", O_CREAT | O_WRONLY), Err(ENOSPC));
    assert_eq!(stat(b"extra"), Err(ENOENT));
    check_unlink(dir);
    close(dir).unwrap();
    i32::from(write(1, b"tmpfs ok\n") != Ok(9))
}
