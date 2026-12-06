#![no_std]
#![no_main]

use dcpu32_programs::{
    file_mode::{octal_mode, symbolic_mode}, io::diagnostic, startup::Startup,
};
use dcpu32_user::{
    fchmod, fchmodat, fstatat, stat::{S_IFDIR, S_IFMT}, current_umask,
    walk::{Control, FTW_DEPTH, FTW_PHYS, Target, Visit, walk_tree_at},
    AT_FDCWD, AT_SYMLINK_NOFOLLOW, EACCES,
};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let mut recursive = false;
    let expression = loop {
        match args.next() {
            Some(b"--") => break args.next(),
            Some([b'-', flags @ ..]) if !flags.is_empty() && flags.iter().all(|&byte| byte == b'R') => {
                recursive = true;
            }
            Some(arg) if arg.starts_with(b"-") && symbolic_mode(arg, 0, 0, false).is_none() => {
                diagnostic(b"chmod", arg, b"invalid option");
                return 2;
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
        match current_umask() {
            Ok(current) => mask = current,
            Err(_) => {
                diagnostic(b"chmod", b"", b"cannot read umask");
                return 1;
            }
        }
    }

    let change = Change { expression, numeric, mask };
    let mut success = true;
    for path in core::iter::once(first).chain(args) {
        if recursive {
            success &= change.tree(path);
        } else if change.file(path).is_err() {
            report(path);
            success = false;
        }
    }
    i32::from(!success)
}

struct Change<'a> {
    expression: &'a [u8],
    numeric: Option<u32>,
    mask: u32,
}

impl Change<'_> {
    fn mode(&self, original: u32) -> u32 {
        self.numeric.unwrap_or_else(|| {
            symbolic_mode(self.expression, original, self.mask, original & S_IFMT == S_IFDIR).unwrap()
        })
    }

    fn file(&self, path: &[u8]) -> Result<(), u32> {
        let mode = match self.numeric {
            Some(mode) => mode,
            None => self.mode(fstatat(AT_FDCWD, path, 0)?.st_mode),
        };
        fchmodat(AT_FDCWD, path, mode, 0)
    }

    fn tree(&self, root: &[u8]) -> bool {
        let mut success = true;
        let walked = walk_tree_at(root, FTW_PHYS | FTW_DEPTH, true, |path, info, visit, location, target| {
            match visit {
                Visit::Symlink => return Control::Continue,
                Visit::NoStat | Visit::Dangling | Visit::Cycle => {
                    report(path.to_bytes());
                    success = false;
                    return Control::Continue;
                }
                _ => {}
            }
            let mode = self.mode(info.st_mode);
            let result = match target {
                Target::Directory(fd) => fchmod(fd, mode),
                Target::Entry { directory, name } => {
                    let flags = if location.level == 0 { 0 } else { AT_SYMLINK_NOFOLLOW };
                    fchmodat(directory, name, mode, flags)
                }
            };
            if result.is_err() || visit == Visit::Unreadable {
                report(path.to_bytes());
                success = false;
            }
            Control::Continue
        });
        if let Err(errno) = walked {
            // An owner can change a directory whose current mode prevents listing it.
            if errno == EACCES {
                let _ = self.file(root);
            }
            report(root);
            success = false;
        }
        success
    }
}

fn report(path: &[u8]) {
    diagnostic(b"chmod", path, b"cannot change mode or traverse directory");
}
