#![no_std]
#![no_main]

use dcpu32_programs::{
    file_mode::{octal_mode, symbolic_mode}, io::diagnostic, startup::Startup,
};
use dcpu32_user::{
    close, dirent::DirEntry, fchmod, fchmodat, fstat, fstatat, openat, read_dir,
    stat::{S_IFDIR, S_IFLNK, S_IFMT}, umask, AT_FDCWD, AT_SYMLINK_NOFOLLOW,
    O_CLOEXEC, O_DIRECTORY, O_NOFOLLOW, O_RDONLY,
};

dcpu32_programs::entry!(run);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let mut recursive = false;
    let expression = loop {
        match args.next() {
            Some(b"--") => break args.next(),
            Some(arg) if arg.starts_with(b"-") && arg.len() > 1 => {
                if !arg[1..].iter().all(|&byte| byte == b'R') {
                    diagnostic(b"chmod", arg, b"invalid option");
                    return 2;
                }
                recursive = true;
            }
            arg => break arg,
        }
    };
    let (Some(expression), Some(first)) = (expression, args.next()) else {
        diagnostic(b"chmod", b"", b"usage: chmod [-R] mode file...");
        return 2;
    };
    let numeric = octal_mode(expression);
    let mut mask = 0;
    if numeric.is_none() {
        if symbolic_mode(expression, 0, 0, false).is_none() {
            diagnostic(b"chmod", expression, b"invalid mode");
            return 2;
        }
        match umask(0) {
            Ok(current) => mask = current,
            Err(_) => {
                diagnostic(b"chmod", b"", b"cannot read umask");
                return 1;
            }
        }
    }

    let change = Change { expression, numeric, mask, recursive };
    let mut success = true;
    let mut entry = DirEntry::EMPTY;
    for path in core::iter::once(first).chain(args) {
        match change.apply(AT_FDCWD, path, true) {
            Ok(Some(fd)) => success &= change.walk(fd, path, &mut entry),
            Ok(None) => {}
            Err(_) => {
                diagnostic(b"chmod", path, b"cannot change mode or traverse directory");
                success = false;
            }
        }
    }
    i32::from(!success)
}

struct Change<'a> {
    expression: &'a [u8],
    numeric: Option<u32>,
    mask: u32,
    recursive: bool,
}

impl Change<'_> {
    fn mode(&self, original: u32) -> u32 {
        self.numeric.unwrap_or_else(|| {
            symbolic_mode(self.expression, original, self.mask, original & S_IFMT == S_IFDIR).unwrap()
        })
    }

    // When recursion is needed, return the open directory for post-order processing.
    fn apply(&self, parent: i32, path: &[u8], follow: bool) -> Result<Option<i32>, u32> {
        if !self.recursive {
            if let Some(mode) = self.numeric {
                return fchmodat(parent, path, mode, 0).map(|()| None);
            }
        }
        let link_flags = if follow { 0 } else { AT_SYMLINK_NOFOLLOW };
        let info = fstatat(parent, path, link_flags)?;
        let kind = info.st_mode & S_IFMT;
        if !follow && kind == S_IFLNK {
            return Ok(None);
        }
        if self.recursive && kind == S_IFDIR {
            let flags = O_RDONLY | O_DIRECTORY | O_CLOEXEC | if follow { 0 } else { O_NOFOLLOW };
            match openat(parent, path, flags, 0) {
                Ok(fd) => return Ok(Some(fd)),
                Err(error) => {
                    // The owner may change the directory even when listing it fails.
                    fchmodat(parent, path, self.mode(info.st_mode), link_flags)?;
                    return Err(error);
                }
            }
        }
        fchmodat(parent, path, self.mode(info.st_mode), link_flags).map(|()| None)
    }

    fn walk(&self, fd: i32, operand: &[u8], entry: &mut DirEntry) -> bool {
        let mut success = true;
        loop {
            match read_dir(fd, core::slice::from_mut(entry), 0) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => {
                    diagnostic(b"chmod", operand, b"cannot read directory");
                    success = false;
                    break;
                }
            }
            let name = entry.name();
            if matches!(name, b"." | b"..") {
                continue;
            }
            match self.apply(fd, name, false) {
                Ok(Some(child)) => success &= self.walk(child, operand, entry),
                Ok(None) => {}
                Err(_) => {
                    diagnostic(b"chmod", name, b"cannot change mode or traverse directory");
                    success = false;
                }
            }
        }
        let changed = fstat(fd).and_then(|info| fchmod(fd, self.mode(info.st_mode)));
        let closed = close(fd);
        if changed.and(closed).is_err() {
            diagnostic(b"chmod", operand, b"cannot update directory mode");
            success = false;
        }
        success
    }
}
