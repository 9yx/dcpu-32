#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{EACCES, EINVAL, ELOOP, ENAMETOOLONG, ENOENT, ENOTDIR, PATH_MAX, readlink};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut newline = true;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if arg == b"--" {
            break;
        }
        if arg[1..].iter().any(|&option| option != b'n') {
            return usage();
        }
        newline = false;
    }
    let (Some(path), None) = (args.next(), args.next()) else {
        return usage();
    };

    let mut target = [0; PATH_MAX - 1];
    match readlink(path, &mut target) {
        Ok(length) => {
            let result = write_all(1, &target[..length]).and_then(|()| {
                if newline { write_all(1, b"\n") } else { Ok(()) }
            });
            if result.is_ok() {
                return 0;
            }
            diagnostic(b"readlink", b"", b"cannot write stdout");
        }
        Err(errno) => {
            let message: &[u8] = match errno {
                EACCES => b"permission denied",
                EINVAL => b"not a symbolic link",
                ELOOP => b"too many symbolic links",
                ENAMETOOLONG => b"path is too long",
                ENOENT => b"no such file or directory",
                ENOTDIR => b"not a directory",
                _ => b"cannot read symbolic link",
            };
            diagnostic(b"readlink", path, message);
        }
    }
    1
}

fn usage() -> i32 {
    diagnostic(b"readlink", b"", b"usage: readlink [-n] file");
    2
}
