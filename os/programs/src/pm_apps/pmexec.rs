#![no_std]
#![no_main]
extern crate alloc;
mod command;
mod launch;

use alloc::vec::Vec;
use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{ENOENT, ENOTDIR};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let input: Vec<_> = start.operands().collect();
    let parsed;
    let argv: Vec<_> = match input.as_slice() {
        [b"-c", line @ ..] => {
            let Some(words) = command::words(&line.join(&b' ')) else {
                return usage();
            };
            parsed = words;
            parsed.iter().map(Vec::as_slice).collect()
        }
        [b"--", rest @ ..] => rest.to_vec(),
        _ => input,
    };
    if argv.first().is_none_or(|s| s.is_empty()) {
        return usage();
    }
    match launch::run(start, &argv) {
        Ok(status) => status,
        Err(error) => {
            diagnostic(b"pmexec", argv[0], b"cannot launch");
            if matches!(error, ENOENT | ENOTDIR) {
                127
            } else {
                126
            }
        }
    }
}

fn usage() -> i32 {
    diagnostic(
        b"pmexec",
        b"",
        b"usage: pmexec [-c line | -- program args...]",
    );
    2
}
