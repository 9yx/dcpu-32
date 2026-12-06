//! Commit a pending SCCS checkout through the guest POSIX filesystem.
use alloc::{format, vec::Vec};

use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{EINTR, NGROUPS_MAX, getgid, getgroups, isatty, read, unlink};

use super::{edit, history::{self, Edit, NewDelta, Notes}, lines::BufferedOutput, mr, pending, Layout, publish_file, render, same_file, snapshot, Error, NAME};

#[derive(Default)]
pub(super) struct Options<'a> {
    pub(super) quiet: bool,
    pub(super) keep: bool,
    pub(super) report: bool,
    pub(super) ignore: Option<&'a [u8]>,
    pub(super) revision: Option<&'a [u8]>,
    pub(super) comment: Option<&'a [u8]>,
    pub(super) requests: Option<&'a [u8]>,
}

pub(super) fn run<'a>(start: &Startup<'a>, layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>) -> i32 {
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
                b'p' => options.report = true,
                b'y' => { options.comment = Some(rest); break; }
                b'r' | b'g' | b'm' => {
                    let value = if rest.is_empty() { args.next() } else { Some(rest) };
                    if value.is_none() { return usage(); }
                    match flag {
                        b'r' => options.revision = value,
                        b'g' => options.ignore = value,
                        _ => options.requests = value,
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    if args.peek().is_none() { return usage(); }
    let mut failed = false;
    for path in args {
        if let Err(message) = record(start, layout, path, &options) {
            diagnostic(NAME, path, message);
            failed = true;
        }
    }
    i32::from(failed)
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs delta [-nps] [-g list] [-m list] [-r sid] [-ycomment] history...");
    2
}

pub(super) fn record(start: &Startup<'_>, layout: Layout<'_>, path: &[u8], options: &Options<'_>) -> Result<Vec<u8>, Error> {
    let (archive_path, working_path, _) = layout.paths(path)?;
    edit::locked(&archive_path, || {
        let author = edit::identity()?;
        let timestamp = edit::timestamp(start)?;
        let mut groups = [0; NGROUPS_MAX + 1];
        let count = getgroups(&mut groups[..NGROUPS_MAX]).map_err(|_| b"cannot read group IDs".as_slice())?;
        groups[count] = getgid().map_err(|_| b"cannot read group ID".as_slice())?;
        let editor = Edit { person: &author, groups: &groups[..=count], branch: false, reserved: &[] };

        let pending_path = edit::auxiliary(&archive_path, b"p.")?;
        let (pending_stat, bytes) = snapshot(&pending_path).map_err(|_| b"cannot read checkout reservation".as_slice())?;
        let records: Vec<_> = pending::records(&bytes).collect::<Result<_, _>>()?;
        let checkout = pick_checkout(&records, &author, options.revision)?;
        let others = || records.iter().filter(|record| !core::ptr::eq(*record, checkout));
        let remaining: Vec<u8> = others().flat_map(|record| record.line.iter().copied()).collect();
        let reserved: Vec<_> = others().map(|record| record.next).collect();
        let id = checkout.next;
        let (source_stat, source) = snapshot(&working_path)?;
        let (archive_stat, archive) = snapshot(&archive_path)?;
        let update = history::commit(&archive, &checkout.selection, NewDelta {
            id, source: &source, author: &author, timestamp: &timestamp,
            ignore: options.ignore, report: options.report, reserved: &reserved,
        }, &editor, |policy| {
            let prompted;
            let list = if options.requests.is_none() && policy.validator.is_some() {
                prompted = read_note(b"MRs? ", b' ')?;
                Some(prompted.as_slice())
            } else {
                options.requests
            };
            let requests = mr::validate(start, &working_path, policy, list)?;
            let comment = match options.comment {
                Some(comment) => comment.to_vec(),
                None => read_note(b"comments? ", b'\n')?,
            };
            Ok(Notes { comment, requests })
        })?;
        if !same_file(&working_path, source_stat) { return Err(b"working file changed during SCCS delta"); }
        if !same_file(&pending_path, pending_stat) { return Err(b"checkout reservation changed during SCCS delta"); }
        publish_file(&archive_path, &update.archive, Some(archive_stat), archive_stat.st_mode & 0o777)?;
        pending::replace(&pending_path, Some(pending_stat), &remaining)
            .map_err(|_| b"delta recorded but checkout reservation could not be removed".as_slice())?;
        if !options.keep {
            if !same_file(&working_path, source_stat) { return Err(b"delta recorded but working file changed"); }
            unlink(&working_path).map_err(|_| b"delta recorded but working file could not be removed".as_slice())?;
        }
        let report_error = |_| b"cannot report committed SCCS delta".as_slice();
        if !options.quiet {
            write_all(1, id).and_then(|()| write_all(1, b"\n")).map_err(report_error)?;
        }
        if let Some(diff) = update.diff {
            let after: Vec<_> = diff.after.split_inclusive(|&byte| byte == b'\n').collect();
            let mut output = BufferedOutput::new(1);
            render::write_normal(&mut output, &diff.before, &after, &diff.changes)
                .and_then(|()| output.flush()).map_err(report_error)?;
        }
        if !options.quiet {
            write_all(1, format!("{} inserted\n{} deleted\n{} unchanged\n",
                update.inserted, update.deleted, update.unchanged).as_bytes()).map_err(report_error)?;
        }
        Ok(id.to_vec())
    })
}

fn pick_checkout<'a, 'b>(
    records: &'a [pending::Checkout<'b>], author: &[u8], requested: Option<&[u8]>,
) -> Result<&'a pending::Checkout<'b>, Error> {
    let owned = records.iter().filter(|record| record.author == author);
    if let Some(id) = requested {
        if let Some(exact) = owned.clone().find(|record| record.next == id) { return Ok(exact); }
    }
    let mut matching = owned.filter(|record| requested.is_none_or(|id| record.base == id));
    let checkout = matching.next().ok_or(b"no matching SCCS checkout belongs to the current user".as_slice())?;
    if matching.next().is_some() { return Err(b"multiple SCCS checkouts match; specify the new SID"); }
    Ok(checkout)
}

fn read_note(prompt: &[u8], continuation: u8) -> Result<Vec<u8>, Error> {
    if isatty(0).unwrap_or(false) {
        write_all(1, prompt).map_err(|_| b"cannot write SCCS prompt".as_slice())?;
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
                result.push(continuation);
            }
            Ok(_) => result.push(byte[0]),
            Err(EINTR) => (),
            Err(_) => return Err(b"cannot read SCCS modification requests or comment"),
        }
    }
}
