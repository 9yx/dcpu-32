#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{read, PIPE_BUF};

const NAME: &[u8] = b"cat";

dcpu32_programs::entry!(run);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut buffer = [0; PIPE_BUF];
    let mut unbuffered = false;
    while let Some(option) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if option == b"--" {
            break;
        }
        if option[1..].iter().any(|&flag| flag != b'u') {
            diagnostic(NAME, option, b"unknown option");
            return 1;
        }
        unbuffered = true;
    }
    let size = if unbuffered { 1 } else { buffer.len() };
    let first = args.next().unwrap_or(b"-");
    let mut status = 0;
    for file in core::iter::once(first).chain(args) {
        let mut failed_output = false;
        let result = input(file, |fd| {
            loop {
                let count = read(fd, &mut buffer[..size])?;
                if count == 0 {
                    return Ok(());
                }
                if let Err(errno) = write_all(1, &buffer[..count]) {
                    failed_output = true;
                    return Err(errno);
                }
            }
        });
        if failed_output {
            diagnostic(NAME, b"", b"cannot write stdout");
            return 1;
        }
        if result.is_err() {
            diagnostic(NAME, file, b"cannot read input");
            status = 1;
        }
    }
    status
}
