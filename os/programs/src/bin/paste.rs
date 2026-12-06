#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
mod lines;

use alloc::vec::Vec;
use dcpu32_programs::{io::diagnostic, paste::Delimiters, startup::Startup};
use dcpu32_user::{
    close, fcntl, open, F_DUPFD, O_RDONLY,
    ffi::{ctype_codeset, select_environment_ctype},
};
use lines::{BufferedOutput, LineReader};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

struct Input<'a> {
    path: &'a [u8],
    fd: i32,
    reader: LineReader,
    eof: bool,
}

impl<'a> Input<'a> {
    fn new(path: &'a [u8], fd: i32) -> Self {
        Self { path, fd, reader: LineReader::new(), eof: false }
    }

    fn open(path: &'a [u8]) -> Result<Self, ()> {
        let fd = open(path, O_RDONLY).and_then(|fd| {
            if fd >= 3 {
                return Ok(fd);
            }
            // Keep an inherited closed standard stream closed.
            let duplicate = fcntl(fd, F_DUPFD, 3);
            let _ = close(fd);
            duplicate
        }).map_err(|_| diagnostic(b"paste", path, b"cannot open input"))?;
        Ok(Self::new(path, fd))
    }

    fn next(&mut self) -> Result<Option<&[u8]>, ()> {
        if self.eof {
            return Ok(None);
        }
        let line = self.reader.next(self.fd)
            .map_err(|_| diagnostic(b"paste", self.path, b"cannot read input"))?;
        self.eof = line.is_none();
        Ok(line)
    }
}

impl Drop for Input<'_> {
    fn drop(&mut self) {
        if self.fd != 0 {
            let _ = close(self.fd);
        }
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut serial = false;
    let mut list = b"\t".as_slice();
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b's' => serial = true,
                b'd' => {
                    let Some(value) = (if rest.is_empty() { args.next() } else { Some(rest) }) else {
                        return usage();
                    };
                    list = value;
                    break;
                }
                _ => return usage(),
            }
        }
    }
    if args.peek().is_none() {
        return usage();
    }
    let _ = unsafe { select_environment_ctype() };
    let Some(delimiters) = Delimiters::parse(list, ctype_codeset()) else {
        diagnostic(b"paste", list, b"invalid delimiter list");
        return 1;
    };

    let mut output = BufferedOutput::new(1);
    let mut output_failed = false;
    let mut emit = |bytes: &[u8]| output.append(bytes).map_err(|_| {
        output_failed = true;
        diagnostic(b"paste", b"", b"cannot write output");
    });
    let result = if serial {
        paste_serial(args, &delimiters, &mut emit)
    } else {
        paste_parallel(args, &delimiters, &mut emit)
    };
    if !output_failed && output.flush().is_err() {
        diagnostic(b"paste", b"", b"cannot write output");
        return 1;
    }
    i32::from(result.is_err())
}

fn paste_serial<'a>(
    paths: impl Iterator<Item = &'a [u8]>,
    delimiters: &Delimiters<'_>,
    emit: &mut impl FnMut(&[u8]) -> Result<(), ()>,
) -> Result<(), ()> {
    let mut stdin = Input::new(b"-", 0);
    let mut failed = false;
    for path in paths {
        let mut file;
        let input = if path == b"-" {
            &mut stdin
        } else {
            file = match Input::open(path) {
                Ok(file) => file,
                Err(()) => {
                    failed = true;
                    continue;
                }
            };
            &mut file
        };
        let mut cycle = delimiters.cycle();
        let mut first = true;
        loop {
            match input.next() {
                Ok(Some(line)) => {
                    if !first {
                        emit(cycle.next().unwrap())?;
                    }
                    emit(line)?;
                    first = false;
                }
                Ok(None) => break,
                Err(()) => {
                    failed = true;
                    break;
                }
            }
        }
        emit(b"\n")?;
    }
    if failed { Err(()) } else { Ok(()) }
}

fn paste_parallel<'a>(
    paths: impl Iterator<Item = &'a [u8]>,
    delimiters: &Delimiters<'_>,
    emit: &mut impl FnMut(&[u8]) -> Result<(), ()>,
) -> Result<(), ()> {
    let mut files = Vec::new();
    let mut columns = Vec::new();
    let exhausted = |_| diagnostic(b"paste", b"", b"cannot store input list");
    for path in paths {
        columns.try_reserve(1).map_err(exhausted)?;
        let file = if path == b"-" {
            None
        } else {
            files.try_reserve(1).map_err(exhausted)?;
            let index = files.len();
            files.push(Input::open(path)?);
            Some(index)
        };
        columns.push(file);
    }

    let mut stdin = Input::new(b"-", 0);
    loop {
        let mut last = None;
        let mut cycle = delimiters.cycle();
        for (column, index) in columns.iter().enumerate() {
            let input = match *index {
                Some(index) => &mut files[index],
                None => &mut stdin,
            };
            let Some(line) = input.next()? else { continue; };
            for delimiter in cycle.by_ref().take(column - last.unwrap_or(0)) {
                emit(delimiter)?;
            }
            emit(line)?;
            last = Some(column);
        }
        let Some(last) = last else { return Ok(()); };
        for delimiter in cycle.take(columns.len() - 1 - last) {
            emit(delimiter)?;
        }
        emit(b"\n")?;
    }
}

fn usage() -> i32 {
    diagnostic(b"paste", b"", b"usage: paste [-s] [-d list] file ...");
    1
}
