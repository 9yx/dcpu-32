#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{fstat, read, stat::{S_IFIFO, S_IFMT, S_IFREG}};

const NAME: &[u8] = b"cat";

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut buffer = [0; 4096];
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
    let first = args.next().unwrap_or(b"-");
    let output_file = fstat(1).ok()
        .filter(|s| s.st_mode & S_IFMT == S_IFREG)
        .map(|s| (s.st_dev, s.st_ino));
    let mut status = 0;
    for file in core::iter::once(first).chain(args) {
        let mut failed_output = false;
        let result = input(file, |fd| {
            let mut size = buffer.len();
            if output_file.is_some() || unbuffered {
                let source = fstat(fd);
                if let Some(output) = output_file {
                    let source = source?;
                    if source.st_mode & S_IFMT == S_IFREG && (source.st_dev, source.st_ino) == output {
                        diagnostic(NAME, file, b"input is output file");
                        status = 1;
                        return Ok(());
                    }
                }
                // Files and pipes return available bytes. Devices may wait for a read threshold.
                if unbuffered && !source.is_ok_and(|s| matches!(s.st_mode & S_IFMT, S_IFREG | S_IFIFO)) {
                    size = 1;
                }
            }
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
