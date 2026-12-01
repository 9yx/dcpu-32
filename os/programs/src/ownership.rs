//! Shared command behavior for chown and chgrp.
use crate::{io::diagnostic, startup::Startup};
use dcpu32_user::{
    AT_FDCWD, AT_SYMLINK_NOFOLLOW, EACCES, ELOOP, ENAMETOOLONG, ENOENT, ENOTDIR, EPERM,
    accounts, fchown, fchownat,
    walk::{Control, FTW_DEPTH, FTW_PHYS, Target, Visit, walk_tree_at},
};

const UNCHANGED: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Follow {
    Physical,
    Operands,
    All,
}

pub fn run(start: &Startup<'_>, group_only: bool) -> i32 {
    let program: &[u8] = if group_only { b"chgrp" } else { b"chown" };
    let mut args = start.operands().peekable();
    let mut recursive = false;
    let mut links = None;
    let mut link_itself = false;
    while let Some(arg) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if arg == b"--" {
            break;
        }
        for &option in &arg[1..] {
            match option {
                b'h' => link_itself = true,
                b'R' => recursive = true,
                b'H' => links = Some(Follow::Operands),
                b'L' => links = Some(Follow::All),
                b'P' => links = Some(Follow::Physical),
                _ => return usage(program, group_only),
            }
        }
    }
    let (Some(identity), Some(first)) = (args.next(), args.next()) else {
        return usage(program, group_only);
    };
    if links.is_some() && !recursive {
        return usage(program, group_only);
    }
    let Some((uid, gid)) = owners(identity, group_only) else {
        diagnostic(program, identity, b"unknown or invalid owner or group");
        return 2;
    };
    let change = Change { program, uid, gid };
    let mut failed = false;
    for path in core::iter::once(first).chain(args) {
        if recursive {
            failed |= change.tree(path, links.unwrap_or(Follow::Physical));
        } else {
            let flags = if link_itself { AT_SYMLINK_NOFOLLOW } else { 0 };
            failed |= change.check(path, fchownat(AT_FDCWD, path, uid, gid, flags));
        }
    }
    i32::from(failed)
}

fn usage(program: &[u8], group_only: bool) -> i32 {
    let message: &[u8] = if group_only {
        b"usage: chgrp [-h] group file... or chgrp -R [-H|-L|-P] group file..."
    } else {
        b"usage: chown [-h] owner[:group] file... or chown -R [-H|-L|-P] owner[:group] file..."
    };
    diagnostic(program, b"", message);
    2
}

fn owners(identity: &[u8], group_only: bool) -> Option<(u32, u32)> {
    if group_only {
        return Some((UNCHANGED, resolve(identity, accounts::gid)?));
    }
    let Some(colon) = identity.iter().position(|&byte| byte == b':') else {
        return Some((resolve(identity, accounts::uid)?, UNCHANGED));
    };
    let owner = &identity[..colon];
    let group = &identity[colon + 1..];
    let uid = if owner.is_empty() { UNCHANGED } else { resolve(owner, accounts::uid)? };
    Some((uid, resolve(group, accounts::gid)?))
}

fn resolve(name: &[u8], lookup: impl Fn(&[u8]) -> Option<u32>) -> Option<u32> {
    if name.is_empty() {
        return None;
    }
    lookup(name).or_else(|| {
        if name.iter().all(u8::is_ascii_digit) {
            core::str::from_utf8(name).ok()?.parse().ok()
        } else {
            None
        }
    }).filter(|&id| id != UNCHANGED)
}

struct Change<'a> {
    program: &'a [u8],
    uid: u32,
    gid: u32,
}

impl Change<'_> {
    fn tree(&self, root: &[u8], follow: Follow) -> bool {
        let flags = FTW_DEPTH | if follow == Follow::All { 0 } else { FTW_PHYS };
        let mut failed = false;
        let result = walk_tree_at(root, flags, follow == Follow::Operands, |path, _, visit, location, target| {
            let path = path.to_bytes();
            let message: Option<&[u8]> = match visit {
                Visit::Cycle => Some(b"directory cycle"),
                Visit::NoStat => Some(b"cannot stat entry"),
                Visit::Dangling => Some(b"no such file or directory"),
                Visit::Unreadable => Some(b"cannot read directory"),
                _ => None,
            };
            if let Some(message) = message {
                diagnostic(self.program, path, message);
                failed = true;
                if visit != Visit::Unreadable {
                    return Control::Continue;
                }
            }
            let dereference = follow == Follow::All || (follow == Follow::Operands && location.level == 0);
            let result = match target {
                Target::Directory(fd) => fchown(fd, self.uid, self.gid),
                Target::Entry { directory, name } => {
                    let flags = if dereference { 0 } else { AT_SYMLINK_NOFOLLOW };
                    fchownat(directory, name, self.uid, self.gid, flags)
                }
            };
            failed |= self.check(path, result);
            Control::Continue
        });
        if result == Err(EACCES) {
            // Listing a root can fail even when changing its ownership is allowed.
            let flags = if follow == Follow::Physical { AT_SYMLINK_NOFOLLOW } else { 0 };
            self.check(root, fchownat(AT_FDCWD, root, self.uid, self.gid, flags));
        }
        failed | self.check(root, result.map(|_| ()))
    }

    fn check(&self, path: &[u8], result: Result<(), u32>) -> bool {
        let Err(errno) = result else { return false };
        let message: &[u8] = match errno {
            EACCES | EPERM => b"permission denied",
            ENOENT => b"no such file or directory",
            ENOTDIR => b"not a directory",
            ELOOP => b"too many symbolic links",
            ENAMETOOLONG => b"path is too long",
            _ => b"cannot change ownership",
        };
        diagnostic(self.program, path, message);
        true
    }
}
