#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
mod lines;

use core::num::NonZeroUsize;
use dcpu32_programs::{fold::Fold, io::{diagnostic, input}, startup::Startup};
use lines::{BufferedOutput, LineReader};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut options = Fold { width: NonZeroUsize::new(80).unwrap(), bytes: false, spaces: false };
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'b' => options.bytes = true,
                b's' => options.spaces = true,
                b'w' => {
                    let value = if rest.is_empty() { args.next().unwrap_or(b"") } else { rest };
                    let Some(width) = parse_width(value) else { return usage() };
                    options.width = width;
                    break;
                }
                _ => return usage(),
            }
        }
    }

    let default = args.peek().is_none();
    let mut output = BufferedOutput::new(1);
    let mut output_failed = false;
    let mut failed = false;
    for path in args.chain(default.then_some(b"-".as_slice())) {
        let result = input(path, |fd| {
            if !options.spaces {
                let mut position = None;
                let mut block = [0; 4096];
                loop {
                    let count = dcpu32_user::read(fd, &mut block)?;
                    if count == 0 {
                        return Ok(());
                    }
                    options.hard_wrap(&block[..count], &mut position, |part| {
                        emit(&mut output, &mut output_failed, part)
                    })?;
                }
            }
            let mut reader = LineReader::new();
            while let Some((mut line, terminated)) = reader.next_record(fd)? {
                while !line.is_empty() {
                    let split = options.break_at(line);
                    let (segment, remainder) = line.split_at(split);
                    emit(&mut output, &mut output_failed, segment)?;
                    if !remainder.is_empty() {
                        emit(&mut output, &mut output_failed, b"\n")?;
                    }
                    line = remainder;
                }
                if terminated {
                    emit(&mut output, &mut output_failed, b"\n")?;
                }
            }
            Ok(())
        });
        if output_failed {
            return 1;
        }
        if result.is_err() {
            diagnostic(b"fold", path, b"cannot process input");
            failed = true;
        }
    }
    if output.flush().is_err() {
        diagnostic(b"fold", b"", b"cannot write output");
        return 1;
    }
    i32::from(failed)
}

fn emit(output: &mut BufferedOutput, failed: &mut bool, bytes: &[u8]) -> Result<(), u32> {
    output.append(bytes).inspect_err(|_| {
        *failed = true;
        diagnostic(b"fold", b"", b"cannot write output");
    })
}

fn parse_width(bytes: &[u8]) -> Option<NonZeroUsize> {
    let width = bytes.iter().try_fold(0usize, |width, &digit| {
        if !digit.is_ascii_digit() {
            return None;
        }
        width.checked_mul(10)?.checked_add(usize::from(digit - b'0'))
    })?;
    NonZeroUsize::new(width)
}

fn usage() -> i32 {
    diagnostic(b"fold", b"", b"usage: fold [-bs] [-w width] [file ...]");
    1
}
