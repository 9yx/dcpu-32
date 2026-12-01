#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::VecDeque;
use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{
    ENOMEM, SEEK_CUR, SEEK_SET, fstat, lseek, pread, read,
    stat::{S_IFIFO, S_IFMT, S_IFREG, Timespec},
    time::nanosleep,
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"tail";
const BUFFER: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Bytes,
    Lines,
}

enum Position {
    Start(u64),
    End(u64),
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut position = None;
    let mut follow = false;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if arg == b"--" {
            break;
        }
        let mut options = &arg[1..];
        while let Some((&option, rest)) = options.split_first() {
            options = rest;
            let unit = match option {
                b'f' => {
                    follow = true;
                    continue;
                }
                b'c' => Unit::Bytes,
                b'n' => Unit::Lines,
                _ => return usage(),
            };
            if position.as_ref().is_some_and(|(previous, _)| *previous != unit) {
                return usage();
            }
            let count = if options.is_empty() {
                args.next().unwrap_or(b"")
            } else {
                options
            };
            let Some(count) = parse_count(count) else { return usage() };
            position = Some((unit, count));
            break;
        }
    }

    let file = args.next().unwrap_or(b"-");
    if args.next().is_some() {
        return usage();
    }
    let (unit, position) = position.unwrap_or((Unit::Lines, Position::End(10)));
    let mut output_error = false;
    let mut output = |bytes: &[u8]| write_all(1, bytes).inspect_err(|_| output_error = true);
    let result = input(file, |fd| {
        let stat = fstat(fd)?;
        let kind = stat.st_mode & S_IFMT;
        let follow = follow && (kind == S_IFREG || (kind == S_IFIFO && file != b"-"));
        let mut buffer = [0; BUFFER];
        match position {
            Position::Start(skip) => {
                copy_forward(fd, &mut buffer, unit, skip, follow, &mut output)
            }
            Position::End(count) => {
                if kind == S_IFREG {
                    let start = lseek(fd, 0, SEEK_CUR)?;
                    let end = stat.st_size.max(start);
                    let offset = match unit {
                        Unit::Bytes => end - count.min((end - start) as u64) as i64,
                        Unit::Lines => line_offset(fd, &mut buffer, start, end, count)?,
                    };
                    lseek(fd, offset, SEEK_SET)?;
                } else {
                    copy_stream_suffix(fd, &mut buffer, unit, count, &mut output)?;
                    if !follow {
                        return Ok(());
                    }
                }
                copy_forward(fd, &mut buffer, Unit::Bytes, 0, follow, &mut output)
            }
        }
    });
    if let Err(errno) = result {
        if output_error {
            diagnostic(NAME, b"", b"cannot write stdout");
        } else if errno == ENOMEM {
            diagnostic(NAME, file, b"cannot store the requested suffix");
        } else {
            diagnostic(NAME, file, b"cannot read input");
        }
        return 1;
    }
    0
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: tail [-f] [-c number|-n number] [file]");
    2
}

fn parse_count(bytes: &[u8]) -> Option<Position> {
    let (from_start, digits) = match bytes {
        [b'+', rest @ ..] => (true, rest),
        [b'-', rest @ ..] => (false, rest),
        _ => (false, bytes),
    };
    if digits.is_empty() {
        return None;
    }
    let mut count = 0u64;
    for &byte in digits {
        if !byte.is_ascii_digit() {
            return None;
        }
        count = count.checked_mul(10)?.checked_add(u64::from(byte - b'0'))?;
    }
    if from_start {
        count.checked_sub(1).map(Position::Start)
    } else {
        Some(Position::End(count))
    }
}

fn copy_forward(
    fd: i32, buffer: &mut [u8], unit: Unit, mut skip: u64, follow: bool,
    output: &mut impl FnMut(&[u8]) -> Result<(), u32>,
) -> Result<(), u32> {
    loop {
        let length = read(fd, buffer)?;
        if length == 0 {
            if !follow {
                return Ok(());
            }
            nanosleep(Timespec::new(0, 100_000_000), None)?;
            continue;
        }
        let bytes = &buffer[..length];
        let start = match unit {
            Unit::Bytes => {
                let start = skip.min(length as u64);
                skip -= start;
                start as usize
            }
            Unit::Lines => bytes.iter().take_while(|&&byte| {
                if skip == 0 {
                    return false;
                }
                skip -= u64::from(byte == b'\n');
                true
            }).count(),
        };
        output(&bytes[start..])?;
    }
}

fn line_offset(
    fd: i32, buffer: &mut [u8], start: i64, end: i64, mut lines: u64,
) -> Result<i64, u32> {
    if lines == 0 {
        return Ok(end);
    }
    let mut position = end;
    while position > start {
        let length = (position - start).min(buffer.len() as i64) as usize;
        position -= length as i64;
        let length = pread(fd, &mut buffer[..length], position)?;
        for (index, &byte) in buffer[..length].iter().enumerate().rev() {
            let offset = position + index as i64;
            // A final newline terminates the last line without adding another.
            if byte == b'\n' && offset != end - 1 {
                lines -= 1;
                if lines == 0 {
                    return Ok(offset + 1);
                }
            }
        }
    }
    Ok(start)
}

fn copy_stream_suffix(
    fd: i32, buffer: &mut [u8], unit: Unit, count: u64,
    output: &mut impl FnMut(&[u8]) -> Result<(), u32>,
) -> Result<(), u32> {
    let mut suffix = VecDeque::new();
    let mut newlines = 0;
    loop {
        let length = read(fd, buffer)?;
        if length == 0 {
            break;
        }
        if count == 0 {
            continue;
        }
        let bytes = match unit {
            Unit::Bytes => {
                let keep = count.min(length as u64) as usize;
                let prior = (count - keep as u64).min(suffix.len() as u64) as usize;
                suffix.drain(..suffix.len() - prior);
                &buffer[length - keep..length]
            }
            Unit::Lines => &buffer[..length],
        };
        suffix.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
        suffix.extend(bytes.iter().copied());
        if unit == Unit::Lines {
            newlines += bytes.iter().filter(|&&byte| byte == b'\n').count() as u64;
            while newlines > count {
                discard_line(&mut suffix);
                newlines -= 1;
            }
        }
    }
    if unit == Unit::Lines && newlines == count && suffix.back().is_some_and(|&byte| byte != b'\n') {
        discard_line(&mut suffix);
    }
    let (first, second) = suffix.as_slices();
    output(first)?;
    output(second)
}

fn discard_line(bytes: &mut VecDeque<u8>) {
    while let Some(byte) = bytes.pop_front() {
        if byte == b'\n' {
            break;
        }
    }
}
