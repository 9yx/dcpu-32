#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/atomic_file.rs"]
#[allow(dead_code)]
mod atomic_file;
#[path = "ctags/c.rs"]
mod c;

use alloc::{format, vec::Vec};
use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{ENOENT, ENOMEM, PATH_MAX, read, realpath_allow_missing, stat};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"ctags";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut append = false;
    let mut listing = false;
    let mut output = b"tags".as_slice();
    while let Some(arg) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if arg == b"--" {
            break;
        }
        let mut flags = &arg[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'a' => append = true,
                b'x' => listing = true,
                b'f' => {
                    let Some(path) = (if rest.is_empty() { args.next() } else { Some(rest) }) else {
                        return usage();
                    };
                    output = path;
                    break;
                }
                _ => return usage(),
            }
        }
    }
    if args.peek().is_none() {
        return usage();
    }

    let mut records = Vec::new();
    let mut status = 0;
    for file in args {
        if !(file.ends_with(b".c") || file.ends_with(b".h")) || file.contains(&b'\t') || file.contains(&b'\n') {
            diagnostic(NAME, file, b"expected a C source or header pathname");
            status = 1;
            continue;
        }
        match input(file, read_contents) {
            Ok(source) => collect(&mut records, file, &source, listing),
            Err(_) => {
                diagnostic(NAME, file, b"cannot read source");
                status = 1;
            }
        }
    }
    if status != 0 {
        return status;
    }
    if listing {
        records.sort_by(|a, b| a.key.cmp(&b.key).then_with(|| a.text.cmp(&b.text)));
        for record in records {
            if write_all(1, &record.text).is_err() {
                diagnostic(NAME, b"", b"cannot write cross-reference");
                return 1;
            }
        }
        return 0;
    }
    let mut path = [0; PATH_MAX];
    let result = realpath_allow_missing(output, &mut path).and_then(|path| publish(path, records, append));
    if result.is_err() {
        diagnostic(NAME, output, b"cannot publish tags");
        return 1;
    }
    0
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: ctags [-a] [-f tagsfile] [-x] file...");
    2
}

fn read_contents(fd: i32) -> Result<Vec<u8>, u32> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let count = read(fd, &mut buffer)?;
        if count == 0 {
            return Ok(bytes);
        }
        bytes.try_reserve(count).map_err(|_| ENOMEM)?;
        bytes.extend_from_slice(&buffer[..count]);
    }
}

struct Record {
    key: Vec<u8>,
    text: Vec<u8>,
}

fn collect(records: &mut Vec<Record>, path: &[u8], source: &[u8], listing: bool) {
    let lines: Vec<_> = source.split(|&byte| byte == b'\n').collect();
    for definition in c::scan(source) {
        let name = definition.name;
        let mut key = Vec::new();
        if name == b"main" && path.ends_with(b".c") {
            let basename = path.rsplit(|&byte| byte == b'/').next().unwrap_or(path);
            key.push(b'M');
            key.extend_from_slice(&basename[..basename.len() - 2]);
        } else {
            key.extend_from_slice(name);
        }
        let line = lines[definition.line - 1];
        let mut text = key.clone();
        if listing {
            text.extend_from_slice(format!(" {} ", definition.line).as_bytes());
            text.extend_from_slice(path);
            text.push(b' ');
            text.extend_from_slice(line);
        } else {
            text.push(b'\t');
            text.extend_from_slice(path);
            text.extend_from_slice(b"\t/^");
            for &byte in line {
                if matches!(byte, b'/' | b'\\') {
                    text.push(b'\\');
                }
                text.push(byte);
            }
            text.extend_from_slice(b"$/");
        }
        text.push(b'\n');
        records.push(Record { key, text });
    }
}

fn publish(path: &[u8], mut records: Vec<Record>, append: bool) -> Result<(), u32> {
    let mode = match stat(path) {
        Ok(info) => Some(info.st_mode & 0o777),
        Err(ENOENT) => None,
        Err(error) => return Err(error),
    };
    if append && mode.is_some() {
        let previous = input(path, read_contents)?;
        for line in previous.split(|&byte| byte == b'\n').filter(|line| !line.is_empty()) {
            let key = line.split(|&byte| byte == b'\t').next().unwrap_or_default().to_vec();
            let mut text = line.to_vec();
            text.push(b'\n');
            records.push(Record { key, text });
        }
    }
    records.sort_by(|a, b| a.key.cmp(&b.key).then_with(|| a.text.cmp(&b.text)));
    let bytes: Vec<_> = records.into_iter().flat_map(|record| record.text).collect();
    atomic_file::publish(path, mode, &bytes, b".ctags.XXXXXX")
}
