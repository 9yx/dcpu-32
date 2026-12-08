#![no_std]
#![no_main]

use dcpu32_guest::{Args, StartBlock};
use dcpu32_user::{
    aio::{self, Operation},
    config::{fpathconf, pathconf, sysconf, PC_SYNC_IO, SC_FSYNC, SC_SYNCHRONIZED_IO},
    stat::Timespec,
};
use dcpu32_user::{
    close, dup, exit, fcntl, fdatasync, fork, fsync, lseek, open, open_mode, pipe, pwrite,
    posix_close, pread, preadv, read, readv, unlink, waitpid, write, writev, EBADF, F_GETFL, F_SETFL, O_APPEND,
    O_CREAT, O_DSYNC, O_RDONLY, O_RDWR, O_RSYNC, O_SYNC, O_TRUNC, POSIX_CLOSE_RESTART, SEEK_CUR, SEEK_SET,
};

const EINVAL: u32 = 22;

#[unsafe(no_mangle)]
unsafe extern "C" fn _start(block: *const StartBlock) -> ! {
    let args = unsafe { block.as_ref().and_then(|block| Args::from_start(block)) };
    if let Some(mode) = args.as_ref().and_then(|args| args.get(1)) {
        persistent(mode);
    }
    exit(run())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::Write;
    struct Diagnostic;
    impl Write for Diagnostic {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            write(2, text.as_bytes()).map(|_| ()).map_err(|_| core::fmt::Error)
        }
    }
    let _ = writeln!(Diagnostic, "{info}");
    exit(127)
}

fn run() -> i32 {
    assert_eq!(sysconf(SC_FSYNC), Ok(Some(202405)));
    assert_eq!(dcpu32_user::ffi::sysconf(SC_FSYNC), 202405);
    assert_eq!(sysconf(SC_SYNCHRONIZED_IO), Ok(Some(202405)));
    assert_eq!(dcpu32_user::ffi::sysconf(SC_SYNCHRONIZED_IO), 202405);
    let path = b"/tmp/sync-test";
    for flags in [O_SYNC, O_DSYNC, O_SYNC | O_DSYNC] {
        let fd = open_mode(path, O_CREAT | O_RDWR | O_TRUNC | flags, 0o600).unwrap();
        let alias = dup(fd).unwrap();
        assert_eq!(fcntl(alias, F_GETFL, 0), Ok((O_RDWR | flags) as i32));
        let changed = flags ^ (O_DSYNC | O_SYNC);
        fcntl(alias, F_SETFL, O_RDONLY | O_APPEND | changed).unwrap();
        assert_eq!(fcntl(fd, F_GETFL, 0), Ok((O_RDWR | O_APPEND | changed) as i32));

        let child = fork().unwrap();
        if child == 0 {
            assert_eq!(fcntl(fd, F_GETFL, 0), Ok((O_RDWR | O_APPEND | changed) as i32));
            assert_eq!(write(fd, b"child"), Ok(5));
            exit(0);
        }
        assert_eq!(waitpid(child, 0), Ok((child, 0)));
        assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(5));
        assert_eq!(write(alias, &[b'b'; 512]), Ok(512));
        assert_eq!(pwrite(fd, b"a", 0), Ok(1));
        assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(517));
        assert_eq!(writev(fd, &[&[b'c'; 4090], &[b'd'; 250]]), Ok(4340));
        assert_eq!(fsync(alias), Ok(()));
        assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(4857));

        let reader = open(path, O_RDONLY).unwrap();
        assert_eq!(fdatasync(reader), Ok(()));
        for fd in [reader, alias, fd] {
            close(fd).unwrap();
        }
        unlink(path).unwrap();
    }
    let fd = open_mode(path, O_CREAT | O_RDWR, 0o600).unwrap();
    assert_eq!(pathconf(path, PC_SYNC_IO), Ok(Some(1)));
    assert_eq!(fpathconf(fd, PC_SYNC_IO), Ok(Some(1)));
    assert_eq!(write(fd, b"abcdef"), Ok(6));
    for level in [0, O_DSYNC, O_SYNC] {
        let flags = O_RSYNC | level;
        let reader = open(path, O_RDONLY).unwrap();
        fcntl(reader, F_SETFL, flags).unwrap();
        assert_eq!(fcntl(reader, F_GETFL, 0), Ok(flags as i32));
        let mut first = [0; 2];
        let mut second = [0; 2];
        assert_eq!(read(reader, &mut first), Ok(2));
        assert_eq!(&first, b"ab");
        assert_eq!(pread(reader, &mut first, 4), Ok(2));
        assert_eq!(&first, b"ef");
        assert_eq!(preadv(reader, &mut [&mut first, &mut second], 0), Ok(4));
        assert_eq!((&first, &second), (b"ab", b"cd"));
        assert_eq!(lseek(reader, 0, SEEK_CUR), Ok(2));
        assert_eq!(readv(reader, &mut [&mut first, &mut second]), Ok(4));
        assert_eq!((&first, &second), (b"cd", b"ef"));
        fcntl(reader, F_SETFL, 0).unwrap();
        assert_eq!(fcntl(reader, F_GETFL, 0), Ok(0));
        assert_eq!(lseek(reader, 0, SEEK_SET), Ok(0));
        close(reader).unwrap();
    }
    let alias = dup(fd).unwrap();
    assert_eq!(posix_close(fd, 1), Err(EINVAL));
    assert_eq!(fcntl(fd, F_GETFL, 0), Err(EBADF));
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(6));
    assert_eq!(posix_close(alias, POSIX_CLOSE_RESTART), Ok(()));
    assert_eq!(posix_close(alias, 0), Err(EBADF));
    unlink(path).unwrap();
    assert_eq!(pathconf(path, PC_SYNC_IO), Err(dcpu32_user::ENOENT));
    assert_eq!(pathconf(b"/tmp", PC_SYNC_IO), Ok(None));
    assert_eq!(open(b"/tmp", O_RDONLY | O_RSYNC), Err(EINVAL));
    let directory = open(b"/tmp", O_RDONLY).unwrap();
    assert_eq!(fcntl(directory, F_SETFL, O_RSYNC), Err(EINVAL));
    assert_eq!(fcntl(directory, F_GETFL, 0), Ok(0));
    assert_eq!(fsync(directory), Ok(()));
    assert_eq!(fdatasync(directory), Ok(()));
    for (key, data_only) in [(1, false), (2, true)] {
        assert_eq!(unsafe { aio::submit(key, directory, Operation::Sync { data_only }) }, Ok(()));
    }
    close(directory).unwrap();
    for key in [1, 2] {
        aio::wait(&[key], Some(Timespec::new(1, 0))).unwrap();
        assert_eq!(aio::take(key), Ok(Ok(0)));
    }
    let sync = Operation::Sync { data_only: false };
    assert_eq!(unsafe { aio::submit(1, directory, sync) }, Err(EBADF));
    let (input, output) = pipe().unwrap();
    assert_eq!(fpathconf(input, PC_SYNC_IO), Ok(None));
    assert_eq!(fpathconf(-1, PC_SYNC_IO), Err(EBADF));
    assert_eq!(fsync(-1), Err(EBADF));
    assert_eq!(fsync(input), Err(EINVAL));
    assert_eq!(fdatasync(output), Err(EINVAL));
    assert_eq!(unsafe { aio::submit(1, input, sync) }, Err(EINVAL));
    assert_eq!(dcpu32_user::ffi::posix_close(output, 0), 0);
    assert_eq!(read(input, &mut [0]), Ok(0));
    close(input).unwrap();
    assert_eq!(dcpu32_user::sync(), Ok(()));
    dcpu32_user::ffi::sync();
    assert_eq!(write(1, b"sync ok\n"), Ok(8));
    0
}

fn persistent(mode: &[u8]) -> ! {
    let flags = match mode {
        b"full" => O_SYNC | O_DSYNC,
        b"data" => O_DSYNC,
        b"plain" | b"fsync" | b"fdatasync" => 0,
        _ => exit(2),
    };
    let fd = open_mode(b"/sync-check", O_CREAT | O_RDWR | flags, 0o600).unwrap();
    let prefix = b"DCPU synchronous write payload\n";
    if mode == b"full" {
        let middle = [b'.'; 4300];
        assert_eq!(writev(fd, &[prefix, &middle, b"end\n"]), Ok(prefix.len() + middle.len() + 4));
    } else if mode == b"data" {
        assert_eq!(pwrite(fd, prefix, 9), Ok(prefix.len()));
    } else {
        assert_eq!(write(fd, prefix), Ok(prefix.len()));
        if mode == b"fsync" {
            fsync(fd).unwrap();
        } else if mode == b"fdatasync" {
            fdatasync(fd).unwrap();
        }
    }
    assert_eq!(write(1, b"write returned\n"), Ok(15));
    // Hold the descriptor open while the host inspects its disk image.
    loop {
        let _ = dcpu32_user::signal::pause();
    }
}
