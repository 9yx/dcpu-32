#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/atomic_file.rs"]
mod atomic_file;
#[path = "common/c_escape.rs"]
mod c_escape;
#[path = "common/po_string.rs"]
mod po_string;
#[path = "msgfmt/format.rs"]
mod format;
#[path = "msgfmt/mo.rs"]
mod mo;
#[path = "msgfmt/po.rs"]
mod po;

use alloc::vec::Vec;
use dcpu32_programs::{io::{diagnostic, number, write_all}, startup::Startup};
use dcpu32_user::{EINTR, ENOENT, ENOMEM, ENOTDIR, O_RDONLY, PATH_MAX, close, open, read, realpath_allow_missing, stat};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"msgfmt";

#[derive(Default)]
struct Options<'a> {
    directories: Vec<&'a [u8]>,
    output: Option<&'a [u8]>,
    check: bool,
    verbose: bool,
    fuzzy: bool,
}

fn run(start: &Startup<'_>) -> i32 {
    let Some((options, paths)) = parse(start) else {
        diagnostic(NAME, b"", b"usage: msgfmt [-cfSv] [-D dir] [-o outputfile] pathname ...");
        return 2;
    };
    let mut catalogs = po::Catalogs::new();
    for path in paths {
        let input = match load(path, &options.directories) {
            Ok(data) => data,
            Err(_) => {
                diagnostic(NAME, path, b"cannot read PO input");
                return 1;
            }
        };
        if let Err(error) = po::compile(&input, &mut catalogs, options.output.is_some(),
                                       options.fuzzy, options.check && options.verbose) {
            let _ = write_all(2, b"msgfmt: ");
            let _ = write_all(2, path);
            let _ = write_all(2, b":");
            let _ = write_all(2, number(error.line, &mut [0; 20]));
            let _ = write_all(2, b": ");
            let _ = write_all(2, error.message);
            let _ = write_all(2, b"\n");
            return 1;
        }
    }
    let mut outputs = Vec::new();
    for (mut domain, catalog) in catalogs {
        if !domain.ends_with(b".mo") {
            domain.extend_from_slice(b".mo");
        }
        let path = options.output.unwrap_or(&domain);
        let Some(data) = mo::encode(&catalog.entries) else {
            diagnostic(NAME, path, b"cannot encode MO output");
            return 1;
        };
        let mut resolved = [0; PATH_MAX];
        let path = match realpath_allow_missing(path, &mut resolved) {
            Ok(path) => path,
            Err(_) => {
                diagnostic(NAME, path, b"cannot resolve MO output");
                return 1;
            }
        };
        if outputs.iter().any(|(previous, _): &(Vec<u8>, Vec<u8>)| previous == path) {
            diagnostic(NAME, path, b"multiple domains name the same output file");
            return 1;
        }
        outputs.push((path.to_vec(), data));
    }
    for (path, data) in outputs {
        let mode = stat(&path).ok().map(|metadata| metadata.st_mode & 0o777);
        if atomic_file::publish(&path, mode, &data, b".msgfmt.XXXXXX").is_err() {
            diagnostic(NAME, &path, b"cannot publish MO output");
            return 1;
        }
    }
    0
}

fn parse<'a>(start: &Startup<'a>) -> Option<(Options<'a>, Vec<&'a [u8]>)> {
    let mut options = Options::default();
    let mut args = start.operands().peekable();
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" { break; }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'c' => options.check = true,
                b'v' => options.verbose = true,
                b'f' => options.fuzzy = true,
                b'S' => {} // The default output names already include the suffix.
                b'D' | b'o' => {
                    let value = if rest.is_empty() { args.next()? } else { rest };
                    if value.is_empty() { return None; }
                    if flag == b'D' { options.directories.push(value); } else { options.output = Some(value); }
                    break;
                }
                _ => return None,
            }
        }
    }
    let paths = args.collect::<Vec<_>>();
    (!paths.is_empty()).then_some((options, paths))
}

fn load(path: &[u8], directories: &[&[u8]]) -> Result<Vec<u8>, u32> {
    let fd = match open(path, O_RDONLY) {
        Ok(fd) => fd,
        Err(ENOENT | ENOTDIR) if !path.starts_with(b"/") => {
            let mut fd = None;
            for directory in directories {
                let mut candidate = directory.to_vec();
                if !candidate.ends_with(b"/") { candidate.push(b'/'); }
                candidate.extend_from_slice(path);
                match open(&candidate, O_RDONLY) {
                    Ok(found) => { fd = Some(found); break; }
                    Err(ENOENT | ENOTDIR) => {}
                    Err(error) => return Err(error),
                }
            }
            fd.ok_or(ENOENT)?
        }
        Err(error) => return Err(error),
    };
    let result = (|| {
        let mut data = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            match read(fd, &mut buffer) {
                Ok(0) => return Ok(data),
                Ok(count) => {
                    data.try_reserve(count).map_err(|_| ENOMEM)?;
                    data.extend_from_slice(&buffer[..count]);
                }
                Err(EINTR) => continue,
                Err(error) => return Err(error),
            }
        }
    })();
    let closed = close(fd);
    result.and_then(|data| closed.map(|()| data))
}
