//! Commit a pending SCCS checkout through the guest POSIX filesystem.
use alloc::{format, vec::Vec};

use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{EINTR, NGROUPS_MAX, getgid, getgroups, isatty, read, unlink};

use super::{edit, interrupt, history::{self, Edit, NewDelta, Notes}, lines::BufferedOutput, mr, pending, Layout, publish_file, render, same_file, snapshot, Error, NAME};

#[derive(Default)]
pub(super) struct Options<'a> {
    pub(super) quiet: bool,
    pub(super) keep: bool,
    pub(super) report: bool,
    pub(super) ignore: Option<&'a [u8]>,
    pub(super) revision: Option<&'a [u8]>,
    pub(super) comment: Option<&'a [u8]>,
    pub(super) requests: Option<&'a [u8]>,
    pub(super) stdin_paths: bool,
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
    let paths: Vec<_> = args.collect();
    if paths.is_empty() { return usage(); }
    options.stdin_paths = paths == [b"-".as_slice()];
    if options.stdin_paths && options.comment.is_none() {
        diagnostic(NAME, b"-", b"SCCS delta requires -y when reading history names from stdin");
        return 2;
    }
    if let Err(message) = interrupt::install() {
        diagnostic(NAME, b"", message);
        return 1;
    }
    let mut validator_failed = false;
    let status = pending::visit(layout, &paths, |layout, path, _| {
        if validator_failed || interrupt::check().is_err() { return Ok(()); }
        record(start, layout, path, &options).map(|_| ()).inspect_err(|&error| {
            validator_failed = error == mr::VALIDATION_FAILED;
        })
    });
    interrupt::status(status)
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
        let (archive_stat, archive) = snapshot(&archive_path)?;
        let checkout = pick_checkout(&records, &author, options.revision, &archive)?;
        let others = || records.iter().filter(|record| !core::ptr::eq(*record, checkout));
        let remaining: Vec<u8> = others().flat_map(|record| record.line.iter().copied()).collect();
        let reserved: Vec<_> = others().map(|record| record.next).collect();
        let id = checkout.next;
        let (source_stat, source) = snapshot(&working_path)?;
        let update = history::commit(&archive, &checkout.selection, NewDelta {
            id, source: &source, author: &author, timestamp: &timestamp,
            ignore: options.ignore, report: options.report, reserved: &reserved,
        }, &editor, |policy| {
            let prompted;
            let list = if options.requests.is_none() && policy.validator.is_some() {
                if options.stdin_paths { return Err(b"SCCS delta requires -m when reading history names from stdin".as_slice()); }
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
        interrupt::protected(|| {
            interrupt::check()?;
            if !same_file(&working_path, source_stat) { return Err(b"working file changed during SCCS delta"); }
            if !same_file(&pending_path, pending_stat) { return Err(b"checkout reservation changed during SCCS delta"); }
            publish_file(&archive_path, &update.archive, Some(archive_stat), archive_stat.st_mode & 0o777)?;
            pending::replace(&pending_path, Some(pending_stat), &remaining)
                .map_err(|_| b"delta recorded but checkout reservation could not be removed".as_slice())?;
            if !options.keep {
                if !same_file(&working_path, source_stat) { return Err(b"delta recorded but working file changed"); }
                unlink(&working_path).map_err(|_| b"delta recorded but working file could not be removed".as_slice())?;
            }
            Ok(())
        })?;
        interrupt::check()?;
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
    records: &'a [pending::Checkout<'b>], author: &[u8], requested: Option<&[u8]>, archive: &[u8],
) -> Result<&'a pending::Checkout<'b>, Error> {
    let owned = records.iter().filter(|record| record.author == author);
    let matches: Vec<_> = if let Some(requested) = requested {
        let (prefix, count) = history::sid(requested).map_err(|_| b"invalid SCCS checkout SID".as_slice())?;
        let mut matches: Vec<_> = owned.clone().filter(|record| history::same_sid(record.next, requested)).collect();
        if matches.is_empty() {
            matches.extend(owned.clone().filter(|record| history::same_sid(record.base, requested)));
        }
        if matches.is_empty() {
            let has_prefix = |id| history::sid(id).is_ok_and(|(sid, fields)| fields >= count && sid[..count] == prefix[..count]);
            matches.extend(owned.clone().filter(|record| has_prefix(record.base) || has_prefix(record.next)));
        }
        if matches.is_empty() && count == 1 {
            if let Some(release) = history::nearest_trunk_release(archive, prefix[0])? {
                let base_release = |record: &pending::Checkout<'_>| history::sid(record.base).ok().map(|(sid, _)| sid[0]);
                matches.extend(owned.filter(|record| base_release(record).is_some_and(|base| base <= prefix[0])));
                if let [checkout] = matches.as_slice() {
                    if base_release(checkout) != Some(release) { matches.clear(); }
                }
            }
        }
        matches
    } else {
        owned.collect()
    };
    match matches.as_slice() {
        [checkout] => Ok(*checkout),
        [] => Err(b"no matching SCCS checkout belongs to the current user"),
        _ => Err(b"multiple SCCS checkouts match; specify the new SID"),
    }
}

fn read_note(prompt: &[u8], continuation: u8) -> Result<Vec<u8>, Error> {
    if isatty(0).unwrap_or(false) {
        write_all(1, prompt).map_err(|_| b"cannot write SCCS prompt".as_slice())?;
    }
    interrupt::input(|mask| {
        let mut result = Vec::new();
        let mut byte = [0];
        loop {
            interrupt::wait_input(mask)?;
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
    })
}
