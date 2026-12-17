#![no_std]
#![no_main]

use core::sync::atomic::{AtomicBool, Ordering};
use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{
    close, fcntl, open_mode, read, select::FD_SETSIZE,

    F_DUPFD, O_APPEND, O_CREAT, O_TRUNC, O_WRONLY, PIPE_BUF,
};

#[cfg(target_arch = "dcpu32")]
use dcpu32_user::signal::{raise, sigaction, SigAction, SigInfo, UContext, SIGINT, SIGPIPE, SI_KERNEL};
const NAME: &[u8] = b"tee";
static WRITING_OPERAND: AtomicBool = AtomicBool::new(false);

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let (mut append, mut ignore_interrupt) = (false, false);
    while let Some(option) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if option == b"--" {
            break;
        }
        for &flag in &option[1..] {
            match flag {
                b'a' => append = true,
                b'i' => ignore_interrupt = true,
                _ => {
                    diagnostic(NAME, option, b"unknown option");
                    return 1;
                }
            }
        }
    }
    #[cfg(target_arch = "dcpu32")]
    if ignore_interrupt && sigaction(SIGINT, Some(SigAction::IGNORE)).is_err() {
        diagnostic(NAME, b"", b"cannot ignore SIGINT");
        return 1;
    }

    let flags = O_WRONLY | O_CREAT | if append { O_APPEND } else { O_TRUNC };
    let mut files = [None; FD_SETSIZE];
    let mut status = 0;
    for path in args {
        match open_output(path, flags) {
            Ok(fd) => files[fd as usize] = Some(path),
            Err(_) => {
                diagnostic(NAME, path, b"cannot open output");
                status = 1;
            }
        }
    }
    #[cfg(target_arch = "dcpu32")]
    if files.iter().any(Option::is_some) && catch_operand_sigpipe().is_err() {
        diagnostic(NAME, b"", b"cannot handle SIGPIPE");
        return 1;
    }

    let mut stdout = true;
    let mut buffer = [0; PIPE_BUF];
    loop {
        let count = match read(0, &mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(_) => {
                diagnostic(NAME, b"", b"cannot read stdin");
                status = 1;
                break;
            }
        };
        let bytes = &buffer[..count];
        if stdout && write_all(1, bytes).is_err() {
            diagnostic(NAME, b"", b"cannot write stdout");
            stdout = false;
            status = 1;
        }
        for (fd, slot) in files.iter_mut().enumerate() {
            let Some(path) = *slot else { continue };
            WRITING_OPERAND.store(true, Ordering::Relaxed);
            if write_all(fd as i32, bytes).is_err() {
                diagnostic(NAME, path, b"cannot write output");
                let _ = close(fd as i32);
                *slot = None;
                status = 1;
            }
            WRITING_OPERAND.store(false, Ordering::Relaxed);
        }
        if !stdout && files.iter().all(Option::is_none) {
            break;
        }
    }
    for (fd, path) in files.into_iter().enumerate() {
        if let Some(path) = path {
            if close(fd as i32).is_err() {
                diagnostic(NAME, path, b"cannot close output");
                status = 1;
            }
        }
    }
    status
}

#[cfg(target_arch = "dcpu32")]
fn catch_operand_sigpipe() -> Result<(), u32> {
    if sigaction(SIGPIPE, None)?.is_default() {
        sigaction(SIGPIPE, Some(SigAction::with_info(broken_pipe, 0, 0)))?;
    }
    Ok(())
}

#[cfg(target_arch = "dcpu32")]
unsafe extern "C" fn broken_pipe(signal: i32, info: *mut SigInfo, _: *mut UContext) {
    // The signal trampoline provides a valid SigInfo for SA_SIGINFO handlers.
    if WRITING_OPERAND.load(Ordering::Relaxed) && unsafe { (*info).si_code } == SI_KERNEL {
        return;
    }
    // Preserve the default action for stdout and for signals sent by another process.
    let _ = sigaction(signal, Some(SigAction::DEFAULT));
    let _ = raise(signal);
}

fn open_output(path: &[u8], flags: u32) -> Result<i32, u32> {
    let fd = open_mode(path, flags, 0o666)?;
    if fd >= 3 {
        return Ok(fd);
    }
    // Keep an inherited closed standard stream closed.
    let duplicate = fcntl(fd, F_DUPFD, 3);
    let _ = close(fd);
    duplicate
}
