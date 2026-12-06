#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{fchmod, fstat, isatty};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const MESSAGE_WRITE: u32 = 0o022;

fn run(start: &Startup<'_>) -> i32 {
    let mut operands = start.operands().peekable();
    operands.next_if_eq(&b"--".as_slice());
    let enabled = match (operands.next(), operands.next()) {
        (None, None) => None,
        (Some(b"y"), None) => Some(true),
        (Some(b"n"), None) => Some(false),
        _ => return error(b"usage: mesg [y|n]"),
    };
    let Some(fd) = (0..=2).find(|&fd| isatty(fd) == Ok(true)) else {
        return error(b"standard descriptors have no terminal");
    };
    let Ok(stat) = fstat(fd) else {
        return error(b"cannot read terminal mode");
    };
    if let Some(enabled) = enabled {
        let mode = if enabled { stat.st_mode | MESSAGE_WRITE } else { stat.st_mode & !MESSAGE_WRITE };
        if fchmod(fd, mode).is_err() {
            return error(b"cannot change terminal mode");
        }
        return i32::from(!enabled);
    }

    let enabled = stat.st_mode & MESSAGE_WRITE != 0;
    if write_all(1, if enabled { b"is y\n" } else { b"is n\n" }).is_err() {
        return error(b"cannot write standard output");
    }
    i32::from(!enabled)
}

fn error(message: &[u8]) -> i32 {
    diagnostic(b"mesg", b"", message);
    2
}
