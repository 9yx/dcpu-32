//! Read checkout reservations for SCCS info, tell, and check.
use alloc::vec::Vec;

use dcpu32_programs::io::{diagnostic, write_all};

use super::{edit, pending, split_path, Error, Layout, NAME};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Info,
    Tell,
    Check,
}

#[derive(Default)]
struct Filters<'a> {
    trunk: bool,
    author: Option<&'a [u8]>,
}

pub(super) fn run<'a>(
    layout: Layout<'_>, mode: Mode, args: impl Iterator<Item = &'a [u8]>,
) -> i32 {
    let mut args = args.peekable();
    let mut filters = Filters::default();
    let mut current_user = false;
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if option == b"--" { break; }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'b' => filters.trunk = true,
                b'U' if filters.author.is_none() && !current_user => current_user = true,
                b'u' if filters.author.is_none() && !current_user => {
                    let Some(author) = (if rest.is_empty() { args.next() } else { Some(rest) }) else { return usage(); };
                    if author.is_empty() { return usage(); }
                    filters.author = Some(author);
                    break;
                }
                _ => return usage(),
            }
        }
    }

    let directory = args.next().unwrap_or_default();
    if args.next().is_some() { return usage(); }
    let author;
    if current_user {
        author = match edit::identity() {
            Ok(author) => author,
            Err(message) => { diagnostic(NAME, b"", message); return 1; }
        };
        filters.author = Some(&author);
    }
    let history = layout.history_directory(directory);
    let history = if history.is_empty() { b".".as_slice() } else { &history };
    let files = match pending::directory_histories(history) {
        Ok(files) => files,
        Err(message) => { diagnostic(NAME, history, message); return 1; }
    };
    let mut found = false;
    let mut failed = false;
    for file in files {
        match scan(&file, mode, &filters) {
            Ok(matches) => found |= matches,
            Err(message) => {
                diagnostic(NAME, &file, message);
                failed = true;
            }
        }
    }
    if !found && !failed && mode == Mode::Info && print_empty(&filters).is_err() {
        diagnostic(NAME, b"", b"cannot write checkout information");
        failed = true;
    }
    i32::from(failed || (mode == Mode::Check && found))
}

fn scan(path: &[u8], mode: Mode, filters: &Filters<'_>) -> Result<bool, Error> {
    let (_, name) = split_path(path);
    let name = name.strip_prefix(b"s.").ok_or(b"invalid SCCS history filename".as_slice())?;
    let reservation = edit::auxiliary(path, b"p.")?;
    let (_, bytes) = pending::snapshot_if_present(&reservation)?;
    let records = pending::records(&bytes).collect::<Result<Vec<_>, _>>()?;
    let mut found = false;
    for checkout in records {
        let branch = checkout.next.iter().filter(|&&byte| byte == b'.').count() > 1;
        if (filters.trunk && branch) || filters.author.is_some_and(|author| author != checkout.author) { continue; }
        found = true;
        if mode == Mode::Tell {
            print(&[name, b"\n"])?;
            break;
        }
        let indent = 12usize.saturating_sub(name.len());
        print(&[&b"            "[..indent], name, b": being edited: ", checkout.line])?;
    }
    Ok(found)
}

fn print_empty(filters: &Filters<'_>) -> Result<(), Error> {
    print(&[b"Nothing being edited"])?;
    if filters.trunk { print(&[b" (on trunk)"])?; }
    if let Some(author) = filters.author { print(&[b" by ", author])?; }
    print(&[b"\n"])
}

fn print(parts: &[&[u8]]) -> Result<(), Error> {
    parts.iter().try_for_each(|part| write_all(1, part)).map_err(|_| b"cannot write checkout information".as_slice())
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs {info|tell|check} [-b] [-u user | -U] [directory]");
    2
}
