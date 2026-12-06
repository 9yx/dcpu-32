#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, number}, startup::Startup};
use dcpu32_user::{
    close, fstat, fstatat, getpid, linkat, lstat, mkdirat, openat, renameat, stat, symlinkat,
    umask, unlinkat, AT_FDCWD, AT_REMOVEDIR, AT_SYMLINK_FOLLOW, AT_SYMLINK_NOFOLLOW,
    EEXIST, ENOENT, ENOTDIR, EXDEV, O_CLOEXEC, O_NOFOLLOW, O_SEARCH,
    stat::{Stat, S_IFDIR, S_IFMT},
};

dcpu32_programs::entry!(run; allocator);

#[derive(Default)]
struct Options {
    force: bool,
    symbolic: bool,
    follow: bool,
}

fn run(start: &Startup<'_>) -> i32 {
    let mut options = Options::default();
    let mut args = start.operands().peekable();
    let mut option_count = 0;
    while let Some(arg) = args.peek().copied() {
        if arg == b"-" || !arg.starts_with(b"-") {
            break;
        }
        args.next();
        option_count += 1;
        if arg == b"--" {
            break;
        }
        for flag in &arg[1..] {
            match flag {
                b'f' => options.force = true,
                b's' => options.symbolic = true,
                b'L' => options.follow = true,
                b'P' => options.follow = false,
                _ => return usage(),
            }
        }
    }
    let Some(first) = args.next() else { return usage() };
    let (count, target) = args.fold((0, first), |(count, _), arg| (count + 1, arg));
    if count == 0 {
        return usage();
    }
    if !stat(target).is_ok_and(|info| info.st_mode & S_IFMT == S_IFDIR) {
        if count != 1 {
            diagnostic(b"ln", target, b"destination is not a directory");
            return 1;
        }
        return report(options.write(first, AT_FDCWD, target), target);
    }

    let directory = match openat(AT_FDCWD, target, O_SEARCH | O_CLOEXEC, 0) {
        Ok(fd) => fd,
        Err(error) => return report(Err(error), target),
    };
    let mut status = 0;
    for source in start.operands().skip(option_count).take(count) {
        let result = split_name(source).ok_or(ENOENT)
            .and_then(|(_, name)| options.write(source, directory, name));
        status |= report(result, source);
    }
    status | report(close(directory), target)
}

impl Options {
    fn make_link(&self, source: &[u8], dir: i32, target: &[u8]) -> Result<(), u32> {
        if self.symbolic {
            symlinkat(source, dir, target)
        } else {
            let flags = if self.follow { AT_SYMLINK_FOLLOW } else { 0 };
            linkat(AT_FDCWD, source, dir, target, flags)
        }
    }

    fn write(&self, source: &[u8], dir: i32, target: &[u8]) -> Result<(), u32> {
        match self.make_link(source, dir, target) {
            Err(EEXIST) if self.force => {}
            result => return result,
        }
        if dir != AT_FDCWD {
            return self.replace(source, dir, target);
        }
        let (parent, name) = split_name(target).ok_or(ENOENT)?;
        let dir = openat(AT_FDCWD, parent, O_SEARCH | O_CLOEXEC, 0)?;
        let result = self.replace(source, dir, name);
        let closed = close(dir);
        result.and(closed)
    }

    fn replace(&self, source: &[u8], dir: i32, target: &[u8]) -> Result<(), u32> {
        let destination = match fstatat(dir, target, AT_SYMLINK_NOFOLLOW) {
            Ok(info) => info,
            Err(ENOENT) => return self.make_link(source, dir, target),
            Err(error) => return Err(error),
        };
        if destination.st_mode & S_IFMT == S_IFDIR {
            return Err(EEXIST);
        }
        if lstat(source).is_ok_and(|info| same_inode(info, destination)) {
            // A singly-linked inode also catches aliases on case-insensitive mounts.
            let same_entry = split_name(source).is_some_and(|(parent, name)| {
                name == target && stat(parent).ok().zip(fstat(dir).ok())
                    .is_some_and(|(a, b)| same_inode(a, b))
            });
            if destination.st_nlink <= 1 || same_entry {
                return Err(EEXIST);
            }
        }

        // The staging directory must remain searchable regardless of the caller's mask.
        let mask = umask(0)?;
        let mut buffer = [0; 32];
        let staging = make_stage(dir, &mut buffer);
        let restored = umask(mask);
        let staging = staging?;
        let result = restored.and_then(|_| {
            let private = openat(dir, staging, O_SEARCH | O_CLOEXEC | O_NOFOLLOW, 0)?;
            let updated = self.make_link(source, private, b"link")
                .and_then(|()| renameat(private, b"link", dir, target));
            // A same-inode rename can succeed without removing the staging entry.
            let cleared = match unlinkat(private, b"link", 0) {
                Err(ENOENT) => Ok(()),
                result => result,
            };
            let closed = close(private);
            updated.and(cleared).and(closed)
        });
        let removed = unlinkat(dir, staging, AT_REMOVEDIR);
        result.and(removed)
    }
}

fn make_stage(dir: i32, out: &mut [u8; 32]) -> Result<&[u8], u32> {
    let mut digits = [0; 20];
    let pid = number(getpid()? as u64, &mut digits);
    out[..4].copy_from_slice(b".ln-");
    let prefix = 4 + pid.len();
    out[4..prefix].copy_from_slice(pid);
    out[prefix] = b'-';
    for attempt in 0..=u8::MAX {
        let suffix = number(attempt as u64, &mut digits);
        let end = prefix + 1 + suffix.len();
        out[prefix + 1..end].copy_from_slice(suffix);
        match mkdirat(dir, &out[..end], 0o700) {
            Ok(()) => return Ok(&out[..end]),
            Err(EEXIST) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(EEXIST)
}

fn same_inode(left: Stat, right: Stat) -> bool {
    (left.st_dev, left.st_ino) == (right.st_dev, right.st_ino)
}

fn split_name(path: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = path.iter().rposition(|&byte| byte != b'/')? + 1;
    match path[..end].iter().rposition(|&byte| byte == b'/') {
        Some(slash) => Some((&path[..=slash], &path[slash + 1..end])),
        None => Some((b".", &path[..end])),
    }
}

fn report(result: Result<(), u32>, path: &[u8]) -> i32 {
    let Err(error) = result else { return 0 };
    let message = match error {
        EEXIST => b"destination already exists".as_slice(),
        ENOENT => b"source or destination path does not exist",
        ENOTDIR => b"path component is not a directory",
        EXDEV => b"cannot link across file systems",
        _ => b"cannot create link",
    };
    diagnostic(b"ln", path, message);
    1
}

fn usage() -> i32 {
    diagnostic(b"ln", b"", b"usage: ln [-fs] [-L|-P] source... target");
    2
}
