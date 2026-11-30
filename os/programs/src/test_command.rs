//! Guest adapter shared by the shell builtin and the native ELF utility.
use crate::{
    io::diagnostic,
    test_expression::{evaluate, FileQueries},
};
use dcpu32_user::{faccessat, isatty, lstat, stat, stat::Stat, AT_EACCESS, AT_FDCWD};

struct ProcessFiles;

impl FileQueries for ProcessFiles {
    fn metadata(&self, path: &[u8], follow: bool) -> Option<Stat> {
        if follow { stat(path).ok() } else { lstat(path).ok() }
    }

    fn access(&self, path: &[u8], mode: u32) -> bool {
        faccessat(AT_FDCWD, path, mode, AT_EACCESS).is_ok()
    }

    fn is_terminal(&self, fd: i32) -> bool {
        isatty(fd).unwrap_or(false)
    }
}

pub fn run<'a>(name: &[u8], mut operands: impl Iterator<Item = &'a [u8]>) -> u8 {
    // POSIX defines expressions of up to four operands, plus a closing bracket.
    let mut args = [&[][..]; 5];
    let mut len = 0;
    for arg in operands.by_ref().take(args.len()) {
        args[len] = arg;
        len += 1;
    }
    if operands.next().is_none() {
        if let Ok(value) = evaluate(&args[..len], name == b"[", &ProcessFiles) {
            return u8::from(!value);
        }
    }
    diagnostic(name, b"", b"invalid expression");
    2
}
