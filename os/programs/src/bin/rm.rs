#![no_std]
#![no_main]

use dcpu32_programs::{
    file_remove::{identity, remove, Confirmation, Options},
    io::{LocalizedConfirmation, diagnostic},
    startup::Startup,
};
use dcpu32_user::{isatty, stat, AT_FDCWD};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

fn run(start: &Startup<'_>) -> i32 {
    let mut options = Options {
        confirmation: Confirmation::Terminal, directories: false, recursive: false, verbose: false,
    };
    let mut args = start.operands().peekable();
    while let Some(arg) = args.peek().copied() {
        if arg == b"-" || !arg.starts_with(b"-") {
            break;
        }
        args.next();
        if arg == b"--" {
            break;
        }
        for flag in &arg[1..] {
            match flag {
                b'd' => options.directories = true,
                b'f' => options.confirmation = Confirmation::Force,
                b'i' => options.confirmation = Confirmation::Always,
                b'R' | b'r' => options.recursive = true,
                b'v' => options.verbose = true,
                _ => return usage(),
            }
        }
    }
    if args.peek().is_none() {
        return if options.confirmation == Confirmation::Force { 0 } else { usage() };
    }
    let Ok(root) = stat(b"/") else {
        diagnostic(b"rm", b"/", b"cannot identify root directory");
        return 1;
    };
    let terminal = options.confirmation == Confirmation::Terminal && isatty(0).unwrap_or(false);
    let mut responses = if options.confirmation == Confirmation::Always || terminal {
        match LocalizedConfirmation::from_environment(start) {
            Ok(responses) => Some(responses),
            Err(_) => {
                diagnostic(b"rm", b"", b"cannot compile affirmative response pattern");
                return 1;
            }
        }
    } else {
        None
    };
    let mut status = 0;
    for operand in args {
        status |= i32::from(!remove(b"rm", AT_FDCWD, operand, identity(root), options, responses.as_mut(), None));
    }
    status
}

fn usage() -> i32 {
    diagnostic(b"rm", b"", b"usage: rm [-dfiRrv] file...");
    2
}
