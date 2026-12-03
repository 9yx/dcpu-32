#![no_std]
#![no_main]

extern crate alloc;

#[path = "gencat/catalog.rs"]
mod catalog;
#[path = "gencat/source.rs"]
mod source;

use alloc::vec::Vec;
use dcpu32_programs::{io::{diagnostic, input, number, write_all}, startup::Startup};
use dcpu32_user::{
    close, current_umask, fchmod, fstat, fsync, open, read, realpath_allow_missing, rename,
    stat::{S_IFMT, S_IFREG}, temporary::mkstemp, unlink,
    EINVAL, ENOENT, ENOMEM, ENAMETOOLONG, O_NONBLOCK, O_RDONLY, PATH_MAX,
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"gencat";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    args.next_if_eq(&b"--".as_slice());
    let Some(catalog) = args.next().filter(|_| args.peek().is_some()) else {
        return fail(b"", b"usage: gencat catfile msgfile...");
    };
    let mut resolved = [0; PATH_MAX];
    let path = if catalog == b"-" {
        None
    } else {
        match realpath_allow_missing(catalog, &mut resolved) {
            Ok(path) => Some(path),
            Err(_) => return fail(catalog, b"cannot resolve catalog path"),
        }
    };
    let existing = match path.map(load).transpose() {
        Ok(existing) => existing.flatten(),
        Err(_) => return fail(catalog, b"cannot read existing catalog"),
    };
    let mut messages = match &existing {
        Some((bytes, _)) => match catalog::decode(bytes) {
            Ok(messages) => messages,
            Err(_) => return fail(catalog, b"invalid existing catalog"),
        },
        None => Vec::new(),
    };
    for file in args {
        let bytes = match input(file, read_contents) {
            Ok(bytes) => bytes,
            Err(_) => return fail(file, b"cannot read message source"),
        };
        if let Err(error) = source::merge(&mut messages, &bytes) {
            let _ = write_all(2, b"gencat: ");
            let _ = write_all(2, file);
            let _ = write_all(2, b":");
            let _ = write_all(2, number(error.line, &mut [0; 20]));
            let _ = write_all(2, b": ");
            let _ = write_all(2, error.reason);
            let _ = write_all(2, b"\n");
            return 1;
        }
    }
    let bytes = match catalog::encode(&messages) {
        Ok(bytes) => bytes,
        Err(_) => return fail(catalog, b"cannot encode catalog"),
    };
    let written = match path {
        Some(path) => publish(path, existing.as_ref().map(|(_, mode)| *mode), &bytes),
        None => write_all(1, &bytes),
    };
    if written.is_err() { fail(catalog, b"cannot write catalog") } else { 0 }
}

fn fail(object: &[u8], reason: &[u8]) -> i32 {
    diagnostic(NAME, object, reason);
    1
}

fn read_contents(fd: i32) -> Result<Vec<u8>, u32> {
    let mut bytes = Vec::new();
    let mut block = [0; 4096];
    loop {
        let len = read(fd, &mut block)?;
        if len == 0 {
            return Ok(bytes);
        }
        bytes.try_reserve(len).map_err(|_| ENOMEM)?;
        bytes.extend_from_slice(&block[..len]);
    }
}

fn load(path: &[u8]) -> Result<Option<(Vec<u8>, u32)>, u32> {
    let fd = match open(path, O_RDONLY | O_NONBLOCK) {
        Ok(fd) => fd,
        Err(ENOENT) => return Ok(None),
        Err(error) => return Err(error),
    };
    let result = (|| {
        let stat = fstat(fd)?;
        if stat.st_mode & S_IFMT != S_IFREG {
            return Err(EINVAL);
        }
        Ok(Some((read_contents(fd)?, stat.st_mode & 0o777)))
    })();
    let closed = close(fd);
    result.and_then(|catalog| closed.map(|()| catalog))
}

fn publish(path: &[u8], mode: Option<u32>, bytes: &[u8]) -> Result<(), u32> {
    let mode = match mode {
        Some(mode) => mode,
        None => 0o666 & !current_umask()?,
    };
    let parent_length = path.iter().rposition(|&byte| byte == b'/').ok_or(EINVAL)? + 1;
    let suffix = b".gencat.XXXXXX";
    let length = parent_length + suffix.len();
    let mut temporary = [0; PATH_MAX - 1];
    let temporary = temporary.get_mut(..length).ok_or(ENAMETOOLONG)?;
    temporary[..parent_length].copy_from_slice(&path[..parent_length]);
    temporary[parent_length..].copy_from_slice(suffix);

    let fd = mkstemp(temporary)?;
    let result = write_all(fd, bytes).and_then(|()| fchmod(fd, mode)).and_then(|()| fsync(fd));
    let closed = close(fd);
    let result = result.and(closed).and_then(|()| rename(temporary, path));
    if result.is_err() {
        let _ = unlink(temporary);
    }
    result
}
