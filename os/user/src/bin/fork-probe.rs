#![no_std]
#![no_main]

use core::ptr::addr_of_mut;
use dcpu32_os_abi::WNOHANG;
use dcpu32_user::{close, exit, fork, getpid, open, read, waitpid, write, EBADF, O_RDONLY};

dcpu32_user::entry!(run);

static mut PRIVATE: u32 = 0;

fn run() -> i32 {
    const ECHILD: u32 = 10;
    let private = addr_of_mut!(PRIVATE);
    unsafe { private.write_volatile(0x28) };
    let file = open(b"/fork-data", O_RDONLY).unwrap();
    assert_eq!(close(1), Ok(()));

    let mut byte = [0];
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(unsafe { private.read_volatile() }, 0x28);
        unsafe { private.write_volatile(0x73) };
        assert_eq!(write(1, b"closed"), Err(EBADF));
        assert_eq!(read(file, &mut byte), Ok(1));
        assert_eq!(&byte, b"A");
        assert_eq!(close(file), Ok(()));
        assert_eq!(read(0, &mut byte), Ok(1));
        assert_eq!(&byte, b"\n");
        exit(42);
    }

    assert_eq!(waitpid(child, WNOHANG), Ok((0, 0)));
    assert_eq!(waitpid(child, 0), Ok((child, 42 << 8)));
    assert_eq!(unsafe { private.read_volatile() }, 0x28);
    assert_eq!(waitpid(child, 0), Err(ECHILD));
    assert_eq!(read(file, &mut byte), Ok(1));
    assert_eq!(&byte, b"B");
    assert_eq!(close(file), Ok(()));

    unsafe { private.write_volatile(0x51) };
    let second = fork().unwrap();
    if second == 0 {
        assert_eq!(unsafe { private.read_volatile() }, 0x51);
        assert_ne!(getpid().unwrap(), child as u32);
        // The fault must be reported to the parent through waitpid.
        unsafe { (0xffff_3000 as *mut u32).write_volatile(1) };
        exit(99);
    }
    assert_ne!(child, second);
    assert_eq!(waitpid(child, WNOHANG), Err(ECHILD));
    assert_eq!(waitpid(-1, 0), Ok((second, 11)));
    assert_eq!(waitpid(-1, WNOHANG), Err(ECHILD));
    let result = b"fork and waitpid ok\n";
    i32::from(write(2, result) != Ok(result.len()))
}
