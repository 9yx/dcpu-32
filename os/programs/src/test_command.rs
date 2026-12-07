//! Guest adapter shared by the shell builtin and the native ELF utility.
use core::cmp::Ordering;

use crate::{
    io::diagnostic,
    startup::Startup,
    test_expression::{evaluate, FileQueries},
};
use dcpu32_user::{
    faccessat, isatty, lstat, stat, stat::Stat, AT_EACCESS, AT_FDCWD,
    ffi::{named_collation_at, CollationProfile},
};

#[path = "bin/common/collation.rs"]
mod collation;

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

pub fn run_external(name: &[u8], start: &Startup<'_>) -> u8 {
    evaluate_command(name, start.operands(), |left, right| collation::from_environment(start)(left, right))
}

pub fn run<'a>(
    name: &[u8], operands: impl Iterator<Item = &'a [u8]>, locale: &[u8], search: &[u8],
) -> u8 {
    evaluate_command(name, operands, |left, right| {
        let profile = named_collation_at(locale, search).unwrap_or(&CollationProfile::Byte);
        collation::comparator(profile)(left, right)
    })
}

fn evaluate_command<'a>(
    name: &[u8], mut operands: impl Iterator<Item = &'a [u8]>,
    collate: impl Fn(&[u8], &[u8]) -> Ordering,
) -> u8 {
    // POSIX defines expressions of up to four operands, plus a closing bracket.
    let mut args = [&[][..]; 5];
    let mut len = 0;
    for arg in operands.by_ref().take(args.len()) {
        args[len] = arg;
        len += 1;
    }
    if operands.next().is_none() {
        if let Ok(value) = evaluate(&args[..len], name == b"[", &ProcessFiles, &collate) {
            return u8::from(!value);
        }
    }
    diagnostic(name, b"", b"invalid expression");
    2
}
