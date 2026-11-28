#![no_std]
#![no_main]

use core::ptr::addr_of_mut;
use dcpu32_user::{
    execve, exit, fork, open, read, waitpid, write, O_CLOEXEC, O_RDONLY,
};

dcpu32_user::entry!(run);

static mut BEFORE_EXEC: u32 = 0;

fn run() -> i32 {
    const ENOENT: u32 = 2;
    const ENOEXEC: u32 = 8;
    const EACCES: u32 = 13;
    let regular = open(b"/exec-data", O_RDONLY).unwrap();
    let marked = open(b"/exec-data", O_RDONLY | O_CLOEXEC).unwrap();
    assert_eq!((regular, marked), (3, 4));
    let mut byte = [0];
    assert_eq!(read(regular, &mut byte), Ok(1));
    assert_eq!(&byte, b"A");

    let child = fork().unwrap();
    if child == 0 {
        let marker = addr_of_mut!(BEFORE_EXEC);
        unsafe { marker.write_volatile(29) };
        assert_eq!(execve(b"/missing", &[], &[]), Err(ENOENT));
        assert_eq!(execve(b"/noexec", &[], &[]), Err(EACCES));
        assert_eq!(execve(b"/malformed", &[], &[]), Err(ENOEXEC));
        assert_eq!(unsafe { marker.read_volatile() }, 29);
        assert_eq!(read(marked, &mut byte), Ok(1));
        assert_eq!(&byte, b"A");

        let _ = execve(
            b"/target-program",
            &[b"program name", b"", b"first"],
            &[b"STAGE=one", b"BYTE=\xff"],
        );
        exit(121);
    }

    assert_eq!(waitpid(child, 0), Ok((child, 37 << 8)));
    assert_eq!(read(regular, &mut byte), Ok(1));
    assert_eq!(&byte, b"D");
    assert_eq!(read(marked, &mut byte), Ok(1));
    assert_eq!(&byte, b"B");
    let output = b"exec preserved PID and file state\n";
    i32::from(write(1, output) != Ok(output.len()))
}
