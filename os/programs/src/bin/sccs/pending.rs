//! Inspect and cancel SCCS checkout reservations.
use alloc::vec::Vec;

use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{
    ENOENT, O_CLOEXEC, O_DIRECTORY, O_RDONLY, R_OK, access, close,
    dirent::DirEntry, lstat, open, read_dir, stat, stat::{S_IFMT, S_IFREG, Stat}, unlink,
};

use super::{edit, history::{self, Selection, full_sid}, joined, Layout, publish_file, read_file, same_file, snapshot, split_path, Error, NAME};

pub(super) struct Checkout<'a> {
    pub base: &'a [u8],
    pub next: &'a [u8],
    pub author: &'a [u8],
    pub selection: Selection<'a>,
    date: &'a [u8],
    time: &'a [u8],
    pub line: &'a [u8],
}

impl Checkout<'_> {
    pub fn is_branch(&self) -> bool {
        self.next.iter().filter(|&&byte| byte == b'.').count() > 1
    }
}

pub(super) fn records(bytes: &[u8]) -> impl Iterator<Item = Result<Checkout<'_>, Error>> {
    bytes.split_inclusive(|&byte| byte == b'\n').map(parse)
}

pub(super) fn snapshot_if_present(path: &[u8]) -> Result<(Option<Stat>, Vec<u8>), Error> {
    match lstat(path) {
        Err(ENOENT) => Ok((None, Vec::new())),
        Err(_) => Err(b"cannot stat SCCS checkout reservations"),
        Ok(_) => snapshot(path).map(|(original, bytes)| (Some(original), bytes)),
    }
}

pub(super) fn replace(path: &[u8], original: Option<Stat>, bytes: &[u8]) -> Result<(), Error> {
    if bytes.is_empty() {
        let Some(original) = original else { return Ok(()); };
        if !same_file(path, original) { return Err(b"SCCS checkout reservations changed"); }
        return unlink(path).map_err(|_| b"cannot remove SCCS checkout reservations".as_slice());
    }
    let mode = original.map_or(0o644, |info| info.st_mode & 0o777);
    publish_file(path, bytes, original, mode)
}

pub(super) fn replace_then(
    path: &[u8], original: Option<Stat>, before: &[u8], after: &[u8],
    action: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    replace(path, original, after)?;
    let Err(error) = action() else { return Ok(()); };
    let (current, actual) = snapshot_if_present(path)
        .map_err(|_| b"cannot read SCCS reservations for rollback".as_slice())?;
    if actual != after || current.is_none() != after.is_empty() {
        return Err(b"SCCS checkout reservations changed before rollback");
    }
    let restored = if let Some(original) = original {
        publish_file(path, before, current, original.st_mode & 0o777)
    } else {
        replace(path, current, b"")
    };
    restored.map_err(|_| b"cannot roll back SCCS checkout reservations".as_slice())?;
    Err(error)
}

fn parse(line: &[u8]) -> Result<Checkout<'_>, Error> {
    const INVALID: Error = b"invalid SCCS checkout reservation";
    let contents = line.strip_suffix(b"\n").ok_or(INVALID)?;
    if contents.contains(&0) { return Err(INVALID); }
    let mut fields = contents.split(|byte| matches!(byte, b' ' | b'\t')).filter(|field| !field.is_empty());
    let base = fields.next().filter(|id| full_sid(id)).ok_or(INVALID)?;
    let next = fields.next().filter(|id| full_sid(id)).ok_or(INVALID)?;
    let author = fields.next().ok_or(INVALID)?;
    let date = fields.next().ok_or(INVALID)?;
    let time = fields.next().ok_or(INVALID)?;
    let mut selection = Selection { revision: Some(base), ..Selection::default() };
    for field in fields {
        match field {
            [b'-', b'i', list @ ..] if !list.is_empty() => selection.include = Some(list),
            [b'-', b'x', list @ ..] if !list.is_empty() => selection.exclude = Some(list),
            _ => return Err(INVALID),
        }
    }
    Ok(Checkout { base, next, author, date, time, selection, line })
}

pub(super) fn sact<'a>(layout: Layout<'_>, mut args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let first = args.next();
    let end_options = first == Some(b"--".as_slice());
    let paths = if end_options {
        args.collect::<Vec<_>>()
    } else {
        first.into_iter().chain(args).collect()
    };
    if paths.is_empty() || (!end_options && paths.iter().any(|path| path.starts_with(b"-") && path.len() > 1)) {
        return usage(b"usage: sccs sact file...");
    }
    visit(layout, &paths, list)
}

pub(super) fn unget<'a>(layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>) -> i32 {
    const USAGE: &[u8] = b"usage: sccs unget [-ns] [-r sid] file...";
    let mut args = args.peekable();
    let mut quiet = false;
    let mut keep = false;
    let mut requested = None;
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if option == b"--" { break; }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'n' => keep = true,
                b's' => quiet = true,
                b'r' => {
                    requested = if rest.is_empty() { args.next() } else { Some(rest) };
                    if requested.is_none_or(|sid| !full_sid(sid)) { return usage(USAGE); }
                    break;
                }
                _ => return usage(USAGE),
            }
        }
    }
    let paths: Vec<_> = args.collect();
    if paths.is_empty() { return usage(USAGE); }
    let author = match edit::identity() {
        Ok(author) => author,
        Err(message) => {
            diagnostic(NAME, b"", message);
            return 1;
        }
    };
    visit(layout, &paths, |layout, path, heading| {
        let cancelled = cancel(layout, path, &author, requested, keep)?;
        if !quiet {
            if heading { print(&[b"\n", path, b":\n"])?; }
            print(&[&cancelled, b"\n"])?;
        }
        Ok(())
    })
}

pub(super) fn unedit<'a>(start: &Startup<'a>, layout: Layout<'_>, mut args: impl Iterator<Item = &'a [u8]>) -> i32 {
    const USAGE: &[u8] = b"usage: sccs unedit file...";
    let first = args.next();
    let files: Vec<_> = if first == Some(b"--".as_slice()) {
        args.collect()
    } else {
        let files: Vec<_> = first.into_iter().chain(args).collect();
        if files.iter().any(|file| file.starts_with(b"-") && file.len() > 1) { return usage(USAGE); }
        files
    };
    if files.is_empty() { return usage(USAGE); }
    let author = match edit::identity() {
        Ok(author) => author,
        Err(message) => { diagnostic(NAME, b"", message); return 1; }
    };
    visit(layout, &files, |layout, file, _| restore(start, layout, file, &author))
}

fn restore(start: &Startup<'_>, layout: Layout<'_>, path: &[u8], author: &[u8]) -> Result<(), Error> {
    let (history, working, module) = layout.paths(path)?;
    edit::locked(&history, || {
        let pending = edit::auxiliary(&history, b"p.")?;
        let (original, reservations) = snapshot_if_present(&pending)?;
        let mut remaining = Vec::new();
        for checkout in records(&reservations) {
            let checkout = checkout?;
            if checkout.author != author { remaining.extend_from_slice(checkout.line); }
        }
        if remaining.len() == reservations.len() {
            return Err(b"no SCCS checkout belongs to the current user");
        }

        let (_, archive) = snapshot(&history)?;
        let absolute = edit::keyword_path(&history)?;
        let keyword_context = history::keywords::Context {
            name: split_path(&history).1, path: &absolute, now: Some(edit::keyword_time(start, None)?),
        };
        let revision = history::decode(
            &archive, &Selection::default(), module, history::Keywords::Expand(&keyword_context), None,
        )?;
        let working_info = match lstat(&working) {
            Ok(info) if info.st_mode & S_IFMT == S_IFREG => Some(info),
            Ok(_) => return Err(b"refusing to replace a non-regular SCCS working file"),
            Err(ENOENT) => None,
            Err(_) => return Err(b"cannot stat SCCS working file"),
        };
        replace_then(&pending, original, &reservations, &remaining, || {
            publish_file(&working, &revision.text, working_info, 0o444)
        })?;
        print(&[revision.id, b"\n"])
    })
}

fn usage(message: &[u8]) -> i32 {
    diagnostic(NAME, b"", message);
    2
}

fn print(parts: &[&[u8]]) -> Result<(), Error> {
    parts.iter().try_for_each(|part| write_all(1, part)).map_err(|_| b"cannot write checkout information".as_slice())
}

fn list(layout: Layout<'_>, path: &[u8], heading: bool) -> Result<(), Error> {
    let (history, _, _) = layout.paths(path)?;
    access(&history, R_OK).map_err(|_| b"cannot read SCCS history".as_slice())?;
    let pending = edit::auxiliary(&history, b"p.")?;
    let (_, bytes) = snapshot_if_present(&pending)?;
    let checkouts: Vec<_> = records(&bytes).collect::<Result<_, _>>()?;
    if heading && !checkouts.is_empty() { print(&[b"\n", path, b":\n"])?; }
    for checkout in checkouts {
        print(&[checkout.base, b" ", checkout.next, b" ", checkout.author, b" ", checkout.date, b" ", checkout.time, b"\n"])?;
    }
    Ok(())
}

fn cancel(layout: Layout<'_>, path: &[u8], author: &[u8], requested: Option<&[u8]>, keep: bool) -> Result<Vec<u8>, Error> {
    let (history, working, _) = layout.paths(path)?;
    access(&history, R_OK).map_err(|_| b"cannot read SCCS history".as_slice())?;
    edit::locked(&history, || {
        let pending = edit::auxiliary(&history, b"p.")?;
        let (original, bytes) = snapshot(&pending).map_err(|_| b"cannot read checkout reservation".as_slice())?;
        let mut remaining = Vec::new();
        let mut cancelled = None;
        for checkout in records(&bytes) {
            let checkout = checkout?;
            if checkout.author == author && requested.is_none_or(|sid| sid == checkout.next) {
                if cancelled.replace(checkout.next.to_vec()).is_some() { return Err(b"multiple matching SCCS checkouts; specify the new SID"); }
            } else {
                remaining.extend_from_slice(checkout.line);
            }
        }
        let cancelled = cancelled.ok_or(b"no matching SCCS checkout belongs to the current user".as_slice())?;
        let working_info = if keep {
            None
        } else {
            match lstat(&working) {
                Ok(info) if info.st_mode & S_IFMT == S_IFREG => Some(info),
                Ok(_) => return Err(b"refusing to remove a non-regular SCCS working file"),
                Err(ENOENT) => None,
                Err(_) => return Err(b"cannot stat SCCS working file"),
            }
        };
        replace(&pending, Some(original), &remaining)?;
        if let Some(info) = working_info {
            if !same_file(&working, info) { return Err(b"checkout cancelled but working file changed"); }
            unlink(&working).map_err(|_| b"checkout cancelled but working file could not be removed".as_slice())?;
        }
        Ok(cancelled)
    })
}

pub(super) fn visit(
    layout: Layout<'_>, paths: &[&[u8]], mut action: impl FnMut(Layout<'_>, &[u8], bool) -> Result<(), Error>,
) -> i32 {
    let mut failed = false;
    let mut invoke = |layout, path: &[u8], heading: bool| {
        if let Err(message) = action(layout, path, heading) {
            diagnostic(NAME, path, message);
            true
        } else {
            false
        }
    };
    if paths == [b"-".as_slice()] {
        let bytes = match input(b"-", read_file) {
            Ok(bytes) => bytes,
            Err(_) => {
                diagnostic(NAME, b"-", b"cannot read SCCS history names");
                return 1;
            }
        };
        for path in bytes.split(|&byte| byte == b'\n').filter(|path| !path.is_empty()) {
            let rooted = layout.rooted(path);
            if readable_history(&rooted) { failed |= invoke(Layout::DEFAULT, &rooted, true); }
        }
    } else {
        for &path in paths {
            let rooted = layout.rooted(path);
            if super::layout::is_directory(&rooted) {
                match directory_histories(&rooted) {
                    Ok(histories) => {
                        for path in histories { failed |= invoke(Layout::DEFAULT, &path, true); }
                    }
                    Err(message) => {
                        diagnostic(NAME, path, message);
                        failed = true;
                    }
                }
            } else {
                failed |= invoke(layout, path, paths.len() > 1);
            }
        }
    }
    i32::from(failed)
}

fn readable_history(path: &[u8]) -> bool {
    let (_, name) = split_path(path);
    name.starts_with(b"s.") && name.len() > 2
        && stat(path).is_ok_and(|info| info.st_mode & S_IFMT == S_IFREG) && access(path, R_OK).is_ok()
}

pub(super) fn directory_histories(path: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let fd = open(path, O_RDONLY | O_DIRECTORY | O_CLOEXEC).map_err(|_| b"cannot open SCCS directory".as_slice())?;
    let result = (|| {
        let parent = if path.ends_with(b"/") { path.to_vec() } else { joined(path, b"/") };
        let mut batch = [DirEntry::EMPTY; 4];
        let mut histories = Vec::new();
        loop {
            let count = read_dir(fd, &mut batch, 0).map_err(|_| b"cannot read SCCS directory".as_slice())?;
            if count == 0 { break; }
            for entry in &batch[..count] {
                let name = entry.name();
                if name.starts_with(b"s.") && !name.contains(&b'/') {
                    let path = joined(&parent, name);
                    if readable_history(&path) { histories.push(path); }
                }
            }
        }
        histories.sort_unstable();
        Ok(histories)
    })();
    let closed = close(fd).map_err(|_| b"cannot close SCCS directory".as_slice());
    result.and_then(|histories| closed.map(|()| histories))
}
