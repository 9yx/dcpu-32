#![no_std]
#![no_main]

use dcpu32_programs::{file_mode::{octal_mode, symbolic_mode}, io::diagnostic, startup::Startup};
use dcpu32_user::{mkfifo, umask, EEXIST, ENOENT, ENOTDIR};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut explicit = None;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if arg == b"--" {
            break;
        }
        let Some(mode) = arg.strip_prefix(b"-m") else { return usage() };
        explicit = if mode.is_empty() { args.next() } else { Some(mode) };
        if explicit.is_none() {
            return usage();
        }
    }
    if args.peek().is_none() {
        return usage();
    }
    let mode = if let Some(input) = explicit {
        let Ok(mask) = umask(0) else {
            diagnostic(b"mkfifo", b"", b"cannot read umask");
            return 1;
        };
        let Some(mode) = octal_mode(input).or_else(|| symbolic_mode(input, 0o666, mask, false)) else {
            diagnostic(b"mkfifo", input, b"invalid mode");
            return 2;
        };
        mode
    } else {
        0o666
    };
    let mut status = 0;
    for path in args {
        if let Err(error) = mkfifo(path, mode) {
            let message: &[u8] = match error {
                EEXIST => b"already exists",
                ENOENT => b"parent directory does not exist",
                ENOTDIR => b"path component is not a directory",
                _ => b"cannot create FIFO",
            };
            diagnostic(b"mkfifo", path, message);
            status = 1;
        }
    }
    status
}

fn usage() -> i32 {
    diagnostic(b"mkfifo", b"", b"usage: mkfifo [-m mode] file...");
    2
}
