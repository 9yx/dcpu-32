#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;

use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{EINTR, O_RDONLY, close, open, read};
use lines::BufferedOutput;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"what";
const MARKER: &[u8] = b"@(#)";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut single = false;
    while let Some(option) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if option == b"--" { break; }
        if option[1..].iter().any(|&byte| byte != b's') { return usage(); }
        single = true;
    }
    if args.peek().is_none() { return usage(); }

    let mut output = BufferedOutput::new(1);
    let mut found = false;
    let mut failed = false;
    for path in args {
        if output.append(path).and_then(|()| output.append(b":\n")).is_err() {
            return output_error();
        }
        let fd = match open(path, O_RDONLY) {
            Ok(fd) => fd,
            Err(_) => {
                diagnostic(NAME, path, b"cannot open input");
                failed = true;
                continue;
            }
        };
        let result = scan(fd, single, &mut output);
        let closed = close(fd);
        match result {
            Ok(matches) if closed.is_ok() => found |= matches,
            Ok(_) | Err(ScanError::Read) => {
                diagnostic(NAME, path, b"cannot read input");
                failed = true;
            }
            Err(ScanError::Write) => return output_error(),
        }
    }
    if output.flush().is_err() { return output_error(); }
    i32::from(failed || !found)
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: what [-s] file ...");
    1
}

fn output_error() -> i32 {
    diagnostic(NAME, b"", b"cannot write stdout");
    1
}

enum ScanError { Read, Write }

fn scan(fd: i32, single: bool, output: &mut BufferedOutput) -> Result<bool, ScanError> {
    let mut block = [0; 4096];
    let mut prefix = 0;
    let mut found = false;
    loop {
        let count = match read(fd, &mut block) {
            Ok(0) => {
                if prefix == MARKER.len() {
                    output.append(b"\n").map_err(|_| ScanError::Write)?;
                }
                return Ok(found);
            }
            Ok(count) => count,
            Err(EINTR) => continue,
            Err(_) => return Err(ScanError::Read),
        };
        let mut bytes = &block[..count];
        while let Some((&byte, rest)) = bytes.split_first() {
            if prefix == MARKER.len() {
                let end = bytes.iter().position(|&byte| matches!(byte, b'"' | b'>' | b'\n' | b'\\' | 0));
                let Some(end) = end else {
                    output.append(bytes).map_err(|_| ScanError::Write)?;
                    break;
                };
                output.append(&bytes[..end]).and_then(|()| output.append(b"\n"))
                    .map_err(|_| ScanError::Write)?;
                if single { return Ok(true); }
                prefix = 0;
                bytes = &bytes[end + 1..];
            } else {
                if byte == MARKER[prefix] {
                    prefix += 1;
                    if prefix == MARKER.len() {
                        found = true;
                        output.append(b"\t").map_err(|_| ScanError::Write)?;
                    }
                } else {
                    prefix = usize::from(byte == MARKER[0]);
                }
                bytes = rest;
            }
        }
    }
}
