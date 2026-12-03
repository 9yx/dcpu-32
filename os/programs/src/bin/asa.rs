#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;

use dcpu32_programs::{io::{diagnostic, input}, startup::Startup};
use dcpu32_user::{EINTR, read};
use lines::BufferedOutput;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"asa";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    if args.next_if(|arg| *arg == b"--").is_none()
        && args.peek().is_some_and(|arg| arg.len() > 1 && arg[0] == b'-')
    {
        diagnostic(NAME, b"", b"usage: asa [file ...]");
        return 2;
    }
    let first = args.next().unwrap_or(b"-");
    let mut output = BufferedOutput::new(1);
    let mut pending_linefeed = false;
    let mut status = 0;
    for path in core::iter::once(first).chain(args) {
        let result = input(path, |fd| convert(fd, &mut output, &mut pending_linefeed));
        if result.is_err() {
            diagnostic(NAME, path, b"cannot convert input");
            status = 1;
        }
    }
    if pending_linefeed && output.append(b"\n").is_err() || output.flush().is_err() {
        diagnostic(NAME, b"", b"cannot write stdout");
        return 1;
    }
    status
}

fn convert(fd: i32, output: &mut BufferedOutput, pending: &mut bool) -> Result<(), u32> {
    let mut block = [0; 4096];
    let mut start = true;
    loop {
        let count = match read(fd, &mut block) {
            Ok(0) => return Ok(()),
            Ok(count) => count,
            Err(EINTR) => continue,
            Err(error) => return Err(error),
        };
        let mut bytes = &block[..count];
        while let Some((&first, rest)) = bytes.split_first() {
            if start {
                if *pending {
                    // Delay the previous LF until we know whether this record overprints it.
                    output.append(if first == b'+' { b"\r" } else { b"\n" })?;
                    *pending = false;
                }
                match first {
                    b'0' => output.append(b"\n")?,
                    b'1' => output.append(b"\x0c")?,
                    b'\n' => {
                        *pending = true;
                        bytes = rest;
                        continue;
                    }
                    _ => {}
                }
                bytes = rest;
                start = false;
            }
            if let Some(end) = bytes.iter().position(|&byte| byte == b'\n') {
                output.append(&bytes[..end])?;
                *pending = true;
                bytes = &bytes[end + 1..];
                start = true;
            } else {
                output.append(bytes)?;
                break;
            }
        }
    }
}
