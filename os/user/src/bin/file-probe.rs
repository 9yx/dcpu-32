#![no_std]
#![no_main]

use dcpu32_user::{
    close, dup, dup2, fcntl, lseek, open, read, tcgetattr, write, EBADF, FD_CLOFORK, F_GETFD,
    F_GETFL, F_SETFL, O_CLOFORK, O_NONBLOCK, O_RDONLY, O_WRONLY, SEEK_CUR, SEEK_END, SEEK_SET,
};

#[repr(align(4096))]
struct PageBuffer([u8; 3 * 4096]);

static mut DESTINATION: PageBuffer = PageBuffer([0; 3 * 4096]);

dcpu32_user::entry!(run);

fn require(condition: bool) {
    assert!(condition, "file probe");
}

fn check_bulk_read(fd: i32) {
    use dcpu32_os_abi::{CALL_WRITE_BUFFER, SERVER_PID};
    const READ_BUFFER_OP: u32 = 20;
    const EFAULT: u32 = 14;
    const EINVAL: u32 = 22;
    for (call, addr, expected) in [
        (1, 0x7fff_0000, EINVAL),
        (CALL_WRITE_BUFFER, 0xffff_3000, EFAULT),
        (CALL_WRITE_BUFFER, 0x7fff_fff8, EFAULT),
    ] {
        let reply = unsafe { dcpu32_guest::syscall(call, SERVER_PID, [READ_BUFFER_OP, fd as u32, addr, 16]) };
        require(reply.status == 0 && reply.words[0] == expected);
        require(lseek(fd, 0, SEEK_CUR) == Ok(508));
    }
    let ptr = core::ptr::addr_of_mut!(DESTINATION);
    let array = unsafe { &mut (*ptr).0 };
    let around = &mut array[4090..4108];
    around.fill(0xa5);
    require(read(fd, &mut around[1..17]) == Ok(12));
    require(&around[1..13] == b"--xyz12345Z!" && around[0] == 0xa5 && around[13..] == [0xa5; 5]);
    require(lseek(fd, 0, SEEK_CUR) == Ok(520));
}

fn check_read_larger_than_one_grant() {
    const FILE_LEN: usize = 8201;
    let fd = open(b"/bulk.bin", O_RDONLY).unwrap();
    let ptr = core::ptr::addr_of_mut!(DESTINATION);
    let array = unsafe { &mut (*ptr).0 };
    let data = &mut array[10..9010];
    data[FILE_LEN..].fill(0xa5);
    require(read(fd, data) == Ok(FILE_LEN));
    require(data[..FILE_LEN].iter().enumerate().all(|(i, &byte)| byte == i as u8));
    require(data[FILE_LEN..].iter().all(|&byte| byte == 0xa5));
    require(read(fd, data) == Ok(0));
    require(lseek(fd, 0, SEEK_CUR) == Ok(FILE_LEN as i64));
    require(close(fd) == Ok(()));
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

    let second = open(b"docs/first-note.txt", O_RDONLY | O_NONBLOCK | O_CLOFORK).unwrap();
    let alias = dup(first).unwrap();
    require(fcntl(second, F_GETFD, 0) == Ok(FD_CLOFORK as i32));
    require(fcntl(second, F_GETFL, 0) == Ok(O_NONBLOCK as i32));
    require(fcntl(first, F_GETFL, 0) == Ok(0));
    require(fcntl(alias, F_SETFL, O_NONBLOCK) == Ok(0));
    require(fcntl(first, F_GETFL, 0) == Ok(O_NONBLOCK as i32));
    require(fcntl(second, F_SETFL, 0) == Ok(0));
    require(fcntl(first, F_GETFL, 0) == Ok(O_NONBLOCK as i32));
    require(read(first, &mut bytes[..4]) == Ok(4) && &bytes[..4] == b"ABCD");
    require(read(alias, &mut bytes[..4]) == Ok(4) && &bytes[..4] == b"EFGH");
    require(lseek(first, 0, SEEK_CUR) == Ok(8));
    require(read(second, &mut bytes[..4]) == Ok(4) && &bytes[..4] == b"ABCD");
    require(lseek(alias, 510, SEEK_SET) == Ok(510));
    require(read(first, &mut bytes) == Ok(8) && &bytes == b"xyz12345");
    require(lseek(alias, 508, SEEK_SET) == Ok(508));
    check_bulk_read(first);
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
    check_read_larger_than_one_grant();
    i32::from(write(1, b"file I/O ok\n") != Ok(12))
}
