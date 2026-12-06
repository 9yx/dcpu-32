#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;
#[path = "common/display.rs"]
#[allow(dead_code)]
mod display;
#[path = "strings/scan.rs"]
mod scan;

use dcpu32_programs::{
    io::{diagnostic, input},
    split::decimal,
    startup::Startup,
};
use dcpu32_user::{ffi::iswprint, read, ENOMEM, EOVERFLOW};
use lines::BufferedOutput;
use scan::{Error, Scanner};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"strings";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut minimum = 4;
    let mut base = None;
    while let Some(option) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if option == b"--" {
            break;
        }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            if flag == b'a' {
                continue;
            }
            if !matches!(flag, b'n' | b't') {
                diagnostic(NAME, option, b"unknown option");
                return 1;
            }
            let value = if rest.is_empty() { args.next().unwrap_or(b"") } else { rest };
            if flag == b'n' {
                let Some(count) = decimal(value) else {
                    diagnostic(NAME, option, b"expected a positive decimal count");
                    return 1;
                };
                minimum = count.get();
            } else {
                base = Some(match value {
                    b"d" => 10,
                    b"o" => 8,
                    b"x" => 16,
                    _ => {
                        diagnostic(NAME, option, b"expected offset format d, o, or x");
                        return 1;
                    }
                });
            }
            break;
        }
    }

    let mut status = 0;
    let decode = display::decode_from_environment(
        |value, width| (width, iswprint(value) != 0),
        (1, false),
    );
    let mut output = BufferedOutput::new(1);
    let first = args.next().unwrap_or(b"-");
    for path in core::iter::once(first).chain(args) {
        let mut output_error = false;
        let result = input(path, |fd| {
            scan(fd, minimum, &decode, |offset, bytes| {
                let result = (|| {
                    if let (Some(base), Some(offset)) = (base, offset) {
                        output.append(format_offset(offset, base, &mut [0; 22]))?;
                        output.append(b" ")?;
                    }
                    output.append(bytes)
                })();
                output_error |= result.is_err();
                result
            })
        });
        if output_error {
            diagnostic(NAME, b"", b"cannot write stdout");
            return 1;
        }
        if let Err(errno) = result {
            let message = match errno {
                ENOMEM => b"out of memory".as_slice(),
                EOVERFLOW => b"input offset overflow".as_slice(),
                _ => b"cannot read input".as_slice(),
            };
            diagnostic(NAME, path, message);
            status = 1;
        }
    }
    if output.flush().is_err() {
        diagnostic(NAME, b"", b"cannot write stdout");
        return 1;
    }
    status
}

fn scan(
    fd: i32,
    minimum: u64,
    decode: &impl Fn(&[u8]) -> Option<(usize, bool)>,
    mut emit: impl FnMut(Option<u64>, &[u8]) -> Result<(), u32>,
) -> Result<(), u32> {
    let mut scanner = Scanner::new(minimum);
    const BLOCK: usize = 4096;
    let mut buffer = [0; BLOCK + 3];
    let mut pending = 0;
    loop {
        match read(fd, &mut buffer[pending..pending + BLOCK]) {
            Ok(0) => return scanner.finish(&mut emit).map_err(errno),
            Ok(count) => {
                let end = pending + count;
                let consumed = scanner.push(&buffer[..end], decode, &mut emit).map_err(errno)?;
                buffer.copy_within(consumed..end, 0);
                pending = end - consumed;
            }
            Err(error) => {
                scanner.finish(&mut emit).map_err(errno)?;
                return Err(error);
            }
        }
    }
}

fn errno(error: Error<u32>) -> u32 {
    match error {
        Error::Memory => ENOMEM,
        Error::Offset => EOVERFLOW,
        Error::Output(errno) => errno,
    }
}

fn format_offset(mut value: u64, base: u64, buffer: &mut [u8; 22]) -> &[u8] {
    let mut start = buffer.len();
    loop {
        start -= 1;
        buffer[start] = b"0123456789abcdef"[(value % base) as usize];
        value /= base;
        if value == 0 {
            return &buffer[start..];
        }
    }
}
