//! POSIX adapter for removing a terminal SCCS delta.
use alloc::vec::Vec;

use dcpu32_programs::io::diagnostic;
use dcpu32_user::{getuid, stat};

use super::{edit, history, Layout, pending, publish_file, snapshot, split_path, Error, NAME};

pub(super) fn run<'a>(layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let mut args = args.peekable();
    let mut revision = None;
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if option == b"--" { break; }
        let Some(value) = option.strip_prefix(b"-r").filter(|_| revision.is_none()) else { return usage(); };
        revision = if value.is_empty() { args.next() } else { Some(value) };
        if revision.is_none_or(|value| !history::full_sid(value)) { return usage(); }
    }
    let Some(revision) = revision else { return usage(); };
    let files: Vec<_> = args.collect();
    if files.is_empty() { return usage(); }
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
    pending::visit(layout, &files, |layout, path, _| remove(layout, path, revision, uid, &author))
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs rmdel -r SID history...");
    2
}

fn remove(layout: Layout<'_>, path: &[u8], revision: &[u8], uid: u32, author: &[u8]) -> Result<(), Error> {
    let (path, _, _) = layout.paths(path)?;
    edit::locked(&path, || {
        let reservation = edit::auxiliary(&path, b"p.")?;
        let (_, reservations) = pending::snapshot_if_present(&reservation)?;
        let matches = |id| history::same_sid(id, revision);
        for checkout in pending::records(&reservations) {
            let checkout = checkout?;
            let references = [checkout.selection.include, checkout.selection.exclude].into_iter().flatten()
                .flat_map(|list| list.split(|&byte| matches!(byte, b',' | b'-')));
            if matches(checkout.base) || matches(checkout.next) || references.into_iter().any(matches) {
                return Err(b"SCCS revision is checked out");
            }
        }
        let (original, archive) = snapshot(&path)?;
        let (directory, _) = split_path(&path);
        let owns_directory = stat(if directory.is_empty() { b"." } else { directory })
            .is_ok_and(|info| info.st_uid == uid);
        let updated = history::remove_delta(&archive, revision, |creator| {
            creator == author || original.st_uid == uid || owns_directory
        })?;
        publish_file(&path, &updated, Some(original), original.st_mode & 0o777)
    })
}
