#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;

use dcpu32_programs::{io::{diagnostic, input}, startup::Startup};
use dcpu32_user::logging;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"logger";
const DEFAULT_PRIORITY: u16 = (1 << 3) | 5;

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut with_pid = false;
    let mut file = b"-".as_slice();
    let mut tag = NAME;
    let mut priority = DEFAULT_PRIORITY;
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" {
            break;
        }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'i' => with_pid = true,
                b'f' | b'p' | b't' => {
                    let value = if rest.is_empty() { args.next() } else { Some(rest) };
                    let Some(value) = value else { return usage() };
                    match flag {
                        b'f' => file = value,
                        b't' => tag = value,
                        _ => {
                            let Some(value) = parse_priority(value) else {
                                diagnostic(NAME, value, b"invalid priority");
                                return 1;
                            };
                            priority = value;
                        }
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }

    if let Some(first) = args.next() {
        let parts = core::iter::once(first).chain(args.flat_map(|word| [b" ".as_slice(), word]));
        return if logging::write(priority, tag, with_pid, parts).is_ok() { 0 } else { log_error() };
    }

    let mut log_failed = false;
    let result = input(file, |fd| {
        let mut reader = lines::LineReader::new();
        loop {
            let line = match reader.next(fd) {
                Ok(Some(line)) if !line.is_empty() => line,
                Ok(Some(_)) => continue,
                Ok(None) => return Ok(()),
                Err(error) => return Err(error),
            };
            logging::write(priority, tag, with_pid, [line]).inspect_err(|_| log_failed = true)?;
        }
    });
    if result.is_ok() {
        0
    } else if log_failed {
        log_error()
    } else {
        diagnostic(NAME, file, b"cannot read messages");
        1
    }
}

fn parse_priority(input: &[u8]) -> Option<u16> {
    let dot = input.iter().position(|&byte| byte == b'.')?;
    let facility = match &input[..dot] {
        b"user" => 1,
        [b'l', b'o', b'c', b'a', b'l', digit @ b'0'..=b'7'] => 16 + u16::from(digit - b'0'),
        _ => return None,
    };
    let level = match &input[dot + 1..] {
        b"emerg" => 0,
        b"alert" => 1,
        b"crit" => 2,
        b"err" => 3,
        b"warning" => 4,
        b"notice" => 5,
        b"info" => 6,
        b"debug" => 7,
        _ => return None,
    };
    Some((facility << 3) | level)
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: logger [-i] [-f file] [-p facility.level] [-t tag] [string...]");
    1
}

fn log_error() -> i32 {
    diagnostic(NAME, b"", b"cannot send message to the system log");
    1
}
