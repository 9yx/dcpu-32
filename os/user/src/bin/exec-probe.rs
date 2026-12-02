#![no_std]
#![no_main]

use core::{ffi::CStr, ptr::addr_of_mut};
use dcpu32_user::resource::{getrlimit, setrlimit, Rlimit, RLIMIT_CPU, RLIMIT_NOFILE};
use dcpu32_user::signal::{raise, sigaction, signal_bit, sigprocmask, SigAction, SIGUSR1, SIGUSR2, SIG_BLOCK};
use dcpu32_user::{
    chdir, close, dup2, execve, exit, fchmod, fchown, fcntl, fexecve, ffi, fork, fstat, ftruncate, getegid,
    geteuid, getpid, lseek, open, open_mode, pipe, read, setegid, setgid, setgroups, setpgid, setuid, unlink, waitpid,
    write, EACCES, EBADF, ENOENT, ENOEXEC, FD_CLOEXEC, FD_CLOFORK, F_GETFD, F_GETFL, F_SETFD,
    O_ACCMODE, O_CLOEXEC, O_CREAT, O_EXCL, O_EXEC, O_RDONLY, O_WRONLY, SEEK_SET,
};

dcpu32_user::entry!(run);

static mut BEFORE_EXEC: u32 = 0;
extern "C" fn before_exec_signal(_: i32) {}

fn open_unlinked_program() -> i32 {
    const FEXECVE_OP: u32 = 66;
    const EINVAL: u32 = 22;
    let path = b"/tmp/saved-app";
    let source = open(b"/programs/target-program", O_RDONLY).unwrap();
    let destination = open_mode(path, O_CREAT | O_EXCL | O_WRONLY, 0o600).unwrap();
    let mut bytes = [0; 4096];
    loop {
        let count = read(source, &mut bytes).unwrap();
        if count == 0 {
            break;
        }
        assert_eq!(write(destination, &bytes[..count]), Ok(count));
    }
    fchown(destination, 3001, 3002).unwrap();
    fchmod(destination, 0o6111).unwrap();
    close(destination).unwrap();
    close(source).unwrap();

    let fd = open(path, O_EXEC | O_CLOEXEC).unwrap();
    assert_eq!(fcntl(fd, F_GETFL, 0).unwrap() as u32 & O_ACCMODE, O_EXEC);
    assert_eq!(read(fd, &mut [0; 16]), Err(EBADF));
    assert_eq!(write(fd, b"no"), Err(EBADF));
    assert_eq!(ftruncate(fd, 0), Err(EBADF));
    let reply = unsafe { dcpu32_guest::syscall(1, dcpu32_os_abi::SERVER_PID, [FEXECVE_OP, fd as u32, 0, 4]) };
    assert_eq!(reply.words[0], EINVAL);
    fchmod(fd, 0o6600).unwrap();
    assert_eq!(fexecve(fd, &[], &[]), Err(EACCES));
    assert_eq!(fcntl(fd, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    fchmod(fd, 0o6111).unwrap();
    fcntl(fd, F_SETFD, 0).unwrap();
    assert_eq!(lseek(fd, 123, SEEK_SET), Ok(123));
    unlink(path).unwrap();
    assert_eq!(fstat(fd).unwrap().st_nlink, 0);
    fd
}

fn run() -> i32 {
    unsafe { assert_eq!(ffi::setenv(c"EXEC_PROBE".as_ptr(), c"kept".as_ptr(), 1), 0) };
    let regular = open(b"/exec-data", O_RDONLY).unwrap();
    let marked = open(b"/exec-data", O_RDONLY).unwrap();
    assert_eq!(fcntl(marked, F_SETFD, FD_CLOEXEC), Ok(0));
    assert_eq!((regular, marked), (3, 4));
    let mut byte = [0];
    assert_eq!(read(regular, &mut byte), Ok(1));
    assert_eq!(&byte, b"A");
    let executable = open_unlinked_program();
    assert_eq!(executable, 5);
    assert_eq!(fexecve(-1, &[], &[]), Err(EBADF));
    assert_eq!(fexecve(1, &[], &[]), Err(EACCES));

    let (input, output) = pipe().unwrap();
    let limit = Rlimit { rlim_cur: 16, rlim_max: 24 };
    setrlimit(RLIMIT_NOFILE, limit).unwrap();
    let cpu = Rlimit { rlim_cur: 20, rlim_max: 30 };
    setrlimit(RLIMIT_CPU, cpu).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(getrlimit(RLIMIT_NOFILE), Ok(limit));
        assert_eq!(getrlimit(RLIMIT_CPU), Ok(cpu));
        setrlimit(RLIMIT_NOFILE, Rlimit { rlim_cur: 8, ..limit }).unwrap();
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
        setuid(1001).unwrap();
        assert_eq!(execve(b"/owner-exec", &[], &[]), Err(EACCES));
        assert_eq!(execve(b"/malformed", &[], &[]), Err(ENOEXEC));
        let malformed = open(b"/malformed", O_RDONLY).unwrap();
        assert_eq!(fexecve(malformed, &[], &[]), Err(ENOEXEC));
        close(malformed).unwrap();
        assert_eq!(open(b"/exec-only", O_RDONLY), Err(EACCES));
        let execute_only = open(b"/exec-only", O_EXEC).unwrap();
        close(execute_only).unwrap();
        assert_eq!((geteuid(), getegid()), (Ok(1001), Ok(43)));
        // Failed exec and later ID changes do not change the cold-boot snapshot.
        let value = unsafe { ffi::secure_getenv(c"EXEC_PROBE".as_ptr()) };
        assert!(!value.is_null());
        assert_eq!(unsafe { CStr::from_ptr(value) }.to_bytes(), b"kept");
        assert_eq!(unsafe { marker.read_volatile() }, 29);
        assert_eq!(read(marked, &mut byte), Ok(1));
        assert_eq!(&byte, b"A");
        sigaction(SIGUSR1, Some(SigAction::handler(before_exec_signal, 0, 0))).unwrap();
        sigaction(SIGUSR2, Some(SigAction::IGNORE)).unwrap();
        sigprocmask(SIG_BLOCK, signal_bit(SIGUSR1)).unwrap();
        raise(SIGUSR1).unwrap();
        assert_eq!(dcpu32_user::time::alarm(60), 0);

        let pid = getpid().unwrap();
        let mut pid_env = *b"PID=00000000";
        for (index, digit) in pid_env[4..].iter_mut().enumerate() {
            *digit = b"0123456789abcdef"[(pid >> (4 * (7 - index))) as usize & 15];
        }
        unsafe { ffi::__dcpu_errno_location().write(EBADF as i32) };
        let _ = execve(
            b"./target-program",
            &[b"program name", b"", b"first"],
            &[b"STAGE=one", b"BYTE=\xff", &pid_env],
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
    assert_eq!(setpgid(child, 0), Err(EACCES));
    assert_eq!(waitpid(child, 0), Ok((child, 37 << 8)));
    assert_eq!(getrlimit(RLIMIT_NOFILE), Ok(limit));
    close(executable).unwrap();
    assert_eq!(read(regular, &mut byte), Ok(1));
    assert_eq!(&byte, b"D");
    assert_eq!(read(marked, &mut byte), Ok(1));
    assert_eq!(&byte, b"B");
    let output = b"exec preserved PID and file state\n";
    i32::from(write(1, output) != Ok(output.len()))
}
