#![no_std]
#![no_main]

extern crate alloc;

#[path = "cut/selection.rs"]
mod selection;

use alloc::vec::Vec;
use core::ops::Range;
use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{ENOMEM, read};
use selection::Mode;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"cut";
const BLOCK: usize = 4096;

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut list = None;
    let mut delimiter = None;
    let mut suppress = false;
    let mut no_split = false;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if arg == b"--" {
            break;
        }
        let mut options = &arg[1..];
        while let Some((&option, rest)) = options.split_first() {
            options = rest;
            match option {
                b'n' => no_split = true,
                b's' => suppress = true,
                b'b' | b'c' | b'f' | b'd' => {
                    let value = if rest.is_empty() { args.next().unwrap_or(b"") } else { rest };
                    if option == b'd' {
                        let [byte] = value else { return usage() };
                        delimiter = Some(*byte);
                    } else if list.replace((option, value)).is_some() {
                        return usage();
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }

    let Some((kind, list)) = list else { return usage() };
    let mode = match kind {
        b'f' if !no_split => Mode::Fields {
            delimiter: delimiter.unwrap_or(b'\t'),
            suppress_undelimited: suppress,
        },
        b'b' | b'c' if !(suppress || delimiter.is_some() || no_split && kind == b'c') => Mode::Bytes,
        _ => return usage(),
    };
    let Some(ranges) = selection::ranges(list) else {
        diagnostic(NAME, list, b"cannot use selection list");
        return 1;
    };

    let first = args.next().unwrap_or(b"-");
    let mut status = 0;
    let mut output = Output { bytes: [0; BLOCK], used: 0 };
    for file in core::iter::once(first).chain(args) {
        let mut output_error = false;
        let result = input(file, |fd| {
            filter(fd, &mode, &ranges, |bytes| {
                output.append(bytes).inspect_err(|_| output_error = true)
            })
        });
        if output_error || output.flush().is_err() {
            diagnostic(NAME, b"", b"cannot write stdout");
            return 1;
        }
        if let Err(errno) = result {
            let message = if errno == ENOMEM { b"cannot store input line".as_slice() }
                else { b"cannot read input" };
            diagnostic(NAME, file, message);
            status = 1;
        }
    }
    status
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: cut {-b list [-n] | -c list | -f list [-d delim] [-s]} [file ...]");
    1
}

fn filter(
    fd: i32,
    mode: &Mode,
    ranges: &[Range<u64>],
    mut emit: impl FnMut(&[u8]) -> Result<(), u32>,
) -> Result<(), u32> {
    let mut block = [0; BLOCK];
    let mut pending = Vec::new();
    loop {
        let count = read(fd, &mut block)?;
        if count == 0 {
            break;
        }
        for chunk in block[..count].split_inclusive(|&byte| byte == b'\n') {
            let complete = chunk.strip_suffix(b"\n");
            if pending.is_empty() {
                if let Some(line) = complete {
                    selection::line(line, mode, ranges, &mut emit)?;
                    continue;
                }
            }
            let bytes = complete.unwrap_or(chunk);
            pending.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
            pending.extend_from_slice(bytes);
            if complete.is_some() {
                selection::line(&pending, mode, ranges, &mut emit)?;
                pending.clear();
            }
        }
    }
    if !pending.is_empty() {
        selection::line(&pending, mode, ranges, &mut emit)?;
    }
    Ok(())
}

struct Output {
    bytes: [u8; BLOCK],
    used: usize,
}

impl Output {
    fn append(&mut self, mut bytes: &[u8]) -> Result<(), u32> {
        while !bytes.is_empty() {
            let count = bytes.len().min(self.bytes.len() - self.used);
            self.bytes[self.used..self.used + count].copy_from_slice(&bytes[..count]);
            self.used += count;
            bytes = &bytes[count..];
            if self.used == self.bytes.len() {
                self.flush()?;
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), u32> {
        write_all(1, &self.bytes[..self.used])?;
        self.used = 0;
        Ok(())
    }
}
