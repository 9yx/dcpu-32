#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{ttyname, EBADF, ENOTTY, TTY_NAME_MAX};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    match args.next() {
        None => (),
        Some(b"--") if args.next().is_none() => (),
        _ => {
            diagnostic(b"tty", b"", b"usage: tty");
            return 2;
        }
    }

    let mut line = [0; TTY_NAME_MAX];
    let (output, status) = match ttyname(0, &mut line) {
        Ok(path) => {
            let len = path.to_bytes().len();
            line[len] = b'\n';
            (&line[..=len], 0)
        }
        Err(EBADF | ENOTTY) => (b"not a tty\n".as_slice(), 1),
        Err(_) => {
            diagnostic(b"tty", b"", b"cannot identify standard input");
            return 2;
        }
    };
    if write_all(1, output).is_err() {
        diagnostic(b"tty", b"", b"cannot write standard output");
        return 2;
    }
    status
}
