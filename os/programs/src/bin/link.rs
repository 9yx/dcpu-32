#![no_std]
#![no_main]

use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{link, EEXIST, ENOENT};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let source = match args.next() {
        Some(b"--") => args.next(),
        Some(path) if path == b"-" || !path.starts_with(b"-") => Some(path),
        _ => None,
    };
    let (Some(source), Some(target), None) = (source, args.next(), args.next()) else {
        diagnostic(b"link", b"", b"usage: link source target");
        return 2;
    };
    match link(source, target) {
        Ok(()) => 0,
        Err(error) => {
            let message: &[u8] = match error {
                EEXIST => b"file exists",
                ENOENT => b"no such file or directory",
                _ => b"cannot create hard link",
            };
            diagnostic(b"link", target, message);
            1
        }
    }
}
