#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/ar_archive.rs"]
mod ar_archive;
#[path = "common/ar_encode.rs"]
mod ar_encode;
#[path = "common/atomic_file.rs"]
mod atomic_file;
#[path = "common/elf32.rs"]
#[allow(dead_code)]
mod elf32;
#[path = "common/object_file.rs"]
mod object_file;
#[path = "strip/elf.rs"]
mod strip_elf;

use alloc::{borrow::Cow, vec::Vec};
use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{PATH_MAX, realpath_allow_missing};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"strip";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    if args.next_if(|word| *word == b"--").is_none()
        && args.peek().is_some_and(|word| word.starts_with(b"-"))
    {
        return usage();
    }
    if args.peek().is_none() { return usage(); }
    let mut status = 0;
    for path in args {
        if let Err(message) = strip_file(path) {
            diagnostic(NAME, path, message);
            status = 1;
        }
    }
    status
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: strip [--] file ...");
    2
}

fn strip_file(path: &[u8]) -> Result<(), &'static [u8]> {
    let (data, permissions) = object_file::load(path)
        .map_err(|_| b"cannot read input".as_slice())?;
    let replacement = if data.starts_with(ar_archive::MAGIC) {
        strip_archive(&data)?
    } else {
        strip_elf::remove(&data)?
    };
    if let Some(replacement) = replacement {
        let mut absolute = [0; PATH_MAX];
        let resolved = realpath_allow_missing(path, &mut absolute)
            .map_err(|_| b"cannot resolve input path".as_slice())?;
        atomic_file::publish(resolved, Some(permissions.st_mode & 0o777), &replacement, b".strip.XXXXXX")
            .map_err(|_| b"cannot publish stripped file".as_slice())?;
    }
    Ok(())
}

fn strip_archive(data: &[u8]) -> Result<Option<Vec<u8>>, &'static [u8]> {
    let mut members = ar_archive::decode(data).ok_or(b"invalid regular ar archive".as_slice())?;
    let mut changed = false;
    for member in &mut members {
        if matches!(member.name.as_slice(), b"lib.rmeta" | b"lib.rmeta-link") {
            continue;
        }
        if let Some(data) = strip_elf::remove(&member.data)? {
            changed = true;
            member.data = Cow::Owned(data);
        }
    }
    if changed { ar_encode::encode(&members).map(Some) } else { Ok(None) }
}
