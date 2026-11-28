#![no_std]
#![no_main]

use core::ptr::addr_of_mut;
use dcpu32_user::{
    chdir, close, dup2, execve, exit, fcntl, fork, open, pipe, read, setegid, seteuid, setgid, setgroups,
    waitpid, write, FD_CLOEXEC, FD_CLOFORK, F_SETFD, O_RDONLY,
};

dcpu32_user::entry!(run);

static mut BEFORE_EXEC: u32 = 0;

fn run() -> i32 {
    const ENOENT: u32 = 2;
    const ENOEXEC: u32 = 8;
    const EACCES: u32 = 13;
    let regular = open(b"/exec-data", O_RDONLY).unwrap();
    let marked = open(b"/exec-data", O_RDONLY).unwrap();
    assert_eq!(fcntl(marked, F_SETFD, FD_CLOEXEC), Ok(0));
    assert_eq!((regular, marked), (3, 4));
    let mut byte = [0];
    assert_eq!(read(regular, &mut byte), Ok(1));
    assert_eq!(&byte, b"A");

    let (input, output) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(fcntl(regular, F_SETFD, FD_CLOFORK), Ok(0));
        close(input).unwrap();
        assert_eq!(dup2(output, 1), Ok(1));
        close(output).unwrap();
        let marker = addr_of_mut!(BEFORE_EXEC);
        unsafe { marker.write_volatile(29) };
        assert_eq!(chdir(b"/programs"), Ok(()));
        assert_eq!(execve(b"/missing", &[], &[]), Err(ENOENT));
        assert_eq!(execve(b"/noexec", &[], &[]), Err(EACCES));
        setgid(42).unwrap();
        setegid(43).unwrap();
        setgroups(&[44, 45]).unwrap();
        seteuid(1001).unwrap();
        assert_eq!(execve(b"/owner-exec", &[], &[]), Err(EACCES));
        assert_eq!(execve(b"/malformed", &[], &[]), Err(ENOEXEC));
        assert_eq!(unsafe { marker.read_volatile() }, 29);
        assert_eq!(read(marked, &mut byte), Ok(1));
        assert_eq!(&byte, b"A");

        let _ = execve(
            b"./target-program",
            &[b"program name", b"", b"first"],
            &[b"STAGE=one", b"BYTE=\xff"],
        );
        exit(121);
    }

    close(output).unwrap();
    let mut stream = [0; 32];
    let mut used = 0;
    while used < stream.len() {
        let n = read(input, &mut stream[used..]).unwrap();
        if n == 0 {
            break;
        }
        used += n;
    }
    assert_eq!(&stream[..used], b"exec argv and envp ok\n");
    assert_eq!(write(1, &stream[..used]), Ok(used));
    close(input).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 37 << 8)));
    assert_eq!(read(regular, &mut byte), Ok(1));
    assert_eq!(&byte, b"D");
    assert_eq!(read(marked, &mut byte), Ok(1));
    assert_eq!(&byte, b"B");
    let output = b"exec preserved PID and file state\n";
    i32::from(write(1, output) != Ok(output.len()))
}
