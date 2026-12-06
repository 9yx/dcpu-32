#![no_std]
#![no_main]

use dcpu32_programs::{io::diagnostic, startup::Startup};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    match args.next() {
        None => (),
        Some(b"--") if args.next().is_none() => (),
        _ => {
            diagnostic(b"sync", b"", b"usage: sync");
            return 2;
        }
    }
    match dcpu32_user::sync() {
        Ok(()) => 0,
        Err(_) => {
            diagnostic(b"sync", b"", b"cannot synchronize filesystems");
            1
        }
    }
}
