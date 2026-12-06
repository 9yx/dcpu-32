#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
mod lines;

#[path = "common/field_separator.rs"]
mod field_separator;

use dcpu32_programs::{cut::{self as selection, Mode}, io::{diagnostic, input}, startup::Startup};
use dcpu32_user::{ffi::{ctype_codeset, select_environment_ctype, __dcpu_mb_cur_max}, ENOMEM};

use lines::{BufferedOutput, for_each_line};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"cut";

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
                        if !field_separator::is_character(value) {
                            return usage();
                        }
                        delimiter = Some(value);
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
            delimiter: delimiter.unwrap_or(b"\t"),
            suppress_undelimited: suppress,
        },
        b'b' | b'c' if !(suppress || delimiter.is_some() || no_split && kind == b'c') => {
            if kind == b'c' || no_split {
                let _ = unsafe { select_environment_ctype() };
                if __dcpu_mb_cur_max() > 1 {
                    Mode::Characters { codeset: ctype_codeset(), by_last_byte: no_split }
                } else {
                    Mode::Bytes
                }
            } else {
                Mode::Bytes
            }
        }
        _ => return usage(),
    };
    let Some(ranges) = selection::ranges(list) else {
        diagnostic(NAME, list, b"cannot use selection list");
        return 1;
    };

    let first = args.next().unwrap_or(b"-");
    let mut status = 0;
    let mut output = BufferedOutput::new(1);
    for file in core::iter::once(first).chain(args) {
        let mut output_error = false;
        let result = input(file, |fd| {
            for_each_line(fd, |line| {
                selection::line(line, &mode, &ranges, |bytes| {
                    output.append(bytes).inspect_err(|_| output_error = true)
                })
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
