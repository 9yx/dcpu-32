#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
mod lines;
#[path = "grep/fixed.rs"]
mod fixed;
#[path = "grep/patterns.rs"]
mod patterns;

use alloc::vec::Vec;
use dcpu32_programs::{io::{diagnostic, input, number}, startup::Startup};
use dcpu32_user::{
    ffi::{locale_name_from_environment, named_collation, CollationProfile, LC_COLLATE},
    ENOMEM, EOVERFLOW,
};
use fixed::Fold;
use lines::{BufferedOutput, LineReader};
use patterns::{Matcher, Pattern, Syntax};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"grep";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Output {
    Lines,
    Count,
    Names,
    Quiet,
}

enum Source<'a> {
    List(&'a [u8]),
    File(&'a [u8]),
}

fn run(start: &Startup<'_>) -> i32 {
    let _ = unsafe { dcpu32_user::ffi::select_environment_ctype() };
    let mut args = start.operands().peekable();
    let mut sources = Vec::new();
    let mut syntax = Syntax::Basic;
    let mut mode = Output::Lines;
    let (mut ignore_case, mut invert, mut numbers, mut silent, mut whole) = (false, false, false, false, false);
    while let Some(arg) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if arg == b"--" {
            break;
        }
        let mut flags = &arg[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'E' | b'F' => {
                    let requested = if flag == b'E' { Syntax::Extended } else { Syntax::Fixed };
                    if syntax != Syntax::Basic && syntax != requested {
                        return usage();
                    }
                    syntax = requested;
                }
                b'c' | b'l' | b'q' => {
                    let requested = match flag { b'c' => Output::Count, b'l' => Output::Names, _ => Output::Quiet };
                    if mode != Output::Lines && mode != requested {
                        return usage();
                    }
                    mode = requested;
                }
                b'e' | b'f' => {
                    let Some(value) = (if rest.is_empty() { args.next() } else { Some(rest) }) else {
                        return usage();
                    };
                    if sources.try_reserve(1).is_err() {
                        return exhausted();
                    }
                    sources.push(if flag == b'e' { Source::List(value) } else { Source::File(value) });
                    break;
                }
                b'i' => ignore_case = true,
                b'n' => numbers = true,
                b's' => silent = true,
                b'v' => invert = true,
                b'x' => whole = true,
                _ => return usage(),
            }
        }
    }
    if sources.is_empty() {
        let Some(list) = args.next() else { return usage() };
        if sources.try_reserve(1).is_err() {
            return exhausted();
        }
        sources.push(Source::List(list));
    }

    let collation = if syntax == Syntax::Fixed {
        None
    } else {
        match locale_name_from_environment(LC_COLLATE, |name| start.environment_value(name))
            .and_then(|name| named_collation(name).ok())
        {
            Some(CollationProfile::Installed(record)) => Some(*record),
            _ => None,
        }
    };
    let fold = if syntax == Syntax::Fixed && ignore_case {
        let Ok(fold) = Fold::new(dcpu32_user::ffi::locale_regex_case()) else { return exhausted(); };
        fold
    } else {
        None
    };
    let mut compiled = Vec::new();
    for source in sources {
        let mut add = |line: &[u8]| -> Result<(), u32> {
            let pattern = Pattern::compile(line, syntax, ignore_case, whole, collation, fold.as_ref()).map_err(|error| {
                diagnostic(NAME, b"", error.message());
                error.code()
            })?;
            compiled.try_reserve(1).map_err(|_| {
                exhausted();
                ENOMEM
            })?;
            compiled.push(pattern);
            Ok(())
        };
        let failed = match source {
            Source::List(list) => list.strip_suffix(b"\n").unwrap_or(list)
                .split(|&byte| byte == b'\n').try_for_each(&mut add).is_err(),
            Source::File(file) => {
                let mut pattern_failed = false;
                let result = input(file, |fd| lines::for_each_line(fd, |line| {
                    add(line).inspect_err(|_| pattern_failed = true)
                }));
                if result.is_err() && !pattern_failed && !silent {
                    diagnostic(NAME, file, b"cannot read pattern file");
                }
                result.is_err()
            }
        };
        if failed {
            return 2;
        }
    }
    let mut matchers = Vec::new();
    if matchers.try_reserve_exact(compiled.len()).is_err() {
        return exhausted();
    }
    for pattern in &compiled {
        let Ok(matcher) = pattern.matcher() else { return exhausted() };
        matchers.push(matcher);
    }

    let first = args.next().unwrap_or(b"-");
    let prefix = args.peek().is_some();
    let mut selected = false;
    let mut failed = false;
    let mut output = BufferedOutput::new(1);
    for file in core::iter::once(first).chain(args) {
        let mut count = 0u64;
        let mut processing_failed = false;
        let mut output_failed = false;
        let result = input(file, |fd| {
            let mut reader = LineReader::new();
            let mut line_number = 0u64;
            while let Some(line) = reader.next(fd)? {
                line_number = line_number.checked_add(1).ok_or(EOVERFLOW)?;
                let matched = matches(&mut matchers, line, ignore_case, whole).inspect_err(|_| {
                    processing_failed = true;
                })?;
                if matched == invert {
                    continue;
                }
                selected = true;
                count = count.checked_add(1).ok_or(EOVERFLOW)?;
                if matches!(mode, Output::Names | Output::Quiet) {
                    return reader.rewind_unread(fd);
                }
                if mode == Output::Lines {
                    write_line(&mut output, prefix.then_some(file), numbers.then_some(line_number), line)
                        .inspect_err(|_| output_failed = true)?;
                }
            }
            Ok(())
        });
        if mode == Output::Quiet && selected {
            return 0;
        }
        if output_failed {
            return output_error();
        }
        if result.is_err() {
            failed = true;
            if processing_failed {
                diagnostic(NAME, file, b"cannot match input");
            } else if !silent || result == Err(ENOMEM) {
                diagnostic(NAME, file, b"cannot read input");
            }
        }
        let out = match mode {
            Output::Names if count != 0 => {
                let name = if file == b"-" { b"(standard input)".as_slice() } else { file };
                write_line(&mut output, None, None, name)
            }
            Output::Count if result.is_ok() || count != 0 => {
                write_line(&mut output, prefix.then_some(file), None, number(count, &mut [0; 20]))
            }
            _ => Ok(()),
        };
        if out.is_err() {
            return output_error();
        }
    }
    if output.flush().is_err() {
        return output_error();
    }
    if failed { 2 } else { i32::from(!selected) }
}

fn matches(matchers: &mut [Matcher<'_>], line: &[u8], ignore_case: bool, whole: bool) -> Result<bool, u32> {
    for matcher in matchers {
        if matcher.matches(line, ignore_case, whole)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn write_line(
    output: &mut BufferedOutput, file: Option<&[u8]>, position: Option<u64>, line: &[u8],
) -> Result<(), u32> {
    if let Some(file) = file {
        output.append(file)?;
        output.append(b":")?;
    }
    if let Some(position) = position {
        output.append(number(position, &mut [0; 20]))?;
        output.append(b":")?;
    }
    output.append(line)?;
    output.append(b"\n")
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: grep [-EF] [-clq] [-insvx] [-e pattern] [-f file] [pattern] [file ...]");
    2
}

fn exhausted() -> i32 {
    diagnostic(NAME, b"", b"out of memory");
    2
}

fn output_error() -> i32 {
    diagnostic(NAME, b"", b"cannot write stdout");
    2
}
