#![no_std]
#![no_main]

use dcpu32_user::{
    close, dup, dup2, lseek, open, read, tcgetattr, write, EBADF, O_RDONLY, O_WRONLY, SEEK_CUR,
    SEEK_END, SEEK_SET,
};

dcpu32_user::entry!(run);

fn require(condition: bool) {
    assert!(condition, "file probe");
}

fn run() -> i32 {
    const PATH: &[u8] = b"/docs//./first-note.txt";
    const ENOENT: u32 = 2;
    const EIO: u32 = 5;
    const ENOTDIR: u32 = 20;
    const EISDIR: u32 = 21;
    const EINVAL: u32 = 22;
    const ENOTTY: u32 = 25;
    const ESPIPE: u32 = 29;
    const EROFS: u32 = 30;
    let mut bytes = [0; 8];
    let first = match open(PATH, O_RDONLY) {
        Ok(fd) => fd,
        Err(ENOENT) => return i32::from(write(1, b"no volume\n") != Ok(10)),
        Err(EIO) => return i32::from(write(1, b"volume error\n") != Ok(13)),
        Err(_) => return 1,
    };
    require(open(PATH, O_WRONLY) == Err(EROFS));
    require(open(b"/docs/missing", O_RDONLY) == Err(ENOENT));
    require(open(b"/docs/../docs/first-note.txt/extra", O_RDONLY) == Err(ENOTDIR));
    require(open(b"/docs/", O_RDONLY) == Err(EISDIR));
    require(tcgetattr(first) == Err(ENOTTY));
    require(lseek(1, 0, SEEK_CUR) == Err(ESPIPE));

    let second = open(b"docs/first-note.txt", O_RDONLY).unwrap();
    let alias = dup(first).unwrap();
    require(read(first, &mut bytes[..4]) == Ok(4) && &bytes[..4] == b"ABCD");
    require(read(alias, &mut bytes[..4]) == Ok(4) && &bytes[..4] == b"EFGH");
    require(lseek(first, 0, SEEK_CUR) == Ok(8));
    require(read(second, &mut bytes[..4]) == Ok(4) && &bytes[..4] == b"ABCD");
    require(lseek(alias, 510, SEEK_SET) == Ok(510));
    require(read(first, &mut bytes) == Ok(8) && &bytes == b"xyz12345");
    require(lseek(alias, 508, SEEK_SET) == Ok(508));
    let mut wide = [0; 16];
    require(read(first, &mut wide) == Ok(12) && &wide[..12] == b"--xyz12345Z!");
    require(lseek(alias, -2, SEEK_END) == Ok(518));
    require(dup2(alias, second) == Ok(second));
    require(close(first) == Ok(()) && close(alias) == Ok(()));
    require(read(first, &mut bytes) == Err(EBADF));
    require(read(second, &mut bytes) == Ok(2) && &bytes[..2] == b"Z!");
    require(read(second, &mut bytes) == Ok(0));
    require(lseek(second, -1, SEEK_SET) == Err(EINVAL));
    require(lseek(second, 0, SEEK_CUR) == Ok(520));
    require(lseek(second, 1 << 33, SEEK_SET) == Ok(1 << 33));
    require(read(second, &mut bytes) == Ok(0));
    require(close(second) == Ok(()));
    for _ in 0..40 {
        require(close(open(PATH, O_RDONLY).unwrap()) == Ok(()));
    }
    i32::from(write(1, b"file I/O ok\n") != Ok(12))
}
