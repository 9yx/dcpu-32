//! POSIX val command-line and batch adapters for SCCS history inspection.

use dcpu32_programs::io::{input, write_all};

use super::{history, Layout, read_file, snapshot};

const NO_FILE: i32 = 0x80;
const BAD_OPTION: i32 = 0x40;
const CORRUPT: i32 = 0x20;
const UNREADABLE: i32 = 0x10;
const BAD_SID: i32 = 0x08;
const NO_SID: i32 = 0x04;
const TYPE_MISMATCH: i32 = 0x02;
const NAME_MISMATCH: i32 = 0x01;

#[derive(Default)]
struct Options<'a> {
    quiet: bool,
    name: Option<&'a [u8]>,
    sid: Option<&'a [u8]>,
    kind: Option<&'a [u8]>,
}

pub(super) fn run<'a>(layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let mut args = args.peekable();
    if let Some(first) = args.next_if_eq(&b"-".as_slice()) {
        if args.peek().is_none() {
            let Ok(bytes) = input(b"-", read_file) else { return UNREADABLE; };
            return bytes.split_inclusive(|&byte| byte == b'\n').fold(0, |status, line| {
                let line = line.strip_suffix(b"\n").unwrap_or(line);
                let words = line.split(|&byte| matches!(byte, b' ' | b'\t')).filter(|word| !word.is_empty());
                status | command(layout, words, Some(line))
            });
        }
        return command(layout, core::iter::once(first).chain(args), None);
    }
    command(layout, args, None)
}

fn command<'a>(layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>, mut line: Option<&[u8]>) -> i32 {
    let mut args = args.peekable();
    let batch = line.is_some();
    let mut options = Options::default();
    let mut status = 0;
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if option == b"--" { break; }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            let value = match flag {
                b's' => {
                    if options.quiet { status |= BAD_OPTION; }
                    options.quiet = true;
                    continue;
                }
                b'm' => &mut options.name,
                b'r' => &mut options.sid,
                b'y' => &mut options.kind,
                _ => { status |= BAD_OPTION; continue; }
            };
            let argument = if rest.is_empty() { args.next() } else { Some(rest) };
            if value.is_some() || argument.is_none() { status |= BAD_OPTION; }
            *value = argument;
            break;
        }
    }

    if args.peek().is_none() { return status | NO_FILE; }
    for path in args {
        let errors = check(layout, path, &options);
        status |= errors;
        if errors != 0 && !options.quiet {
            if let Some(input) = line.take() {
                let _ = write_all(1, input).and_then(|()| write_all(1, b"\n\n"));
            }
            report(path, errors, batch);
        }
    }
    status
}

fn check(layout: Layout<'_>, path: &[u8], options: &Options<'_>) -> i32 {
    let Ok((path, _, default_module)) = layout.paths(path) else { return UNREADABLE; };
    let Ok((_, archive)) = snapshot(&path) else { return UNREADABLE; };
    if !archive.starts_with(b"\x01h") { return UNREADABLE; }
    let Ok(history) = history::inspect(&archive) else { return CORRUPT; };
    let mut errors = 0;
    if let Some(sid) = options.sid {
        if !history::full_sid(sid) { errors |= BAD_SID; }
        else if !history.contains(sid) { errors |= NO_SID; }
    }
    if options.kind.is_some_and(|kind| kind != history.kind) { errors |= TYPE_MISMATCH; }
    if options.name.is_some_and(|name| name != history.module.unwrap_or(default_module)) { errors |= NAME_MISMATCH; }
    errors
}

fn report(path: &[u8], errors: i32, batch: bool) {
    if batch { let _ = write_all(1, b" "); }
    let _ = write_all(1, path);
    let mut separator = b": ".as_slice();
    for (flag, message) in [
        (UNREADABLE, b"cannot open SCCS file".as_slice()),
        (CORRUPT, b"corrupted SCCS file"),
        (BAD_SID, b"invalid or ambiguous SID"),
        (NO_SID, b"SID does not exist"),
        (TYPE_MISMATCH, b"type mismatch"),
        (NAME_MISMATCH, b"module name mismatch"),
    ] {
        if errors & flag == 0 { continue; }
        let _ = write_all(1, separator).and_then(|()| write_all(1, message));
        separator = b", ";
    }
    let _ = write_all(1, b"\n");
}
