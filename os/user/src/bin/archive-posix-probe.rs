//! Exercise the ordinary POSIX ABI with an isolated 9P archive.
#![no_std]
#![no_main]

use dcpu32_user::{
    close,
    dirent::{DirEntry, DT_DIR},
    dup, exit, fchdir, fork, fstat, open, read, read_dir, setuid, stat, waitpid, write, EACCES,
    O_DIRECTORY, O_RDONLY,
};

dcpu32_user::entry!(run);

fn run() -> i32 {
    let root = open(b"/", O_RDONLY | O_DIRECTORY).unwrap();
    let tmp_inode = stat(b"/tmp").unwrap().st_ino;
    let dev_inode = stat(b"/dev").unwrap().st_ino;
    let mut entries = [DirEntry::EMPTY; 1];
    for name in [
        b".".as_slice(),
        b"..",
        b"bin",
        b"locked",
        b"data",
        b"alias",
        b"tmp",
        b"dev",
    ] {
        assert_eq!(read_dir(root, &mut entries, 0), Ok(1));
        assert_eq!(entries[0].name(), name);
        match name {
            b"tmp" => assert_eq!((entries[0].d_ino, entries[0].d_type), (tmp_inode, DT_DIR)),
            b"dev" => assert_eq!((entries[0].d_ino, entries[0].d_type), (dev_inode, DT_DIR)),
            _ => (),
        }
    }
    assert_eq!(read_dir(root, &mut entries, 0), Ok(0));
    close(root).unwrap();

    for _ in 0..24 {
        let fd = open(b"/alias", O_RDONLY).unwrap();
        assert_eq!(fstat(fd), stat(b"/data"));
        close(fd).unwrap();
    }

    let fd = open(b"/data", O_RDONLY).unwrap();
    let shared = dup(fd).unwrap();
    let mut byte = [0; 1];
    assert_eq!(read(fd, &mut byte), Ok(1));
    assert_eq!(byte, *b"a");
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(read(shared, &mut byte), Ok(1));
        assert_eq!(byte, *b"b");
        exit(0);
    }
    close(fd).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(read(shared, &mut byte), Ok(1));
    assert_eq!(byte, *b"c");
    close(shared).unwrap();

    let directory = open(b"/locked", O_RDONLY | O_DIRECTORY).unwrap();
    fchdir(directory).unwrap();
    close(directory).unwrap();
    close(open(b"visible", O_RDONLY).unwrap()).unwrap();
    setuid(1000).unwrap();
    assert_eq!(open(b"visible", O_RDONLY), Err(EACCES));
    assert_eq!(open(b"/locked/visible", O_RDONLY), Err(EACCES));
    close(open(b"/alias", O_RDONLY).unwrap()).unwrap();

    let result = b"POSIX over 9P ok\n";
    i32::from(write(1, result) != Ok(result.len()))
}
