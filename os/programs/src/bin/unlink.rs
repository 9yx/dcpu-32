#![no_std]
#![no_main]

use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{unlink, ENOENT};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let path = match args.next() {
        Some(b"--") => args.next(),
        Some(path) if path == b"-" || !path.starts_with(b"-") => Some(path),
        _ => None,
    };
    let Some(path) = path.filter(|_| args.next().is_none()) else {
        diagnostic(b"unlink", b"", b"usage: unlink file");
        return 2;
    };
    match unlink(path) {
        Ok(()) => 0,
        Err(errno) => {
            let message = if errno == ENOENT { b"file not found".as_slice() } else { b"cannot unlink" };
            diagnostic(b"unlink", path, message);
            1
        }
    }
}
