#![no_std]
#![no_main]

use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{
    close, config::{fpathconf, PC_NAME_MAX}, fstatat, openat,
    AT_FDCWD, AT_SYMLINK_NOFOLLOW, EACCES, EINVAL, ELOOP, ENAMETOOLONG, ENOENT, ENOTDIR,
    O_CLOEXEC, O_SEARCH, PATH_MAX,
};

dcpu32_programs::entry!(run; allocator);

const POSIX_PATH_MAX: usize = 256;
const POSIX_NAME_MAX: usize = 14;

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut portable = false;
    let mut leading_hyphen = false;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if arg == b"--" {
            break;
        }
        for &option in &arg[1..] {
            match option {
                b'p' => portable = true,
                b'P' => leading_hyphen = true,
                _ => return usage(),
            }
        }
    }
    let Some(first) = args.next() else { return usage() };
    let mut failed = false;
    for path in core::iter::once(first).chain(args) {
        if let Err(message) = check(path, portable, leading_hyphen) {
            diagnostic(b"pathchk", path, message);
            failed = true;
        }
    }
    i32::from(failed)
}

fn check(path: &[u8], portable: bool, leading_hyphen: bool) -> Result<(), &'static [u8]> {
    if path.is_empty() && (!portable || leading_hyphen) {
        return Err(b"empty pathname");
    }
    if portable && path.len() >= POSIX_PATH_MAX {
        return Err(b"pathname exceeds _POSIX_PATH_MAX");
    }
    if !portable && path.len() >= PATH_MAX {
        return Err(b"pathname exceeds PATH_MAX");
    }
    for name in components(path) {
        if leading_hyphen && name[0] == b'-' {
            return Err(b"component begins with a hyphen");
        }
        if portable {
            if name.len() > POSIX_NAME_MAX {
                return Err(b"component exceeds _POSIX_NAME_MAX");
            }
            if !name.iter().all(|&byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte)) {
                return Err(b"non-portable filename character");
            }
        }
    }
    if portable { Ok(()) } else { check_filesystem(path).map_err(path_error) }
}

fn components(path: &[u8]) -> impl Iterator<Item = &[u8]> + '_ {
    path.split(|&byte| byte == b'/').filter(|name| !name.is_empty())
}

struct Directory(i32);

impl Directory {
    fn open(parent: i32, path: &[u8]) -> Result<Self, u32> {
        openat(parent, path, O_SEARCH | O_CLOEXEC, 0).map(Self)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

fn check_filesystem(path: &[u8]) -> Result<(), u32> {
    // Let the namespace resolver enforce the link limit across the entire path.
    match fstatat(AT_FDCWD, path, AT_SYMLINK_NOFOLLOW) {
        Ok(_) | Err(ENOENT) => (),
        Err(error) => return Err(error),
    }
    let base: &[u8] = if path[0] == b'/' { b"/" } else { b"." };
    let mut parent = Directory::open(AT_FDCWD, base)?;
    let mut name_max = fpathconf(parent.0, PC_NAME_MAX)?;
    let mut missing = 0;
    let mut names = components(path).peekable();
    while let Some(name) = names.next() {
        if name_max.is_some_and(|max| name.len() > max as usize) {
            return Err(ENAMETOOLONG);
        }
        if missing > 0 {
            match name {
                b"." => (),
                b".." => missing -= 1,
                _ => {
                    // A directory that would be created inherits the containing
                    // filesystem's name rules. Ignore unrelated existing entries.
                    if let Err(error @ (EINVAL | ENAMETOOLONG)) =
                        fstatat(parent.0, name, AT_SYMLINK_NOFOLLOW)
                    {
                        return Err(error);
                    }
                    missing += 1;
                }
            }
        } else if names.peek().is_some() || path.ends_with(b"/") {
            match Directory::open(parent.0, name) {
                Ok(directory) => {
                    parent = directory;
                    name_max = fpathconf(parent.0, PC_NAME_MAX)?;
                }
                Err(ENOENT) => missing = 1,
                Err(error) => return Err(error),
            }
        } else {
            match fstatat(parent.0, name, AT_SYMLINK_NOFOLLOW) {
                Ok(_) | Err(ENOENT) => (),
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

fn path_error(error: u32) -> &'static [u8] {
    match error {
        EACCES => b"directory is not searchable",
        EINVAL => b"invalid filename for this filesystem",
        ELOOP => b"too many symbolic links",
        ENAMETOOLONG => b"component exceeds the filesystem name limit",
        ENOTDIR => b"a path component is not a directory",
        _ => b"cannot check pathname",
    }
}

fn usage() -> i32 {
    diagnostic(b"pathchk", b"", b"usage: pathchk [-p] [-P] pathname...");
    2
}
