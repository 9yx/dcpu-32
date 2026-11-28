#![no_std]
#![no_main]

use core::{ffi::CStr, panic::PanicInfo, ptr::addr_of_mut};
use dcpu32_guest::{Args, StartBlock};
use dcpu32_user::{
    execve, exit, fcntl, getcwd, getegid, geteuid, getgid, getgroups, getpid, getuid, read, setegid, write,
    EBADF, FD_CLOFORK, F_GETFD,
};

static mut NEW_IMAGE_DATA: u32 = 0;

#[no_mangle]
unsafe extern "C" fn _start(block: *const StartBlock) -> ! {
    assert!(!block.is_null());
    let block = unsafe { &*block };
    let args = unsafe { Args::from_start(block) }.unwrap();
    assert_eq!(unsafe { block.argv.add(args.len()).read() }, core::ptr::null());
    assert_eq!(getpid(), Ok(3));
    assert_eq!((getuid(), geteuid(), getgid(), getegid()), (Ok(0), Ok(1001), Ok(42), Ok(43)));
    let mut groups = [0; 2];
    assert_eq!(getgroups(&mut groups), Ok(2));
    assert_eq!(groups, [44, 45]);
    setegid(42).unwrap();
    setegid(43).unwrap();
    assert_eq!(getcwd(&mut [0; 10]).unwrap(), b"/programs");
    assert_eq!(fcntl(3, F_GETFD, 0), Ok(FD_CLOFORK as i32));
    let marker = addr_of_mut!(NEW_IMAGE_DATA);
    assert_eq!(unsafe { marker.read_volatile() }, 0);
    unsafe { marker.write_volatile(81) };

    let stage = unsafe { CStr::from_ptr(block.envp.read()) }.to_bytes();
    let mut byte = [0];
    assert_eq!(read(4, &mut byte), Err(EBADF));
    if stage == b"STAGE=one" {
        assert_eq!(args.len(), 3);
        assert_eq!(args.get(0), Some(&b"program name"[..]));
        assert_eq!(args.get(1), Some(&b""[..]));
        assert_eq!(args.get(2), Some(&b"first"[..]));
        assert_eq!(unsafe { CStr::from_ptr(block.envp.add(1).read()) }.to_bytes(), b"BYTE=\xff");
        assert!(unsafe { block.envp.add(2).read() }.is_null());
        assert_eq!(read(3, &mut byte), Ok(1));
        assert_eq!(&byte, b"B");
        let _ = execve(b"target-program", &[b"second"], &[b"STAGE=two"]);
        exit(122);
    }

    assert_eq!(stage, b"STAGE=two");
    assert!(unsafe { block.envp.add(1).read() }.is_null());
    assert_eq!(args.len(), 1);
    assert_eq!(args.get(0), Some(&b"second"[..]));
    assert_eq!(read(3, &mut byte), Ok(1));
    assert_eq!(&byte, b"C");
    assert_eq!(write(1, b"exec argv and envp ok\n"), Ok(22));
    exit(37);
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(127);
}
