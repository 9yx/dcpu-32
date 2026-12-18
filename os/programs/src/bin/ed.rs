#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/escaped_line.rs"]
mod escaped_line;
#[path = "common/atomic_file.rs"]
mod atomic_file;
#[path = "ed/editor.rs"]
mod editor;
#[path = "ed/shell.rs"]
mod shell;

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};
use dcpu32_programs::{
    io::{diagnostic, read_byte},
    startup::Startup,
};
use dcpu32_user::{
    EINTR, EIO, ENOENT, O_CREAT, O_RDONLY, O_TRUNC, O_WRONLY, close, isatty, lstat, open,
    open_mode, read, tcflush, write,
    ffi::{LC_COLLATE, ctype_codeset, locale_name_from_environment, locale_regex_case,
        named_collation, select_environment_ctype},
    signal::{SIGHUP, SIGQUIT, SigAction, sigaction},
    termios::TCIFLUSH,
};
#[cfg(target_arch = "dcpu32")]
use dcpu32_user::signal::SIGINT;
use editor::{Editor, Io, Result, ShellIo};

dcpu32_programs::entry!(run; allocator);

static HUNG_UP: AtomicBool = AtomicBool::new(false);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[cfg(target_arch = "dcpu32")]
extern "C" fn note_signal(signal: i32) {
    match signal {
        SIGHUP => HUNG_UP.store(true, Ordering::Relaxed),
        SIGINT => INTERRUPTED.store(true, Ordering::Relaxed),
        _ => {}
    }
}

fn hung_up() -> bool {
    HUNG_UP.load(Ordering::Relaxed)
}

fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::Relaxed)
}

fn check_signal() -> Result<()> {
    if hung_up() {
        Err("terminal disconnected")
    } else if interrupted() {
        Err("interrupted")
    } else {
        Ok(())
    }
}

struct GuestIo<'a> {
    environment: Vec<&'a [u8]>,
}

impl Io for GuestIo<'_> {
    fn line(&mut self) -> Result<Option<Vec<u8>>> {
        let mut line = Vec::new();
        loop {
            check_signal()?;
            match read_byte(0) {
                Ok(Some(b'\n')) => return Ok(Some(line)),
                Ok(Some(byte)) => line.push(byte),
                Ok(None) => return Ok((!line.is_empty()).then_some(line)),
                Err(EINTR) => continue,
                Err(_) => return Err("cannot read command"),
            }
        }
    }

    fn output(&mut self, bytes: &[u8]) -> Result<()> {
        write_interruptible(1, bytes).map_err(|_| "cannot write standard output")
    }

    fn load(&mut self, path: &[u8]) -> Result<Option<Vec<u8>>> {
        let fd = match open(path, O_RDONLY) {
            Ok(fd) => fd,
            Err(ENOENT) => return Ok(None),
            Err(_) => return Err("cannot open file"),
        };
        let result = read_contents(fd).map(Some);
        let closed = close(fd).map_err(|_| "cannot close file");
        result.and_then(|data| closed.map(|()| data))
    }

    fn shell(&mut self, command: &[u8], mode: ShellIo<'_>) -> Result<Vec<u8>> {
        shell::run(command, mode, &self.environment)
    }

    fn recover_input(&mut self) -> bool {
        if isatty(0) == Ok(true) {
            let _ = tcflush(0, TCIFLUSH);
            true
        } else {
            false
        }
    }

    fn save(&mut self, path: &[u8], bytes: &[u8]) -> Result<()> {
        let fd = open_mode(path, O_WRONLY | O_CREAT | O_TRUNC, 0o666)
            .map_err(|_| "cannot open output file")?;
        let result = write_interruptible(fd, bytes).map_err(|_| "cannot write file");
        let closed = close(fd).map_err(|_| "cannot close file");
        result.and(closed)
    }
    fn hung_up(&self) -> bool {
        hung_up()
    }

    fn interrupted(&self) -> bool {
        interrupted()
    }

    fn take_interrupt(&mut self) -> bool {
        INTERRUPTED.swap(false, Ordering::Relaxed)
    }

    fn save_recovery(&mut self, filename: &[u8], bytes: &[u8]) -> Result<()> {
        sigaction(SIGHUP, Some(SigAction::IGNORE)).map_err(|_| "cannot prepare recovery")?;
        let original = if filename.is_empty() { None } else { lstat(filename).ok() };
        let publish = |path: &[u8]| {
            if let (Some(original), Ok(target)) = (&original, lstat(path)) {
                if (original.st_dev, original.st_ino) == (target.st_dev, target.st_ino) {
                    return Err("recovery path names the original file");
                }
            }
            atomic_file::publish(path, Some(0o600), bytes, b".ed-hup.XXXXXX")
                .map_err(|_| "cannot save ed.hup")
        };
        if publish(b"./ed.hup").is_ok() {
            return Ok(());
        }
        let home = self.environment.iter()
            .find_map(|value| value.strip_prefix(b"HOME="))
            .filter(|home| !home.is_empty())
            .ok_or("cannot save ed.hup")?;
        let mut path = home.to_vec();
        if !path.ends_with(b"/") {
            path.push(b'/');
        }
        path.extend_from_slice(b"ed.hup");
        publish(path.as_slice())
    }

    fn recovery_error(&mut self, error: &str) {
        diagnostic(b"ed", b"", error.as_bytes());
    }
}

fn read_contents(fd: i32) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        check_signal()?;
        match read(fd, &mut buffer) {
            Ok(0) => return Ok(data),
            Ok(count) => {
                data.try_reserve(count).map_err(|_| "cannot allocate input buffer")?;
                data.extend_from_slice(&buffer[..count]);
            }
            Err(EINTR) => continue,
            Err(_) => return Err("cannot read file"),
        }
    }
}

fn write_interruptible(fd: i32, mut bytes: &[u8]) -> core::result::Result<(), u32> {
    while !bytes.is_empty() {
        if hung_up() || interrupted() {
            return Err(EINTR);
        }
        match write(fd, bytes) {
            Ok(0) => return Err(EIO),
            Ok(count) => bytes = &bytes[count..],
            Err(EINTR) => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut silent = false;
    let mut prompt = None;
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" {
            break;
        }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b's' => silent = true,
                b'p' => {
                    prompt = if rest.is_empty() { args.next() } else { Some(rest) };
                    if prompt.is_none() {
                        return usage();
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    let file = args.next();
    if args.next().is_some() {
        return usage();
    }
    if install_signals().is_err() {
        diagnostic(b"ed", b"", b"cannot configure signals");
        return 1;
    }
    let mut io = GuestIo { environment: start.environment().collect() };
    let _ = unsafe { select_environment_ctype() };
    let collation = locale_name_from_environment(LC_COLLATE, |name| start.environment_value(name))
        .and_then(|name| named_collation(name).ok())
        .and_then(|profile| profile.pattern_record());
    Editor::new(silent, prompt, ctype_codeset(), locale_regex_case(), collation).run(&mut io, file)
}

fn install_signals() -> core::result::Result<(), u32> {
    // Batch editing on the tablet inherits the default INT/HUP actions.
    #[cfg(target_arch = "dcpu32")]
    install_handlers()?;
    sigaction(SIGQUIT, Some(SigAction::IGNORE))?;
    Ok(())
}

#[cfg(target_arch = "dcpu32")]
fn install_handlers() -> core::result::Result<(), u32> {
    let handler = SigAction::handler(note_signal, 0, 0);
    if !sigaction(SIGHUP, None)?.is_ignored() {
        sigaction(SIGHUP, Some(handler))?;
    }
    sigaction(SIGINT, Some(handler))?;
    Ok(())
}

fn usage() -> i32 {
    diagnostic(b"ed", b"", b"usage: ed [-p prompt] [-s] [file]");
    2
}
