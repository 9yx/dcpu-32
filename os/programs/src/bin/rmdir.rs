#![no_std]
#![no_main]

use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{unlinkat, AT_FDCWD, AT_REMOVEDIR, ENOENT, ENOTDIR, ENOTEMPTY};

dcpu32_programs::entry!(run);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut parents = false;
    while let Some(option) = args.peek().copied() {
        if option == b"-" || !option.starts_with(b"-") {
            break;
        }
        args.next();
        if option == b"--" {
            break;
        }
        if !option[1..].iter().all(|&flag| flag == b'p') {
            return usage();
        }
        parents = true;
    }
    if args.peek().is_none() {
        return usage();
    }

    let mut status = 0;
    for mut path in args {
        loop {
            if let Err(error) = unlinkat(AT_FDCWD, path, AT_REMOVEDIR) {
                let message = match error {
                    ENOENT => b"directory does not exist".as_slice(),
                    ENOTDIR => b"path component is not a directory",
                    ENOTEMPTY => b"directory not empty",
                    _ => b"cannot remove directory",
                };
                diagnostic(b"rmdir", path, message);
                status = 1;
                break;
            }
            if !parents {
                break;
            }
            let Some(parent) = parent(path) else { break; };
            path = parent;
        }
    }
    status
}

fn parent(path: &[u8]) -> Option<&[u8]> {
    let last = path.iter().rposition(|&byte| byte != b'/')?;
    let slash = path[..last].iter().rposition(|&byte| byte == b'/')?;
    let end = path[..slash].iter().rposition(|&byte| byte != b'/')?;
    Some(&path[..=end])
}

fn usage() -> i32 {
    diagnostic(b"rmdir", b"", b"usage: rmdir [-p] dir...");
    2
}
