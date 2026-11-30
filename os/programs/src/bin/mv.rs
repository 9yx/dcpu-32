#![no_std]
#![no_main]

use dcpu32_programs::{
    file_copy::{copy_for_move, split_name, Pair},
    file_remove::{identity, remove, Confirmation, Options},
    io::{diagnostic, read_confirmation, write_all},
    startup::Startup,
};
use dcpu32_user::{
    close, faccessat, fstat, fstatat, getpid, isatty, mkdirat, openat, renameat, stat, umask,
    AT_EACCESS, AT_FDCWD, AT_SYMLINK_NOFOLLOW, EACCES, EAGAIN, EEXIST,
    ELOOP, ENAMETOOLONG, ENOENT, ENOSPC, ENOTDIR, ENOTEMPTY, EPERM, EXDEV, O_CLOEXEC,
    O_NOFOLLOW, O_SEARCH, W_OK,
    stat::{Stat, S_IFDIR, S_IFLNK, S_IFMT},
};

dcpu32_programs::entry!(run);

const CLEANUP: Options = Options {
    confirmation: Confirmation::Force, directories: true, recursive: true, verbose: false,
};
const SEARCH: u32 = O_SEARCH | O_CLOEXEC;

fn run(start: &Startup<'_>) -> i32 {
    let mut confirmation = Confirmation::Terminal;
    let mut args = start.operands().peekable();
    let mut options = 0;
    while let Some(option) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        options += 1;
        if option == b"--" {
            break;
        }
        for flag in &option[1..] {
            confirmation = match flag {
                b'f' => Confirmation::Force,
                b'i' => Confirmation::Always,
                _ => return usage(),
            };
        }
    }
    let Some(first) = args.next() else { return usage() };
    let (count, target) = args.fold((0, first), |(count, _), arg| (count + 1, arg));
    if count == 0 {
        return usage();
    }
    let terminal = confirmation == Confirmation::Terminal && isatty(0).unwrap_or(false);
    let is_directory = match stat(target) {
        Ok(info) if directory(info) => true,
        Ok(_) | Err(ENOENT | ELOOP) if count == 1 => false,
        Ok(_) | Err(ENOENT) => return report(target, ENOTDIR),
        Err(error) => return report(target, error),
    };
    if !is_directory {
        return move_one(first, AT_FDCWD, target, confirmation, terminal);
    }
    let parent = match openat(AT_FDCWD, target, SEARCH, 0) {
        Ok(fd) => fd,
        Err(error) => return report(target, error),
    };
    let mut status = 0;
    for source in start.operands().skip(options).take(count) {
        let (_, name) = split_name(source);
        status |= move_one(source, parent, name, confirmation, terminal);
    }
    status | close(parent).err().map_or(0, |error| report(target, error))
}

fn move_one(source: &[u8], parent: i32, name: &[u8], confirmation: Confirmation, terminal: bool) -> i32 {
    let result = (|| {
        let src = fstatat(AT_FDCWD, source, AT_SYMLINK_NOFOLLOW)?;
        if name.ends_with(b"/") && !directory(src) {
            return Err(ENOTDIR);
        }
        let dst = lookup(parent, name)?;
        if let Some(dst) = dst {
            let protected = terminal && dst.st_mode & S_IFMT != S_IFLNK
                && faccessat(parent, name, W_OK, AT_EACCESS).is_err();
            if confirmation == Confirmation::Always || protected {
                if !approve(name)? {
                    return Ok(true);
                }
                if lookup(parent, name)?.map(identity) != Some(identity(dst))
                    || identity(fstatat(AT_FDCWD, source, AT_SYMLINK_NOFOLLOW)?) != identity(src)
                {
                    return Err(EAGAIN);
                }
            }
            if identity(src) == identity(dst) {
                return Ok(true);
            }
        }
        match renameat(AT_FDCWD, source, parent, name) {
            Ok(()) => Ok(true),
            Err(EXDEV) => move_between_mounts(source, src, parent, name, dst),
            Err(error) => Err(error),
        }
    })();
    match result {
        Ok(moved) => i32::from(!moved),
        Err(error) => report(source, error),
    }
}

fn move_between_mounts(
    source: &[u8], src: Stat, destination: i32, name: &[u8], dst: Option<Stat>,
) -> Result<bool, u32> {
    if dst.is_some_and(|dst| directory(dst) != directory(src)) {
        return Err(ENOTDIR);
    }
    let (parent, leaf) = split_name(name);
    let fd = openat(destination, parent, SEARCH, 0)?;
    // The staging directory is private. Source modes are restored after copying.
    let result = umask(0).and_then(|mask| {
        let result = stage_move(source, src, fd, leaf, dst);
        let restored = umask(mask);
        result.and_then(|success| restored.map(|_| success))
    });
    let closed = close(fd);
    result.and_then(|success| closed.map(|()| success))
}

fn stage_move(source: &[u8], src: Stat, parent: i32, target: &[u8], dst: Option<Stat>) -> Result<bool, u32> {
    let root = identity(stat(b"/")?);
    let temporary = temporary_directory(parent)?;
    let stage = openat(parent, &temporary, SEARCH | O_NOFOLLOW, 0)?;
    let pinned = fstat(stage).map(identity);
    let result = (|| {
        let _ = pinned?;
        let copied = copy_for_move(Pair::new(AT_FDCWD, source, stage, b"entry"), src);
        if !copied {
            return Ok(false);
        }
        let current = fstatat(AT_FDCWD, source, AT_SYMLINK_NOFOLLOW)?;
        if identity(current) != identity(src) || current.st_ctim != src.st_ctim
            || lookup(parent, target)?.map(identity) != dst.map(identity)
        {
            return Err(EAGAIN);
        }
        renameat(stage, b"entry", parent, target)?;
        Ok(remove(b"mv", AT_FDCWD, source, root, CLEANUP, false, Some(identity(src))))
    })();
    let closed = close(stage);
    let cleaned = pinned.is_ok_and(|id| remove(b"mv", parent, &temporary, root, CLEANUP, false, Some(id)));
    result.and_then(|success| closed.map(|()| success && cleaned))
}

fn temporary_directory(parent: i32) -> Result<[u8; 15], u32> {
    let mut name = *b".mv-00000000-00";
    let pid = getpid()?;
    let hex = b"0123456789abcdef";
    for (index, byte) in name[4..12].iter_mut().enumerate() {
        *byte = hex[((pid >> ((7 - index) * 4)) & 15) as usize];
    }
    for attempt in 0..=u8::MAX {
        name[13] = hex[usize::from(attempt >> 4)];
        name[14] = hex[usize::from(attempt & 15)];
        match mkdirat(parent, &name, 0o700) {
            Ok(()) => return Ok(name),
            Err(EEXIST) => (),
            Err(error) => return Err(error),
        }
    }
    Err(EEXIST)
}

fn lookup(parent: i32, path: &[u8]) -> Result<Option<Stat>, u32> {
    match fstatat(parent, path, AT_SYMLINK_NOFOLLOW) {
        Ok(info) => Ok(Some(info)),
        Err(ENOENT) => Ok(None),
        Err(error) => Err(error),
    }
}

fn directory(info: Stat) -> bool {
    info.st_mode & S_IFMT == S_IFDIR
}

fn approve(target: &[u8]) -> Result<bool, u32> {
    write_all(2, b"mv: overwrite ")?;
    write_all(2, target)?;
    write_all(2, b"? ")?;
    read_confirmation()
}

fn usage() -> i32 {
    diagnostic(b"mv", b"", b"usage: mv [-if] source... target");
    2
}

fn report(path: &[u8], errno: u32) -> i32 {
    let message: &[u8] = match errno {
        EACCES | EPERM => b"permission denied",
        EAGAIN => b"source or destination changed during move",
        EEXIST | ENOTEMPTY => b"destination already exists or directory not empty",
        ENAMETOOLONG => b"pathname too long",
        ENOENT => b"source or destination path does not exist",
        ENOSPC => b"no space left on destination",
        ENOTDIR => b"source and destination directory types differ",
        _ => b"cannot move entry",
    };
    diagnostic(b"mv", path, message);
    1
}
