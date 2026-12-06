#![no_std]
#![no_main]

extern crate alloc;

#[path = "sccs/admin.rs"]
mod admin;
#[path = "diff/changes.rs"]
mod changes;
#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;
#[path = "diff/render.rs"]
#[allow(dead_code)]
mod render;
#[path = "sccs/delta.rs"]
mod delta;
#[path = "sccs/edit.rs"]
mod edit;
#[path = "sccs/prs.rs"]
mod prs;
#[path = "sccs/rmdel.rs"]
mod rmdel;
#[path = "sccs/pending.rs"]
mod pending;
#[path = "sccs/val.rs"]
mod val;
#[path = "sccs/mr.rs"]
mod mr;
#[path = "sccs/history.rs"]
mod history;
#[path = "common/uu.rs"]
#[allow(dead_code)]
mod uu;

use alloc::vec::Vec;
use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{ENOENT, NGROUPS_MAX, close, fchmod, getgid, getgroups, link, lstat, read, rename, unlink};
use dcpu32_user::{stat::{S_IFMT, S_IFREG, Stat}, temporary::mkstemp};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"sccs";
type Error = &'static [u8];

#[derive(Default)]
struct Options<'a> {
    stdout: bool,
    quiet: bool,
    raw: bool,
    edit: bool,
    branch: bool,
    selection: history::Selection<'a>,
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    match args.next() {
        Some(b"get") => run_get(start, args),
        Some(b"admin") => admin::run(start, args),
        Some(b"delta") => delta::run(start, args),
        Some(b"prs") => prs::run(args),
        Some(b"rmdel") => rmdel::run(args),
        Some(b"sact") => pending::sact(args),
        Some(b"unget") => pending::unget(args),
        Some(b"val") => val::run(args),
        _ => {
            diagnostic(NAME, b"", b"usage: sccs {admin|delta|get|prs|rmdel|sact|unget|val} ...");
            2
        }
    }
}

fn run_get<'a>(start: &Startup<'a>, args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let mut args = args.peekable();
    let mut options = Options::default();
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if option == b"--" { break; }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'p' => options.stdout = true,
                b's' => options.quiet = true,
                b'k' => options.raw = true,
                b'e' => options.edit = true,
                b'b' => options.branch = true,
                b'r' | b'i' | b'x' => {
                    let Some(value) = (if rest.is_empty() { args.next() } else { Some(rest) }) else {
                        return usage();
                    };
                    let selection = &mut options.selection;
                    match flag {
                        b'i' => selection.include = Some(value),
                        b'x' => selection.exclude = Some(value),
                        _ => selection.revision = Some(value),
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    if args.peek().is_none() { return usage(); }
    let mut failed = false;
    for name in args {
        if let Err(message) = get(start, name, &options) {
            diagnostic(NAME, name, message);
            failed = true;
        }
    }
    i32::from(failed)
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs get [-bekps] [-r sid] [-i list] [-x list] file...");
    2
}

fn get(start: &Startup<'_>, path: &[u8], options: &Options<'_>) -> Result<(), Error> {
    let (history_path, working_path, module) = paths(path)?;
    retrieve(start, &history_path, &working_path, module, options)
}

fn paths(path: &[u8]) -> Result<(Vec<u8>, Vec<u8>, &[u8]), Error> {
    let (_, name) = split_path(path);
    let (history_path, working_path, module) = if let Some(module) = name.strip_prefix(b"s.") {
        (path.to_vec(), module.to_vec(), module)
    } else {
        (history_path(path), path.to_vec(), name)
    };
    if module.is_empty() || matches!(module, b"." | b"..") { return Err(b"invalid file name"); }
    Ok((history_path, working_path, module))
}

fn retrieve(start: &Startup<'_>, history_path: &[u8], working_path: &[u8], module: &[u8], options: &Options<'_>) -> Result<(), Error> {
    let retrieve = |context: Option<&history::Edit<'_>>, pending: Option<(&[u8], Option<Stat>, &[u8])>| {
        let archive = input(&history_path, read_file).map_err(|_| b"cannot read SCCS history".as_slice())?;
        let revision = history::decode(&archive, &options.selection, module, !(options.raw || options.edit), context)?;
        let output = || {
            if options.stdout {
                write_all(1, &revision.text).map_err(|_| b"cannot write revision to stdout".as_slice())
            } else {
                let original = working_file(&working_path)?;
                let mode = if options.raw || options.edit { 0o644 } else { 0o444 };
                publish_file(&working_path, &revision.text, original, mode)
            }
        };
        if let (Some(edit), Some((path, original, bytes))) = (context, pending) {
            edit::reserve(path, original, bytes, &revision, &options.selection, edit.person, &edit::timestamp(start)?, output)?;
        } else {
            output()?;
        }
        if !options.quiet {
            let fd = if options.stdout { 2 } else { 1 };
            write_all(fd, revision.id).and_then(|()| write_all(fd, b"\n")).map_err(|_| b"cannot write revision ID".as_slice())?;
            if let Some(next) = revision.next {
                write_all(fd, b"new delta ").and_then(|()| write_all(fd, &next)).and_then(|()| write_all(fd, b"\n"))
                    .map_err(|_| b"cannot write next revision ID".as_slice())?;
            }
        }
        Ok(())
    };
    if options.edit {
        let author = edit::identity()?;
        let mut groups = [0; NGROUPS_MAX + 1];
        let count = getgroups(&mut groups[..NGROUPS_MAX]).map_err(|_| b"cannot read group IDs".as_slice())?;
        groups[count] = getgid().map_err(|_| b"cannot read group ID".as_slice())?;
        edit::locked(&history_path, || {
            let path = edit::auxiliary(history_path, b"p.")?;
            let (original, bytes) = pending::snapshot_if_present(&path)?;
            let reservations = pending::records(&bytes).map(|record| record.map(|record| (record.base, record.next)))
                .collect::<Result<Vec<_>, _>>()?;
            let context = history::Edit { person: &author, groups: &groups[..=count], branch: options.branch, reserved: &reservations };
            retrieve(Some(&context), Some((&path, original, &bytes)))
        })
    } else {
        retrieve(None, None)
    }
}

fn read_file(fd: i32) -> Result<Vec<u8>, u32> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        match read(fd, &mut buffer) {
            Ok(0) => return Ok(bytes),
            Ok(count) => {
                bytes.try_reserve(count).map_err(|_| dcpu32_user::ENOMEM)?;
                bytes.extend_from_slice(&buffer[..count]);
            }
            Err(dcpu32_user::EINTR) => (),
            Err(error) => return Err(error),
        }
    }
}

fn working_file(path: &[u8]) -> Result<Option<Stat>, Error> {
    match lstat(path) {
        Ok(info) if info.st_mode & S_IFMT == S_IFREG && info.st_mode & 0o222 == 0 => Ok(Some(info)),
        Ok(_) => Err(b"refusing to replace a writable or non-regular file"),
        Err(ENOENT) => Ok(None),
        Err(_) => Err(b"cannot stat working file"),
    }
}

fn publish_file(path: &[u8], text: &[u8], original: Option<Stat>, mode: u32) -> Result<(), Error> {
    let (parent, _) = split_path(path);
    let mut temporary = joined(parent, b".sccs-XXXXXX");
    let fd = mkstemp(&mut temporary).map_err(|_| b"cannot create working file".as_slice())?;
    let prepared = write_all(fd, text).and_then(|()| fchmod(fd, mode));
    let closed = close(fd);
    let result = prepared.and(closed).map_err(|_| b"cannot prepare working file".as_slice()).and_then(|()| {
        if let Some(before) = original {
            if !same_file(path, before) { return Err(b"file changed before SCCS publication"); }
            rename(&temporary, path).map_err(|_| b"cannot replace working file".as_slice())
        } else {
            link(&temporary, path).map_err(|_| b"cannot install working file".as_slice())
        }
    });
    let _ = unlink(&temporary);
    result
}

fn same_file(path: &[u8], before: Stat) -> bool {
    lstat(path).is_ok_and(|after| {
        (before.st_dev, before.st_ino, before.st_mode, before.st_size, before.st_mtim, before.st_ctim)
            == (after.st_dev, after.st_ino, after.st_mode, after.st_size, after.st_mtim, after.st_ctim)
    })
}

fn snapshot(path: &[u8]) -> Result<(Stat, Vec<u8>), Error> {
    let info = lstat(path).map_err(|_| b"cannot stat SCCS file".as_slice())?;
    if info.st_mode & S_IFMT != S_IFREG { return Err(b"SCCS operation requires regular files"); }
    let bytes = input(path, read_file).map_err(|_| b"cannot read SCCS file".as_slice())?;
    if !same_file(path, info) { return Err(b"SCCS file changed while reading"); }
    Ok((info, bytes))
}

fn history_path(path: &[u8]) -> Vec<u8> {
    let (parent, name) = split_path(path);
    if name.starts_with(b"s.") { return path.to_vec(); }
    let mut history = joined(parent, b"SCCS/s.");
    history.extend_from_slice(name);
    history
}

fn split_path(path: &[u8]) -> (&[u8], &[u8]) {
    path.split_at(path.iter().rposition(|&byte| byte == b'/').map_or(0, |index| index + 1))
}

fn joined(parent: &[u8], name: &[u8]) -> Vec<u8> {
    let mut path = parent.to_vec();
    path.extend_from_slice(name);
    path
}
