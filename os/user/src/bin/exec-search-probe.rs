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
const LIMIT_ARGC: usize = 140;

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
            Some(b"arg-limit") => {
                assert_eq!(args.len(), LIMIT_ARGC);
                let large = args.get(2).unwrap();
                assert!(large.iter().all(|&byte| byte == b'x'));
                for i in 3..LIMIT_ARGC {
                    assert_eq!(args.get(i), Some(&b""[..]));
                }
                let environment = unsafe { CStr::from_ptr(block.envp.read()) };
                assert_eq!(environment, c"BOUNDARY=ok");
                assert!(unsafe { block.envp.add(1).read() }.is_null());
                let bytes = args.get(0).unwrap().len() + b"arg-limit".len() + large.len()
                    + LIMIT_ARGC + environment.to_bytes_with_nul().len() + 4 * (LIMIT_ARGC + 3);
                assert_eq!(bytes, dcpu32_os_abi::ARG_MAX);
                os::exit(76);
            }
            Some(b"forwarded") => {
                assert_eq!(args.len(), LIMIT_ARGC - 3);
                for i in 2..args.len() - 1 {
                    assert_eq!(args.get(i), Some(b"".as_slice()));
                }
                assert_eq!(args.get(args.len() - 1), Some(b"last".as_slice()));
                os::exit(0);
            }
            Some(b"large") => {
                const DATA: usize = 0x800000;
                let size = unsafe { ((DATA + 4) as *const u32).read_volatile() } as usize;
                assert!((512 * 1024 + 1..=1024 * 1024).contains(&size));
                let end = DATA + size;
                for (address, expected) in [(DATA, 0x52), (end - 1, 0x9a), (end, 0), (end + 8191, 0)] {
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
    check_status(posix_spawnp(b"check", Some(b"/scripts"), None, None, ARGS, ENV).unwrap(), 127);

    os::mkfifo(b"/tmp/check", 0o755).unwrap();
    assert_eq!(execve(b"/tmp/check", ARGS, ENV), Err(EACCES));
    replace(71, || {
        let _ = execvp(b"check", Some(b"/tmp:/scripts"), ARGS, ENV);
    });
    os::unlink(b"/tmp/check").unwrap();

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
    replace(77, || {
        let mut args = [b"".as_slice(); LIMIT_ARGC];
        args[..5].copy_from_slice(&[
            b"sh", b"-c",
            br#"test "$#" -eq 136 && test "$0" = entry && test "$1" = first && test "${136}" = last || exit 13
                shift 135 && test "$#" -eq 1 && test "$1" = last && exit 77
                exit 13"#,
            b"entry", b"first",
        ]);
        args[LIMIT_ARGC - 1] = b"last";
        let _ = execve(b"/bin/sh", &args, ENV);
    });
    replace(0, || {
        let mut args = [b"".as_slice(); LIMIT_ARGC];
        args[..5].copy_from_slice(&[
            b"sh", b"-c",
            br#"n=0
                set -- "$@"
                verify() {
                    test "$#" -eq 136 && test "${136}" = last || exit 17
                    set -- local
                    test "$#" -eq 1 && test "$1" = local
                }
                verify "$@" || exit 18
                test "$#" -eq 136 && test "${136}" = last || exit 19
                for item in "$@"; do n=$((n+1)); done
                test "$n" -eq 136 || exit 16
                /bin/exec-search-probe "$@" || exit 14
                command /bin/exec-search-probe "$@" || exit 15
                exec /bin/exec-search-probe "$@""#,
            b"entry", b"forwarded",
        ]);
        args[LIMIT_ARGC - 1] = b"last";
        let _ = execve(b"/bin/sh", &args, ENV);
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
    replace(75, || {
        let _ = execve(b"/bin/sparse", large_args, &[]);
    });
    replace(75, || {
        let fd = os::open(b"/bin/sparse", O_EXEC).unwrap();
        let _ = os::fexecve(fd, large_args, &[]);
    });
    argument_limit();
    unsafe { environment_mutation() };
    unsafe { c_exec() };
    assert_eq!(os::write(1, b"exec family ok\n"), Ok(15));
}

fn argument_limit() {
    let path = b"/bin/exec-search-probe";
    let environment = c"BOUNDARY=ok";
    let envp = [environment.to_bytes()];
    let mut bytes = [b'x'; dcpu32_os_abi::ARG_MAX];
    let mut args = [b"".as_slice(); LIMIT_ARGC];
    args[0] = b"probe";
    args[1] = b"arg-limit";
    let limit = os::config::sysconf(os::config::SC_ARG_MAX).unwrap().unwrap() as usize;
    let overhead = args.iter().map(|arg| arg.len() + 1).sum::<usize>()
        + environment.to_bytes_with_nul().len() + 4 * (args.len() + envp.len() + 2);
    let length = limit - overhead;
    assert!(length > dcpu32_os_abi::IO_BUFFER_MAX);
    args[2] = &bytes[..length + 1];
    assert_eq!(execve(path, &args, &envp), Err(E2BIG));
    args[2] = &bytes[..length];
    assert_eq!(execvp(b"/scripts/check", None, &args, &envp), Err(E2BIG));
    replace(76, || { let _ = execve(path, &args, &envp); });

    bytes[length] = 0;
    let mut argv = [c"".as_ptr(); LIMIT_ARGC + 1];
    argv[0] = c"probe".as_ptr();
    argv[1] = c"arg-limit".as_ptr();
    argv[2] = bytes.as_ptr().cast();
    argv[LIMIT_ARGC] = null();
    let c_envp = [environment.as_ptr(), null()];
    replace(76, || {
        let fd = os::open(path, O_EXEC).unwrap();
        unsafe { ffi::fexecve(fd, argv.as_ptr(), c_envp.as_ptr()); }
    });
}

unsafe fn environment_mutation() {
    let mut name = *b"KEY\0";
    let mut value = *b"original\0";
    assert_eq!(ffi::setenv(name.as_ptr().cast(), value.as_ptr().cast(), 1), 0);
    name[0] = b'J';
    value.as_mut_ptr().write_volatile(b'x');
    assert_eq!(ffi::setenv(c"KEY".as_ptr(), c"ignored".as_ptr(), 0), 0);
    assert_eq!(CStr::from_ptr(ffi::getenv(c"KEY".as_ptr())).to_bytes(), b"original");
    assert!(ffi::getenv(name.as_ptr().cast()).is_null());

    let mut borrowed = *b"MODE=red\0";
    assert_eq!(ffi::putenv(borrowed.as_mut_ptr().cast()), 0);
    let value = borrowed.as_mut_ptr().add(5).cast();
    assert_eq!(ffi::getenv(c"MODE".as_ptr()), value);
    borrowed[0] = b'C';
    borrowed[5] = b'b';
    assert!(ffi::getenv(c"MODE".as_ptr()).is_null());
    assert_eq!(CStr::from_ptr(ffi::getenv(c"CODE".as_ptr())).to_bytes(), b"bed");
    assert_eq!(ffi::putenv(c"CODE".as_ptr().cast_mut()), 0);
    assert!(ffi::getenv(c"CODE".as_ptr()).is_null());
    assert_eq!(borrowed, *b"CODE=bed\0");

    assert_eq!(ffi::setenv(c"OUTER".as_ptr(), c"INNER=retained".as_ptr(), 1), 0);
    let alias = ffi::getenv(c"OUTER".as_ptr());
    assert!(!alias.is_null());
    let mut external = [alias, c"EXTERNAL=base".as_ptr().cast_mut(), ptr::null_mut()];
    ffi::environ = external.as_mut_ptr();
    assert_eq!(ffi::unsetenv(c"EXTERNAL".as_ptr()), 0);
    assert_eq!(ffi::setenv(c"NEXT".as_ptr(), c"value".as_ptr(), 1), 0);
    assert_ne!(core::ptr::addr_of!(ffi::environ).read(), external.as_mut_ptr());
    assert_eq!(ffi::getenv(c"INNER".as_ptr()), alias.add(6));
    assert_eq!(CStr::from_ptr(ffi::getenv(c"INNER".as_ptr())).to_bytes(), b"retained");
    assert_eq!(ffi::unsetenv(c"INNER".as_ptr()), 0);
    assert!(ffi::getenv(c"INNER".as_ptr()).is_null());

    let before = core::ptr::addr_of!(ffi::environ).read();
    assert_eq!(ffi::unsetenv(c"missing".as_ptr()), 0);
    assert_eq!(ffi::setenv(c"bad=name".as_ptr(), c"value".as_ptr(), 1), -1);
    assert_eq!(ffi::__dcpu_errno_location().read(), EINVAL as i32);
    assert_eq!(ffi::unsetenv(c"".as_ptr()), -1);
    assert_eq!(ffi::__dcpu_errno_location().read(), EINVAL as i32);
    assert_eq!(ffi::putenv(c"=value".as_ptr().cast_mut()), -1);
    assert_eq!(ffi::__dcpu_errno_location().read(), EINVAL as i32);
    assert_eq!(core::ptr::addr_of!(ffi::environ).read(), before);
    assert_eq!(CStr::from_ptr(ffi::getenv(c"NEXT".as_ptr())).to_bytes(), b"value");

    assert_eq!(ffi::setenv(c"TAIL".as_ptr(), c"retained".as_ptr(), 1), 0);
    ffi::environ = core::ptr::addr_of!(ffi::environ).read().add(1);
    assert_eq!(ffi::setenv(c"AFTER".as_ptr(), c"added".as_ptr(), 1), 0);
    assert!(ffi::getenv(c"NEXT".as_ptr()).is_null());
    assert_eq!(CStr::from_ptr(ffi::getenv(c"TAIL".as_ptr())).to_bytes(), b"retained");
    assert_eq!(CStr::from_ptr(ffi::getenv(c"AFTER".as_ptr())).to_bytes(), b"added");
}

unsafe fn c_exec() {
    let mut inherited = [c"EXEC_MARK=original".as_ptr().cast_mut(), c"PATH=/missing".as_ptr().cast_mut(),
                         ptr::null_mut()];
    let explicit = [c"EXEC_MARK=explicit".as_ptr(), null()];
    let binary = c"/bin/exec-search-probe".as_ptr();
    let argv = [c"probe".as_ptr(), c"inherit".as_ptr(), null()];
    let end = null::<core::ffi::c_char>();
    unsafe { ffi::environ = inherited.as_mut_ptr() };
    assert_eq!(ffi::setenv(c"EXEC_MARK".as_ptr(), c"inherited".as_ptr(), 1), 0);
    assert_eq!(ffi::setenv(c"PATH".as_ptr(), c"/bin".as_ptr(), 1), 0);

    let mut large = [b'x'; dcpu32_os_abi::EXEC_ARG_MAX + 1];
    large[dcpu32_os_abi::EXEC_ARG_MAX] = 0;
    assert_eq!(ffi::setenv(c"BIG".as_ptr(), large.as_ptr().cast(), 1), 0);
    assert_eq!(ffi::execv(binary, argv.as_ptr()), -1);
    assert_eq!(ffi::__dcpu_errno_location().read(), E2BIG as i32);
    assert_eq!(ffi::unsetenv(c"BIG".as_ptr()), 0);

    let mut child = 0;
    assert_eq!(os::spawn::ffi::posix_spawnp(
        &mut child, c"exec-search-probe".as_ptr(), null(), null(), argv.as_ptr(),
        core::ptr::addr_of!(ffi::environ).read().cast(),
    ), 0);
    check_status(child, 72);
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

    let mut script_env = [c"PATH=/missing".as_ptr().cast_mut(), c"EXEC_MARK=original".as_ptr().cast_mut(),
                          ptr::null_mut()];
    let script_argv = [c"other name".as_ptr(), c"hello world".as_ptr(), end];
    unsafe { ffi::environ = script_env.as_mut_ptr() };
    assert_eq!(ffi::setenv(c"PATH".as_ptr(), c"/scripts".as_ptr(), 1), 0);
    let mut marker = *b"EXEC_MARK=left\0";
    assert_eq!(ffi::putenv(marker.as_mut_ptr().cast()), 0);
    marker[10..14].copy_from_slice(b"kept");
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
