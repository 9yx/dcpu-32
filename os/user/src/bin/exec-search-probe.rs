#![no_std]
#![no_main]

use core::{ffi::CStr, panic::PanicInfo, ptr::{self, null}};
use dcpu32_guest::{Args, StartBlock};
use dcpu32_user::{
    self as os, execve, execvp, ffi, fork, spawn::posix_spawnp, waitpid,
    E2BIG, EACCES, ENOENT, ENOEXEC, ENOMEM, O_EXEC,
};

const EINVAL: u32 = 22;
const ARGS: &[&[u8]] = &[b"ignored argv[0]", b"hello world"];
const ENV: &[&[u8]] = &[b"PATH=/scripts", b"EXEC_MARK=kept"];

#[no_mangle]
unsafe extern "C" fn _start(block: *const StartBlock) -> ! {
    if let Some(block) = unsafe { block.as_ref() } {
        let args = unsafe { Args::from_start(block) }.unwrap();
        match args.get(1) {
            Some(b"inherit") => {
                assert_eq!(unsafe { CStr::from_ptr(block.envp.read()) }.to_bytes(), b"EXEC_MARK=inherited");
                os::exit(72);
            }
            Some(b"replace") => {
                assert_eq!(args.len(), 4);
                assert_eq!(args.get(2), Some(&b""[..]));
                assert_eq!(args.get(3), Some(&b"beyond registers"[..]));
                assert_eq!(unsafe { CStr::from_ptr(block.envp.read()) }.to_bytes(), b"EXEC_MARK=explicit");
                os::exit(73);
            }
            Some(b"large") => {
                const DATA: usize = 0x800000;
                const END: usize = DATA + 448 * 1024;
                for (address, expected) in [(DATA, 0x52), (END - 1, 0x9a), (END, 0), (END + 8191, 0)] {
                    assert_eq!(unsafe { (address as *const u8).read_volatile() }, expected);
                }
                os::exit(75);
            }
            _ => panic!(),
        }
    }
    parent();
    os::exit(0)
}

#[track_caller]
fn check_status(child: i32, status: i32) {
    assert!(child > 0);
    let actual = waitpid(child, 0).unwrap();
    if actual != (child, status << 8) {
        let mut message = *b"wait status 0x0000\n";
        for (index, shift) in [12, 8, 4, 0].into_iter().enumerate() {
            message[14 + index] = b"0123456789abcdef"[((actual.1 >> shift) & 15) as usize];
        }
        let _ = os::write(2, &message);
    }
    assert_eq!(actual, (child, status << 8));
}

#[track_caller]
fn replace(status: i32, execute: impl FnOnce()) {
    let child = fork().unwrap();
    if child == 0 {
        execute();
        os::exit(120);
    }
    check_status(child, status);
}

fn parent() {
    assert_eq!(execve(b"/scripts/check", ARGS, ENV), Err(ENOEXEC));
    assert_eq!(execvp(b"check", Some(b"/denied:/missing"), ARGS, ENV), Err(EACCES));
    assert_eq!(execvp(b"foreign", Some(b"/bin:/scripts"), ARGS, ENV), Err(EINVAL));
    assert_eq!(execvp(b"", None, ARGS, ENV), Err(ENOENT));
    assert_eq!(execvp(b"/scripts/check", None, &[b"x".as_slice(); 128], ENV), Err(E2BIG));
    check_status(posix_spawnp(b"check", Some(b"/scripts"), None, None, ARGS, ENV).unwrap(), 127);

    replace(71, || {
        let _ = execvp(b"check", Some(b"/denied:/missing:/scripts"), ARGS, ENV);
    });
    replace(71, || {
        let _ = execvp(b"/scripts/check", Some(b"/missing"), ARGS, ENV);
    });
    os::chdir(b"/scripts").unwrap();
    replace(74, || {
        let _ = execvp(b"-check", Some(b":/missing"), ARGS, ENV);
    });
    replace(71, || {
        let _ = execve(b"/bin/sh", &[b"sh", b"-c", b"check 'hello world'"], ENV);
    });
    let large_args: &[&[u8]] = &[b"probe", b"large"];
    assert_eq!(execve(b"/bin/oversized", large_args, &[]), Err(ENOMEM));
    let oversized = os::open(b"/bin/oversized", O_EXEC).unwrap();
    assert_eq!(os::fexecve(oversized, large_args, &[]), Err(ENOMEM));
    os::close(oversized).unwrap();
    replace(75, || {
        let _ = execve(b"/bin/large", large_args, &[]);
    });
    replace(75, || {
        let fd = os::open(b"/bin/large", O_EXEC).unwrap();
        let _ = os::fexecve(fd, large_args, &[]);
    });
    unsafe { c_exec() };
    assert_eq!(os::write(1, b"exec family ok\n"), Ok(15));
}

unsafe fn c_exec() {
    let mut inherited = [c"EXEC_MARK=inherited".as_ptr().cast_mut(), c"PATH=/scripts".as_ptr().cast_mut(),
                         ptr::null_mut()];
    let explicit = [c"EXEC_MARK=explicit".as_ptr(), null()];
    let binary = c"/bin/exec-search-probe".as_ptr();
    let argv = [c"probe".as_ptr(), c"inherit".as_ptr(), null()];
    let end = null::<core::ffi::c_char>();
    unsafe { ffi::environ = inherited.as_mut_ptr() };
    replace(72, || unsafe {
        ffi::execv(binary, argv.as_ptr());
    });
    replace(72, || unsafe {
        ffi::execl(binary, argv[0], argv[1], end);
    });
    replace(73, || unsafe {
        ffi::execle(binary, argv[0], c"replace".as_ptr(), c"".as_ptr(),
                    c"beyond registers".as_ptr(), end, explicit.as_ptr());
    });

    let mut script_env = [c"PATH=/scripts".as_ptr().cast_mut(), c"EXEC_MARK=kept".as_ptr().cast_mut(),
                          ptr::null_mut()];
    let script_argv = [c"other name".as_ptr(), c"hello world".as_ptr(), end];
    unsafe { ffi::environ = script_env.as_mut_ptr() };
    replace(71, || unsafe {
        ffi::execvp(c"check".as_ptr(), script_argv.as_ptr());
    });
    replace(71, || unsafe {
        ffi::execlp(c"check".as_ptr(), script_argv[0], script_argv[1], end);
    });
    unsafe {
        assert_eq!(ffi::execvp(c"missing".as_ptr(), script_argv.as_ptr()), -1);
        assert_eq!(*ffi::__dcpu_errno_location(), ENOENT as i32);
        ffi::environ = ptr::null_mut();
    }
}


#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    let mut text = *b"exec probe assertion at line 000\n";
    if let Some(location) = info.location() {
        let line = location.line();
        text[29] = b'0' + (line / 100 % 10) as u8;
        text[30] = b'0' + (line / 10 % 10) as u8;
        text[31] = b'0' + (line % 10) as u8;
    }
    let _ = os::write(2, &text);
    os::exit(121)
}
