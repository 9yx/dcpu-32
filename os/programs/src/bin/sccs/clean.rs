//! Remove working copies whose contents can be recreated from SCCS.
use alloc::vec::Vec;

use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{ENOENT, lstat, stat::{S_IFMT, S_IFREG}, unlink};

use super::{edit, history, pending, same_file, snapshot, split_path, Error, Layout, NAME};

pub(super) fn run<'a>(start: &Startup<'a>, layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let mut args = args.peekable();
    let mut trunk_only = false;
    while let Some(arg) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        match arg {
            b"--" => break,
            b"-b" => trunk_only = true,
            _ => return usage(),
        }
    }
    let directory = args.next().unwrap_or_default();
    if args.next().is_some() { return usage(); }
    let histories = layout.history_directory(directory);
    let histories = if histories.is_empty() { b".".as_slice() } else { &histories };
    let files = match pending::directory_histories(histories) {
        Ok(files) => files,
        Err(message) => { diagnostic(NAME, histories, message); return 1; }
    };
    let mut failed = false;
    for archive in files {
        if let Err(message) = remove(start, &archive, directory, layout.configured, trunk_only) {
            diagnostic(NAME, &archive, message);
            failed = true;
        }
    }
    i32::from(failed)
}

fn remove(start: &Startup<'_>, archive: &[u8], directory: &[u8], configured: bool, trunk_only: bool) -> Result<(), Error> {
    let (_, name) = split_path(archive);
    let module = name.strip_prefix(b"s.").ok_or(b"invalid SCCS history filename".as_slice())?;
    let mut working = Vec::new();
    if !configured && !directory.is_empty() {
        working.extend_from_slice(directory);
        if !directory.ends_with(b"/") { working.push(b'/'); }
    }
    working.extend_from_slice(module);
    match lstat(&working) {
        Ok(info) if info.st_mode & S_IFMT == S_IFREG => (),
        Ok(_) | Err(ENOENT) => return Ok(()),
        Err(_) => return Err(b"cannot stat SCCS working file"),
    }

    edit::locked(archive, || {
        let reservation = edit::auxiliary(archive, b"p.")?;
        let (_, pending) = pending::snapshot_if_present(&reservation)?;
        let mut editing = false;
        for checkout in pending::records(&pending) {
            let checkout = checkout?;
            editing |= !trunk_only || !checkout.is_branch();
        }
        if editing { return Ok(()); }

        let (original, working_bytes) = snapshot(&working)?;
        let (archive_info, archive_bytes) = snapshot(archive)?;
        let absolute = edit::keyword_path(archive)?;
        let keyword_context = history::keywords::Context {
            name, path: &absolute, now: Some(edit::keyword_time(start, Some(original.st_mtim.tv_sec))?),
        };
        if !history::recreates(&archive_bytes, module, &working_bytes, &keyword_context)? { return Ok(()); }
        if !same_file(&working, original) || !same_file(archive, archive_info) {
            return Err(b"SCCS history or working file changed during clean");
        }
        unlink(&working).map_err(|_| b"cannot remove SCCS working file".as_slice())
    })
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs clean [-b] [directory]");
    2
}
