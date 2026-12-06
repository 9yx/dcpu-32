//! Commit a pending SCCS checkout through the guest POSIX filesystem.
use alloc::{format, vec::Vec};

use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{EINTR, NGROUPS_MAX, getgid, getgroups, isatty, read, unlink};

use super::{edit, history::{self, Edit, NewDelta}, pending, paths, publish_file, same_file, snapshot, Error, NAME};

#[derive(Default)]
struct Options<'a> {
    quiet: bool,
    keep: bool,
    revision: Option<&'a [u8]>,
    comment: Option<&'a [u8]>,
}

pub(super) fn run<'a>(start: &Startup<'a>, args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let mut args = args.peekable();
    let mut options = Options::default();
    while let Some(option) = args.next_if(|arg| arg.starts_with(b"-") && arg.len() > 1) {
        if option == b"--" { break; }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'n' => options.keep = true,
                b's' => options.quiet = true,
                b'y' => { options.comment = Some(rest); break; }
                b'r' => {
                    options.revision = if rest.is_empty() { args.next() } else { Some(rest) };
                    if options.revision.is_none() { return usage(); }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    if args.peek().is_none() { return usage(); }
    let mut failed = false;
    for path in args {
        if let Err(message) = record(start, path, &options) {
            diagnostic(NAME, path, message);
            failed = true;
        }
    }
    i32::from(failed)
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs delta [-ns] [-r sid] [-ycomment] history...");
    2
}

fn record(start: &Startup<'_>, path: &[u8], options: &Options<'_>) -> Result<(), Error> {
    let (archive_path, working_path, _) = paths(path)?;
    edit::locked(&archive_path, || {
        let author = edit::identity()?;
        let timestamp = edit::timestamp(start)?;
        let mut groups = [0; NGROUPS_MAX + 1];
        let count = getgroups(&mut groups[..NGROUPS_MAX]).map_err(|_| b"cannot read group IDs".as_slice())?;
        groups[count] = getgid().map_err(|_| b"cannot read group ID".as_slice())?;
        let editor = Edit { person: &author, groups: &groups[..=count], branch: false };

        let pending_path = edit::auxiliary(&archive_path, b"p.")?;
        let (pending_stat, pending) = snapshot(&pending_path).map_err(|_| b"cannot read checkout reservation".as_slice())?;
        let mut records = pending::records(&pending);
        let checkout = records.next().ok_or(b"missing SCCS checkout reservation".as_slice())??;
        if records.next().is_some() { return Err(b"multiple pending SCCS checkouts are unsupported"); }
        if checkout.author != author { return Err(b"SCCS checkout belongs to another user"); }
        if options.revision.is_some_and(|id| id != checkout.base && id != checkout.next) {
            return Err(b"no SCCS checkout with the requested SID");
        }
        let id = checkout.next;
        let (source_stat, source) = snapshot(&working_path)?;
        let (archive_stat, archive) = snapshot(&archive_path)?;
        let comment = match options.comment {
            Some(comment) => comment.to_vec(),
            None => read_comment()?,
        };
        let update = history::commit(&archive, &checkout.selection, NewDelta {
            id, source: &source, author: &author, timestamp: &timestamp, comment: &comment,
        }, &editor)?;
        if !same_file(&working_path, source_stat) { return Err(b"working file changed during SCCS delta"); }
        if !same_file(&pending_path, pending_stat) { return Err(b"checkout reservation changed during SCCS delta"); }
        publish_file(&archive_path, &update.archive, Some(archive_stat), archive_stat.st_mode & 0o777)?;
        unlink(&pending_path).map_err(|_| b"delta recorded but checkout reservation could not be removed".as_slice())?;
        if !options.keep {
            if !same_file(&working_path, source_stat) { return Err(b"delta recorded but working file changed"); }
            unlink(&working_path).map_err(|_| b"delta recorded but working file could not be removed".as_slice())?;
        }
        if !options.quiet {
            write_all(1, id).and_then(|()| write_all(1, format!("\n{} inserted\n{} deleted\n{} unchanged\n",
                update.inserted, update.deleted, update.unchanged).as_bytes()))
                .map_err(|_| b"cannot report committed SCCS delta".as_slice())?;
        }
        Ok(())
    })
}

fn read_comment() -> Result<Vec<u8>, Error> {
    if isatty(0).unwrap_or(false) {
        write_all(1, b"comments? ").map_err(|_| b"cannot prompt for SCCS comment".as_slice())?;
    }
    let mut result = Vec::new();
    let mut byte = [0];
    loop {
        match read(0, &mut byte) {
            Ok(0) => return Ok(result),
            Ok(_) if byte[0] == b'\n' => {
                if result.iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 == 0 {
                    return Ok(result);
                }
                result.pop();
                result.push(b'\n');
            }
            Ok(_) => result.push(byte[0]),
            Err(EINTR) => (),
            Err(_) => return Err(b"cannot read SCCS comment"),
        }
    }
}
