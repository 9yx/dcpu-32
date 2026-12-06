//! POSIX adapter for removing a terminal SCCS delta or reopening it for edits.
use alloc::vec::Vec;

use dcpu32_programs::{io::{diagnostic, number, write_all}, startup::Startup};
use dcpu32_user::{NGROUPS_MAX, getgid, getgroups, getuid, stat};

use super::{edit, history, Layout, pending, publish_file, snapshot, split_path, working_file, Error, NAME};

pub(super) fn run<'a>(
    start: &Startup<'a>, layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>, fix: bool,
) -> i32 {
    let mut args = args.peekable();
    let mut revision = None;
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if option == b"--" { break; }
        let Some(value) = option.strip_prefix(b"-r").filter(|_| revision.is_none()) else { return usage(fix); };
        revision = if value.is_empty() { args.next() } else { Some(value) };
        if revision.is_none_or(|value| !history::full_sid(value)) { return usage(fix); }
    }
    let Some(revision) = revision else { return usage(fix); };
    let files: Vec<_> = args.collect();
    if files.is_empty() { return usage(fix); }
    let uid = match getuid() {
        Ok(uid) => uid,
        Err(_) => {
            diagnostic(NAME, b"", b"cannot read user ID");
            return 1;
        }
    };
    let author = match edit::identity() {
        Ok(author) => author,
        Err(message) => {
            diagnostic(NAME, b"", message);
            return 1;
        }
    };
    pending::visit(layout, &files, |layout, path, _| remove(layout, path, revision, uid, &author, fix.then_some(start)))
}

fn usage(fix: bool) -> i32 {
    diagnostic(NAME, b"", if fix { b"usage: sccs fix -r SID history..." } else { b"usage: sccs rmdel -r SID history..." });
    2
}

fn remove(
    layout: Layout<'_>, path: &[u8], revision: &[u8], uid: u32, author: &[u8], fix: Option<&Startup<'_>>,
) -> Result<(), Error> {
    let (path, working, module) = layout.paths(path)?;
    edit::locked(&path, || {
        let reservation = edit::auxiliary(&path, b"p.")?;
        let (pending_info, reservations) = pending::snapshot_if_present(&reservation)?;
        let matches = |id| history::same_sid(id, revision);
        let mut reserved = Vec::new();
        for checkout in pending::records(&reservations) {
            let checkout = checkout?;
            let references = [checkout.selection.include, checkout.selection.exclude].into_iter().flatten()
                .flat_map(|list| list.split(|&byte| matches!(byte, b',' | b'-')));
            if matches(checkout.base) || matches(checkout.next) || references.into_iter().any(matches) {
                return Err(b"SCCS revision is checked out");
            }
            reserved.push((checkout.base, checkout.next));
        }
        let (original, archive) = snapshot(&path)?;
        let (directory, _) = split_path(&path);
        let owns_directory = stat(if directory.is_empty() { b"." } else { directory })
            .is_ok_and(|info| info.st_uid == uid);
        let updated = history::remove_delta(&archive, revision, |creator| {
            creator == author || original.st_uid == uid || owns_directory
        })?;
        let mode = original.st_mode & 0o777;
        let Some(start) = fix else {
            return publish_file(&path, &updated.archive, Some(original), mode);
        };

        let selected = history::Selection { revision: Some(revision), ..history::Selection::default() };
        let removed = history::decode(&archive, &selected, module, history::Keywords::Raw, None)?;
        let working_info = working_file(&working)?;
        let install = || {
            publish_file(&path, &updated.archive, Some(original), mode)?;
            if let Err(error) = publish_file(&working, &removed.text, working_info, 0o644) {
                let (published, current) = snapshot(&path)?;
                if current != updated.archive || publish_file(&path, &archive, Some(published), mode).is_err() {
                    return Err(b"cannot restore SCCS history after failed fix".as_slice());
                }
                return Err(error);
            }
            Ok(())
        };

        let selection = history::Selection::default();
        let base = if updated.has_live_revisions {
            let mut groups = [0; NGROUPS_MAX + 1];
            let count = getgroups(&mut groups[..NGROUPS_MAX]).map_err(|_| b"cannot read group IDs".as_slice())?;
            groups[count] = getgid().map_err(|_| b"cannot read group ID".as_slice())?;
            let context = history::Edit { person: author, groups: &groups[..=count], branch: false, reserved: &reserved };
            let base = history::decode(&updated.archive, &selection, module, history::Keywords::Raw, Some(&context))?;
            edit::reserve(&reservation, pending_info, &reservations, &base, &selection, author, &edit::timestamp(start)?, install)?;
            Some(base)
        } else {
            install()?;
            None
        };

        let mut digits = [0; 20];
        let lines = removed.text.iter().filter(|&&byte| byte == b'\n').count();
        let mut report = || {
            write_all(1, removed.id)?;
            write_all(1, b"\n")?;
            write_all(1, number(lines as u64, &mut digits))?;
            write_all(1, b" lines\n")?;
            if let Some(base) = &base {
                write_all(1, base.id)?;
                write_all(1, b"\nnew delta ")?;
                write_all(1, base.next.as_deref().unwrap_or_default())?;
                write_all(1, b"\n")?;
            }
            Ok(())
        };
        let result: Result<(), u32> = report();
        result.map_err(|_| b"cannot write SCCS fix report".as_slice())
    })
}
