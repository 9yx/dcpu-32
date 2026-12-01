//! Working directory reporting shared by the shell and the pwd executable.
use crate::io::{diagnostic, write_all};
use dcpu32_user::{getcwd, stat, CWD_MAX};

pub fn run<'a>(mut args: impl Iterator<Item = &'a [u8]>, pwd: Option<&[u8]>) -> u8 {
    let mut logical = true;
    while let Some(arg) = args.next() {
        if arg == b"--" {
            if args.next().is_some() { return usage(); }
            break;
        }
        let Some(flags) = arg.strip_prefix(b"-").filter(|flags| !flags.is_empty()) else {
            return usage();
        };
        for flag in flags {
            match flag {
                b'L' => logical = true,
                b'P' => logical = false,
                _ => return usage(),
            }
        }
    }
    if logical {
        if let Some(path) = pwd.filter(|path| valid_logical(path)) {
            if write_all(1, path).and_then(|_| write_all(1, b"\n")).is_err() {
                diagnostic(b"pwd", b"", b"cannot print working directory");
                return 1;
            }
            return 0;
        }
    }
    print_physical(b"pwd")
}

pub(crate) fn valid_logical(path: &[u8]) -> bool {
    if !path.starts_with(b"/") || path.split(|&byte| byte == b'/').any(|p| matches!(p, b"." | b"..")) {
        return false;
    }
    let (Ok(named), Ok(current)) = (stat(path), stat(b".")) else { return false; };
    (named.st_dev, named.st_ino) == (current.st_dev, current.st_ino)
}

fn usage() -> u8 {
    diagnostic(b"pwd", b"", b"usage: pwd [-L|-P]");
    2
}

fn print_physical(command: &[u8]) -> u8 {
    let mut buffer = [0; CWD_MAX];
    let result = getcwd(&mut buffer).map(<[u8]>::len).and_then(|len| {
        buffer[len] = b'\n';
        write_all(1, &buffer[..=len])
    });
    match result {
        Ok(()) => 0,
        Err(_) => {
            diagnostic(command, b"", b"cannot print working directory");
            1
        }
    }
}
