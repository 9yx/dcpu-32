#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;
#[path = "common/uu.rs"]
#[allow(dead_code)]
mod uu;

use dcpu32_programs::{file_mode::PERMISSIONS, io::{diagnostic, input}, startup::Startup};
use dcpu32_user::{EINTR, current_umask, fstat, read, stat::{S_IFMT, S_IFREG}};
use lines::BufferedOutput;
use uu::Format;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"uuencode";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut format = Format::Historical;
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        if option[1..].iter().any(|&byte| byte != b'm') {
            return usage();
        }
        format = Format::Base64;
    }
    let Some(first) = args.next() else { return usage() };
    let (file, path) = match args.next() {
        Some(path) => (first, path),
        None => (b"-".as_slice(), first),
    };
    if args.next().is_some() || path.is_empty() || path.trim_ascii() != path
        || path.iter().any(|byte| matches!(byte, b'\n' | b'\r'))
    {
        return usage();
    }
    if input(file, |fd| encode(fd, file == b"-", path, format)).is_err() {
        diagnostic(NAME, file, b"cannot encode input");
        return 1;
    }
    0
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: uuencode [-m] [file] decode_pathname");
    1
}

fn encode(fd: i32, stdin: bool, path: &[u8], format: Format) -> Result<(), u32> {
    let stat = fstat(fd)?;
    let permissions = if stdin && stat.st_mode & S_IFMT != S_IFREG {
        0o666 & !current_umask()?
    } else {
        stat.st_mode & PERMISSIONS
    };
    let octal = [b'0' + (permissions >> 6) as u8, b'0' + ((permissions >> 3) & 7) as u8,
        b'0' + (permissions & 7) as u8];
    let mut out = BufferedOutput::new(1);
    out.append(format.header())?;
    out.append(&octal)?;
    out.append(b" ")?;
    out.append(path)?;
    out.append(b"\n")?;

    let width = format.line_bytes();
    let mut block = [0; 4096 + 57];
    let mut pending = 0;
    let mut line = [0; 77];
    loop {
        let count = match read(fd, &mut block[pending..]) {
            Ok(0) => break,
            Ok(count) => count,
            Err(EINTR) => continue,
            Err(error) => return Err(error),
        };
        let mut groups = block[..pending + count].chunks_exact(width);
        for group in &mut groups {
            let length = format.encode_line(group, &mut line);
            out.append(&line[..length])?;
        }
        let remaining = groups.remainder().len();
        block.copy_within(pending + count - remaining..pending + count, 0);
        pending = remaining;
    }
    if pending != 0 {
        let length = format.encode_line(&block[..pending], &mut line);
        out.append(&line[..length])?;
    }
    out.append(format.end())?;
    out.flush()
}
