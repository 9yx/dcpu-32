#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, input, read_byte, write_all}, startup::Startup};
use dcpu32_user::{lseek, read, PIPE_BUF, SEEK_CUR};

const NAME: &[u8] = b"head";

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut limit = None;
    while let Some(option) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if option == b"--" {
            break;
        }
        let [b'-', mode @ (b'c' | b'n'), rest @ ..] = option else {
            diagnostic(NAME, option, b"unknown option");
            return 1;
        };
        let count = if rest.is_empty() { args.next().unwrap_or(b"") } else { rest };
        let Some(count) = decimal_count(count) else {
            diagnostic(NAME, option, b"expected a positive decimal count");
            return 1;
        };
        if limit.is_some_and(|(previous, _)| previous != *mode) {
            diagnostic(NAME, b"", b"-c and -n are mutually exclusive");
            return 1;
        }
        limit = Some((*mode, count));
    }

    let (mode, count) = limit.unwrap_or((b'n', 10));
    let first = args.next().unwrap_or(b"-");
    let multiple = args.peek().is_some();
    let mut printed_header = false;
    let mut status = 0;
    for file in core::iter::once(first).chain(args) {
        let mut output_error = false;
        let mut output = |bytes: &[u8]| write_all(1, bytes).inspect_err(|_| output_error = true);
        let result = input(file, |fd| {
            if multiple {
                if printed_header {
                    output(b"\n")?;
                }
                output(b"==> ")?;
                output(file)?;
                output(b" <==\n")?;
                printed_header = true;
            }
            copy_prefix(fd, mode, count, &mut output)
        });
        if output_error {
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

fn decimal_count(bytes: &[u8]) -> Option<u64> {
    bytes.strip_prefix(b"+").unwrap_or(bytes).iter().try_fold(0u64, |count, &byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        count.checked_mul(10)?.checked_add(u64::from(byte - b'0'))
    }).filter(|&count| count != 0)
}

fn copy_prefix(
    fd: i32,
    mode: u8,
    mut remaining: u64,
    mut output: impl FnMut(&[u8]) -> Result<(), u32>,
) -> Result<(), u32> {
    let mut buffer = [0; PIPE_BUF];
    if mode == b'c' {
        while remaining != 0 {
            let size = remaining.min(buffer.len() as u64) as usize;
            let read = read(fd, &mut buffer[..size])?;
            if read == 0 {
                break;
            }
            remaining -= read as u64;
            output(&buffer[..read])?;
        }
        return Ok(());
    }

    let seekable = lseek(fd, 0, SEEK_CUR).is_ok();
    while remaining != 0 {
        let read = if seekable {
            read(fd, &mut buffer)?
        } else {
            read_through_line(fd, &mut buffer)?
        };
        if read == 0 {
            break;
        }
        let mut end = read;
        for (index, &byte) in buffer[..read].iter().enumerate() {
            if byte == b'\n' {
                remaining -= 1;
                if remaining == 0 {
                    end = index + 1;
                    break;
                }
            }
        }
        if end < read {
            lseek(fd, -((read - end) as i64), SEEK_CUR)?;
        }
        output(&buffer[..end])?;
    }
    Ok(())
}

fn read_through_line(fd: i32, buffer: &mut [u8]) -> Result<usize, u32> {
    let mut used = 0;
    for slot in buffer {
        let Some(byte) = read_byte(fd)? else { break };
        *slot = byte;
        used += 1;
        if byte == b'\n' {
            break;
        }
    }
    Ok(used)
}
