#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{
    EACCES, ELOOP, ENAMETOOLONG, ENOENT, ENOTDIR, PATH_MAX,
    realpath, realpath_allow_missing,
};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut allow_missing = false;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if arg == b"--" {
            break;
        }
        for &option in &arg[1..] {
            match option {
                b'E' => allow_missing = true,
                b'e' => allow_missing = false,
                _ => return usage(),
            }
        }
    }
    let (Some(path), None) = (args.next(), args.next()) else {
        return usage();
    };

    let mut output = [0; PATH_MAX];
    let resolve = if allow_missing { realpath_allow_missing } else { realpath };
    match resolve(path, &mut output) {
        Ok(name) => {
            if write_all(1, name).and_then(|()| write_all(1, b"\n")).is_ok() {
                return 0;
            }
            diagnostic(b"realpath", b"", b"cannot write stdout");
        }
        Err(errno) => {
            let message: &[u8] = match errno {
                EACCES => b"permission denied",
                ELOOP => b"too many symbolic links",
                ENAMETOOLONG => b"path is too long",
                ENOENT => b"no such file or directory",
                ENOTDIR => b"not a directory",
                _ => b"cannot resolve path",
            };
            diagnostic(b"realpath", path, message);
        }
    }
    1
}

fn usage() -> i32 {
    diagnostic(b"realpath", b"", b"usage: realpath [-E|-e] file");
    2
}
