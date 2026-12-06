#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
mod lines;

use alloc::vec::Vec;
use dcpu32_programs::{
    io::{diagnostic, input, number},
    startup::Startup,
    uniq,
};
use dcpu32_user::{
    close, fstat, ftruncate, open_mode, ENOMEM, EOVERFLOW, O_CREAT, O_WRONLY,
    ffi::{ctype_codeset, iswblank, mbrtowc, select_environment_ctype, MbState},
    stat::{S_IFMT, S_IFREG},
};

use lines::{BufferedOutput, for_each_line};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"uniq";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    All,
    Count,
    Repeated,
    Unique,
}

struct Selection {
    mode: Mode,
    fields: u64,
    chars: u64,
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut selection = Selection { mode: Mode::All, fields: 0, chars: 0 };
    while let Some(arg) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if arg == b"--" {
            break;
        }
        let mut options = &arg[1..];
        while let Some((&option, rest)) = options.split_first() {
            options = rest;
            let mode = match option {
                b'c' => Mode::Count,
                b'd' => Mode::Repeated,
                b'u' => Mode::Unique,
                b'f' | b's' => {
                    let value = if rest.is_empty() { args.next().unwrap_or(b"") } else { rest };
                    let Some(count) = skip_count(value) else { return usage() };
                    if option == b'f' {
                        selection.fields = count;
                    } else {
                        selection.chars = count;
                    }
                    break;
                }
                _ => return usage(),
            };
            if selection.mode != Mode::All && selection.mode != mode {
                return usage();
            }
            selection.mode = mode;
        }
    }

    let source = args.next().unwrap_or(b"-");
    let destination = args.next().unwrap_or(b"-");
    if args.next().is_some() {
        return usage();
    }
    if selection.fields != 0 || selection.chars != 0 {
        let _ = unsafe { select_environment_ctype() };
    }
    let mut output_error = false;
    let result = input(source, |fd| {
        if destination == b"-" {
            return filter(fd, 1, &selection);
        }
        let result = to_file(fd, destination, &selection);
        output_error = result.is_err();
        result
    });
    if let Err(errno) = result {
        let message = if errno == ENOMEM { b"cannot store input line".as_slice() }
            else { b"cannot process file" };
        diagnostic(NAME, if output_error { destination } else { source }, message);
        return 1;
    }
    0
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: uniq [-c|-d|-u] [-f fields] [-s chars] [input [output]]");
    1
}

fn skip_count(bytes: &[u8]) -> Option<u64> {
    let count = bytes.iter().try_fold(0u64, |count, &byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        count.checked_mul(10)?.checked_add(u64::from(byte - b'0'))
    })?;
    (!bytes.is_empty()).then_some(count)
}

fn to_file(source: i32, path: &[u8], selection: &Selection) -> Result<(), u32> {
    let source_info = fstat(source)?;
    let fd = open_mode(path, O_WRONLY | O_CREAT, 0o666)?;
    let result = (|| {
        let info = fstat(fd)?;
        if (info.st_dev, info.st_ino) == (source_info.st_dev, source_info.st_ino) {
            return Err(dcpu32_user::EINVAL);
        }
        if info.st_mode & S_IFMT == S_IFREG {
            ftruncate(fd, 0)?;
        }
        filter(source, fd, selection)
    })();
    let closed = close(fd);
    result.and(closed)
}

fn filter(source: i32, destination: i32, selection: &Selection) -> Result<(), u32> {
    let mut output = BufferedOutput::new(destination);
    let mut previous = Vec::new();
    let mut key_start = 0;
    let mut count = 0u64;
    let codeset = ctype_codeset();
    for_each_line(source, |line| {
        let start = uniq::key_start(line, selection.fields, selection.chars, codeset, classify);
        if count != 0 && line[start..] == previous[key_start..] {
            count = count.checked_add(1).ok_or(EOVERFLOW)?;
        } else {
            selection.emit(&previous, count, |bytes| output.append(bytes))?;
            previous.clear();
            previous.try_reserve(line.len()).map_err(|_| ENOMEM)?;
            previous.extend_from_slice(line);
            key_start = start;
            count = 1;
        }
        Ok(())
    })?;
    selection.emit(&previous, count, |bytes| output.append(bytes))?;
    output.flush()
}

impl Selection {
    fn emit(&self, line: &[u8], count: u64, mut output: impl FnMut(&[u8]) -> Result<(), u32>) -> Result<(), u32> {
        if count == 0 || self.mode == Mode::Repeated && count == 1 || self.mode == Mode::Unique && count != 1 {
            return Ok(());
        }
        if self.mode == Mode::Count {
            output(number(count, &mut [0; 20]))?;
            output(b" ")?;
        }
        output(line)?;
        output(b"\n")
    }
}

fn classify(line: &[u8]) -> (usize, bool) {
    let byte = line[0];
    if byte.is_ascii() {
        return (1, iswblank(u32::from(byte)) != 0);
    }
    let mut value = 0;
    let mut state = MbState::default();
    let width = unsafe { mbrtowc(&mut value, line.as_ptr().cast(), line.len(), &mut state) };
    if width > line.len() {
        (1, false)
    } else {
        (width, iswblank(value as u32) != 0)
    }
}
