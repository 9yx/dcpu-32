#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;
#[path = "common/uu.rs"]
#[allow(dead_code)]
mod uu;
#[path = "common/regular_output.rs"]
mod output;

use dcpu32_programs::{
    file_mode::{PERMISSIONS, octal_mode, symbolic_mode},
    io::{diagnostic, input, write_all},
    startup::Startup,
};
use dcpu32_user::{
    EEXIST, EINVAL, O_CLOEXEC, O_CREAT, O_EXCL, O_NONBLOCK, O_WRONLY,
    allocator::Buffer, close, fchmod, fstat, open_mode,
};
use lines::LineReader;
use uu::{Base64Decoder, Format, decode_historical};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"uudecode";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut path = None;
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        let Some(value) = option.strip_prefix(b"-o") else { return usage() };
        path = if value.is_empty() { args.next() } else { Some(value) };
        if path.is_none() {
            return usage();
        }
    }
    let file = args.next().unwrap_or(b"-");
    if args.next().is_some() {
        return usage();
    }
    match input(file, |fd| decode(fd, path)) {
        Ok(()) => 0,
        Err(EINVAL) => {
            diagnostic(NAME, file, b"invalid encoded data or output file");
            1
        }
        Err(_) => {
            diagnostic(NAME, file, b"cannot read input or write output");
            1
        }
    }
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: uudecode [-o outfile] [file]");
    1
}

fn decode(fd: i32, override_path: Option<&[u8]>) -> Result<(), u32> {
    let mut reader = LineReader::new();
    let mut header_path = Buffer::new();
    let (format, mode) = loop {
        let line = next(&mut reader, fd)?;
        let Some((format, mode, path)) = header(line) else { continue };
        if override_path.is_none() {
            header_path.extend(path)?;
        }
        break (format, mode);
    };
    let mut payload = Buffer::new();
    match format {
        Format::Historical => {
            let mut chunk = [0; 45];
            loop {
                let count = decode_historical(next(&mut reader, fd)?, &mut chunk).ok_or(EINVAL)?;
                if count == 0 {
                    break;
                }
                payload.extend(&chunk[..count])?;
            }
            if next(&mut reader, fd)? != b"end" {
                return Err(EINVAL);
            }
        }
        Format::Base64 => {
            let mut decoder = Base64Decoder::new();
            loop {
                let line = next(&mut reader, fd)?;
                if line == b"====" {
                    if !decoder.complete() {
                        return Err(EINVAL);
                    }
                    break;
                }
                for &byte in line {
                    if let Some((chunk, count)) = decoder.push(byte).ok_or(EINVAL)? {
                        payload.extend(&chunk[..count])?;
                    }
                }
            }
        }
    }

    let path = override_path.unwrap_or(&header_path);
    if matches!(path, b"-" | b"/dev/stdout") {
        return write_all(1, &payload);
    }
    write_file(fd, path, mode, &payload)
}

fn header(line: &[u8]) -> Option<(Format, u32, &[u8])> {
    let (format, rest) = if let Some(rest) = line.strip_prefix(Format::Base64.header()) {
        (Format::Base64, rest)
    } else {
        (Format::Historical, line.strip_prefix(Format::Historical.header())?)
    };
    let rest = rest.trim_ascii_start();
    let boundary = rest.iter().position(|byte| matches!(byte, b' ' | b'\t'))?;
    let mode = octal_mode(&rest[..boundary])
        .or_else(|| symbolic_mode(&rest[..boundary], 0, 0, false))? & PERMISSIONS;
    let path = rest[boundary..].trim_ascii_start();
    (!path.is_empty()).then_some((format, mode, path))
}

fn next(reader: &mut LineReader, fd: i32) -> Result<&[u8], u32> {
    let line = reader.next(fd)?.ok_or(EINVAL)?;
    Ok(line.strip_suffix(b"\r").unwrap_or(line))
}

fn write_file(source: i32, path: &[u8], mode: u32, payload: &[u8]) -> Result<(), u32> {
    let flags = O_WRONLY | O_NONBLOCK | O_CLOEXEC;
    let source = fstat(source)?;
    let (fd, existing) = match open_mode(path, flags | O_CREAT | O_EXCL, 0o600) {
        Ok(fd) => (fd, false),
        Err(EEXIST) => (open_mode(path, flags, 0)?, true),
        Err(error) => return Err(error),
    };
    let result = (|| {
        if existing {
            output::truncate_output(fd, source)?;
        }
        write_all(fd, payload)?;
        match fchmod(fd, mode) {
            Err(_) if existing => Ok(()),
            result => result,
        }
    })();
    result.and(close(fd))
}
