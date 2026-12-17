#![no_std]
#![no_main]
use dcpu32_programs::{io::write_all, startup::Startup};
use dcpu32_user as os;
dcpu32_programs::entry!(run; allocator);

static mut MARK: u32 = 41;
fn run(_: &Startup<'_>) -> i32 {
    match exercise() {
        Ok(()) => {
            let _ = write_all(1, b"fork exec waitpid OK\n");
            0
        }
        Err(e) => e as i32,
    }
}
fn exercise() -> Result<(), u32> {
    let me = os::getpid()?;
    let fd = os::open_mode(
        b"/tmp/process",
        os::O_RDWR | os::O_CREAT | os::O_EXCL,
        0o600,
    )?;
    os::unlink(b"/tmp/process")?;
    write_all(fd, b"ab")?;
    os::lseek(fd, 0, 0)?;
    let mut byte = [0];
    let child = os::fork()?;
    if child == 0 {
        unsafe {
            core::ptr::write_volatile(&raw mut MARK, 42);
        }
        let ok = os::getpid() != Ok(me)
            && os::read(fd, &mut byte) == Ok(1)
            && byte == *b"a"
            && os::close(fd).is_ok();
        os::exit(if ok { 37 } else { 1 });
    }
    let status = match os::waitpid(child, os::WNOHANG)? {
        (0, 0) => os::waitpid(child, 0)?,
        done => done,
    };
    if status != (child, 37 << 8)
        || os::waitpid(child, 0) != Err(os::ECHILD)
        || unsafe { core::ptr::read_volatile(&raw const MARK) } != 41
        || byte != [0]
        || os::read(fd, &mut byte)? != 1
        || byte != *b"b"
    {
        return Err(90);
    }
    let crashed = os::fork()?;
    if crashed == 0 {
        unsafe {
            core::arch::asm!("brk #0", options(noreturn));
        }
    }
    if os::waitpid(crashed, 0)? != (crashed, os::signal::SIGILL) {
        return Err(93);
    }
    let (reader, writer) = os::pipe()?;
    let child = os::fork()?;
    if child == 0 {
        let ok = os::close(reader).is_ok() && write_all(writer, b"p").is_ok();
        os::exit(if ok { 0 } else { 1 });
    }
    os::close(writer)?;
    if os::read(reader, &mut byte)? != 1
        || byte != *b"p"
        || os::read(reader, &mut byte)? != 0
        || os::waitpid(child, 0)? != (child, 0)
    {
        return Err(92);
    }
    os::close(reader)?;
    let probe = if os::lstat(b"/tmp/execprobe").is_ok() {
        b"/tmp/execprobe".as_slice()
    } else {
        b"/data/bin/execprobe"
    };
    let child = os::fork()?;
    if child == 0 {
        if os::execve(b"/tmp/no-such-command", &[b"x"], &[]) != Err(os::ENOENT) {
            os::exit(81);
        }
        if os::dup2(fd, 9).is_err()
            || os::dup2(fd, 10).is_err()
            || os::fcntl(9, os::F_SETFD, os::FD_CLOEXEC).is_err()
        {
            os::exit(82);
        }
        let Err(errno) = os::execve(probe, &[b"alias", b"a b", b""], &[b"K=v"]);
        os::exit(errno as i32);
    }
    if os::waitpid(-1, 0)? != (child, 73 << 8) {
        return Err(91);
    }
    os::close(fd)
}
