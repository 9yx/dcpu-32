#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, read_confirmation, write_all}, startup::Startup};
use dcpu32_user::{
    close, dirent::DirEntry, fchmod, fchmodat, fchown, fchownat, fstat, fstatat, ftruncate, futimens,
    mkfifoat, mkdirat, openat, read, read_dir, readlinkat, stat, symlinkat, umask, unlinkat, utimensat,
    AT_FDCWD, AT_SYMLINK_NOFOLLOW, EACCES, ELOOP, ENOENT, ENOTDIR, ENOSPC, EPERM,
    O_CLOEXEC, O_CREAT, O_DIRECTORY, O_EXCL, O_NOFOLLOW, O_RDONLY, O_SEARCH, O_WRONLY,
    stat::{Stat, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_ISGID, S_ISUID},
};

dcpu32_programs::entry!(run);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Links {
    Default,
    Operands,
    Follow,
    Physical,
}

struct Options {
    force: bool,
    interactive: bool,
    preserve: bool,
    recursive: bool,
    links: Links,
}

fn run(start: &Startup<'_>) -> i32 {
    let mut options = Options {
        force: false, interactive: false, preserve: false, recursive: false, links: Links::Default,
    };
    let mut args = start.operands().peekable();
    let mut option_count = 0;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        option_count += 1;
        if arg == b"--" {
            break;
        }
        for flag in &arg[1..] {
            match flag {
                b'f' => options.force = true,
                b'i' => options.interactive = true,
                b'p' => options.preserve = true,
                b'R' => options.recursive = true,
                b'H' => options.links = Links::Operands,
                b'L' => options.links = Links::Follow,
                b'P' => options.links = Links::Physical,
                _ => return usage(),
            }
        }
    }
    if !options.recursive && matches!(options.links, Links::Operands | Links::Follow) {
        return usage();
    }
    let Some(first) = args.next() else { return usage() };
    let (count, target) = args.fold((0, first), |(count, _), arg| (count + 1, arg));
    if count == 0 {
        return usage();
    }
    let target_is_directory = match stat(target) {
        Ok(info) if info.st_mode & S_IFMT == S_IFDIR => true,
        Ok(_) if count == 1 && !options.recursive => false,
        Err(ENOENT | ELOOP) if count == 1 => false,
        Ok(_) | Err(ENOENT) => return report(target, Error::NotDirectory),
        Err(error) => return report(target, error.into()),
    };
    let mask = match umask(0) {
        Ok(mask) => mask,
        Err(error) => return report(b"", error.into()),
    };
    let mut copy = Copier { options, mask, buffer: [0; 4096], failed: false };
    if !target_is_directory {
        copy.entry(Pair::new(AT_FDCWD, first, AT_FDCWD, target), None);
        return i32::from(copy.failed);
    }
    let directory = match openat(AT_FDCWD, target, O_SEARCH | O_CLOEXEC, 0) {
        Ok(fd) => fd,
        Err(error) => return report(target, error.into()),
    };
    for source in start.operands().skip(option_count).take(count) {
        let (_, leaf) = split_name(source);
        copy.entry(Pair::new(AT_FDCWD, source, directory, leaf), None);
    }
    let status = close(directory).err().map_or(0, |error| report(target, error.into()));
    status | i32::from(copy.failed)
}

fn usage() -> i32 {
    diagnostic(b"cp", b"", b"usage: cp [-Pfip] source... target, or cp -R [-H|-L|-P] [-fip] source... target");
    2
}

#[derive(Clone, Copy)]
struct Pair<'a> {
    source_dir: i32,
    source: &'a [u8],
    target_dir: i32,
    target: &'a [u8],
}

impl<'a> Pair<'a> {
    const fn new(source_dir: i32, source: &'a [u8], target_dir: i32, target: &'a [u8]) -> Self {
        Self { source_dir, source, target_dir, target }
    }
}

type Identity = (u32, u64);
type CopyResult<T> = Result<T, Error>;

struct Ancestor<'a> {
    source: Identity,
    parent: Option<&'a Self>,
}

enum Error {
    Os(u32),
    NotDirectory,
    SourceDirectory,
    Same,
    Descendant,
    Cycle,
    Changed,
    Unsupported,
}

impl From<u32> for Error {
    fn from(value: u32) -> Self { Self::Os(value) }
}

struct Copier {
    options: Options,
    mask: u32,
    buffer: [u8; 4096],
    failed: bool,
}

impl Copier {
    fn entry(&mut self, pair: Pair<'_>, ancestors: Option<&Ancestor<'_>>) {
        if let Err(error) = self.copy(pair, ancestors) {
            report(pair.source, error);
            self.failed = true;
        }
    }

    fn copy(&mut self, pair: Pair<'_>, ancestors: Option<&Ancestor<'_>>) -> CopyResult<()> {
        let follow = match self.options.links {
            Links::Default => !self.options.recursive,
            Links::Operands => ancestors.is_none(),
            Links::Follow => true,
            Links::Physical => false,
        };
        let src = fstatat(pair.source_dir, pair.source, if follow { 0 } else { AT_SYMLINK_NOFOLLOW })?;
        let kind = src.st_mode & S_IFMT;
        let physical = kind != S_IFREG;
        let dst = match fstatat(pair.target_dir, pair.target, if physical { AT_SYMLINK_NOFOLLOW } else { 0 }) {
            Ok(info) => Some(info),
            Err(ENOENT) => None,
            Err(error) => return Err(error.into()),
        };
        if dst.is_some_and(|dst| identity(src) == identity(dst)) {
            return Err(Error::Same);
        }
        match kind {
            S_IFDIR if self.options.recursive => self.directory(pair, src, dst, follow, ancestors),
            S_IFDIR => Err(Error::SourceDirectory),
            S_IFREG => self.regular(pair, src, dst, follow),
            S_IFLNK if !follow => self.symbolic(pair, src, dst),
            S_IFIFO if self.options.recursive => self.fifo(pair, src, dst),
            _ => Err(Error::Unsupported),
        }
    }

    fn permissions(&self, src: Stat) -> u32 {
        src.st_mode & 0o777 & if self.options.preserve { 0o777 } else { !self.mask }
    }

    fn directory(&mut self, pair: Pair<'_>, src: Stat, dst: Option<Stat>, follow: bool,
                 ancestors: Option<&Ancestor<'_>>) -> CopyResult<()> {
        if dst.is_some_and(|dst| dst.st_mode & S_IFMT != S_IFDIR) {
            return Err(Error::NotDirectory);
        }
        let source = identity(src);
        let mut current = ancestors;
        while let Some(level) = current {
            if level.source == source {
                return Err(Error::Cycle);
            }
            current = level.parent;
        }
        if ancestors.is_none() || self.options.links == Links::Follow {
            let path = if dst.is_some() { pair.target } else { split_name(pair.target).0 };
            guard_destination(pair.target_dir, path, source)?;
        }
        let flags = O_RDONLY | O_DIRECTORY | O_CLOEXEC | if follow { 0 } else { O_NOFOLLOW };
        let from = openat(pair.source_dir, pair.source, flags, 0)?;
        with_fd(from, |from| {
            if identity(fstat(from)?) != source {
                return Err(Error::Changed);
            }
            let created = dst.is_none();
            if created {
                mkdirat(pair.target_dir, pair.target, self.permissions(src) | 0o700)?;
            }
            let to = openat(pair.target_dir, pair.target, O_SEARCH | O_NOFOLLOW | O_CLOEXEC, 0)?;
            with_fd(to, |to| {
                let opened = fstat(to)?;
                if identity(opened) == source || dst.is_some_and(|dst| identity(dst) != identity(opened)) {
                    return Err(Error::Changed);
                }
                let level = Ancestor { source, parent: ancestors };
                let mut entry = DirEntry::EMPTY;
                let copied = loop {
                    match read_dir(from, core::slice::from_mut(&mut entry), 0) {
                        Ok(0) => break Ok(()),
                        Err(error) => break Err(error.into()),
                        Ok(_) => {}
                    }
                    let name = entry.name();
                    if !matches!(name, b"." | b"..") {
                        self.entry(Pair::new(from, name, to, name), Some(&level));
                    }
                };
                let metadata = if self.options.preserve {
                    preserve(to, src)
                } else if created && (opened.st_mode & 0o777) != self.permissions(src) {
                    fchmod(to, self.permissions(src) | (opened.st_mode & S_ISGID)).map_err(Into::into)
                } else {
                    Ok(())
                };
                copied.and(metadata)
            })
        })
    }

    fn regular(&mut self, pair: Pair<'_>, src: Stat, dst: Option<Stat>, follow: bool) -> CopyResult<()> {
        if dst.is_some_and(|dst| dst.st_mode & S_IFMT != S_IFREG) {
            return Err(Error::Unsupported);
        }
        let dangling = dst.is_none() && fstatat(pair.target_dir, pair.target, AT_SYMLINK_NOFOLLOW)
            .is_ok_and(|info| info.st_mode & S_IFMT == S_IFLNK);
        if (dst.is_some() || dangling) && self.options.interactive && !approve(pair.target)? {
            return Ok(());
        }
        let flags = O_RDONLY | O_CLOEXEC | if follow { 0 } else { O_NOFOLLOW };
        let from = openat(pair.source_dir, pair.source, flags, 0)?;
        with_fd(from, |from| {
            let source = fstat(from)?;
            if identity(source) != identity(src) || source.st_mode & S_IFMT != S_IFREG {
                return Err(Error::Changed);
            }
            let (to, expected) = self.open_target(pair, dst, self.permissions(src), dangling)?;
            with_fd(to, |to| {
                let opened = fstat(to)?;
                if identity(opened) == identity(source) {
                    return Err(Error::Same);
                }
                if opened.st_mode & S_IFMT != S_IFREG || expected.is_some_and(|id| id != identity(opened)) {
                    return Err(Error::Changed);
                }
                ftruncate(to, 0)?;
                loop {
                    let count = read(from, &mut self.buffer)?;
                    if count == 0 {
                        break;
                    }
                    write_all(to, &self.buffer[..count])?;
                }
                if self.options.preserve {
                    preserve(to, src)?;
                }
                Ok(())
            })
        })
    }

    fn open_target(&self, pair: Pair<'_>, dst: Option<Stat>, mode: u32, dangling: bool)
        -> CopyResult<(i32, Option<Identity>)> {
        let flags = O_WRONLY | O_CLOEXEC;
        if let Some(dst) = dst {
            match openat(pair.target_dir, pair.target, flags, 0) {
                Ok(fd) => return Ok((fd, Some(identity(dst)))),
                Err(EACCES | EPERM) if self.options.force => {
                    let current = fstatat(pair.target_dir, pair.target, 0)?;
                    if identity(current) != identity(dst) {
                        return Err(Error::Changed);
                    }
                    unlinkat(pair.target_dir, pair.target, 0)?;
                }
                Err(error) => return Err(error.into()),
            }
        }
        let exclusive = if dangling { 0 } else { O_EXCL };
        let fd = openat(pair.target_dir, pair.target, flags | O_CREAT | exclusive, mode)?;
        Ok((fd, None))
    }

    fn symbolic(&mut self, pair: Pair<'_>, src: Stat, dst: Option<Stat>) -> CopyResult<()> {
        if let Some(dst) = dst {
            if dst.st_mode & S_IFMT == S_IFDIR {
                return Err(Error::NotDirectory);
            }
            if self.options.interactive && !approve(pair.target)? {
                return Ok(());
            }
        }
        let count = readlinkat(pair.source_dir, pair.source, &mut self.buffer)?;
        if identity(fstatat(pair.source_dir, pair.source, AT_SYMLINK_NOFOLLOW)?) != identity(src) {
            return Err(Error::Changed);
        }
        if let Some(dst) = dst {
            let current = fstatat(pair.target_dir, pair.target, AT_SYMLINK_NOFOLLOW)?;
            if identity(current) != identity(dst) {
                return Err(Error::Changed);
            }
            unlinkat(pair.target_dir, pair.target, 0)?;
        }
        symlinkat(&self.buffer[..count], pair.target_dir, pair.target)?;
        if self.options.preserve {
            let _ = fchownat(pair.target_dir, pair.target, src.st_uid, src.st_gid, AT_SYMLINK_NOFOLLOW);
            utimensat(pair.target_dir, pair.target, Some([src.st_atim, src.st_mtim]), AT_SYMLINK_NOFOLLOW)?;
        }
        Ok(())
    }

    fn fifo(&self, pair: Pair<'_>, src: Stat, dst: Option<Stat>) -> CopyResult<()> {
        if dst.is_some() && self.options.interactive && !approve(pair.target)? {
            return Ok(());
        }
        mkfifoat(pair.target_dir, pair.target, self.permissions(src))?;
        if self.options.preserve {
            let flags = AT_SYMLINK_NOFOLLOW;
            let mut mode = src.st_mode & 0o7777;
            if fchownat(pair.target_dir, pair.target, src.st_uid, src.st_gid, flags).is_err() {
                mode &= !(S_ISUID | S_ISGID);
            }
            let permissions = fchmodat(pair.target_dir, pair.target, mode, flags);
            let times = utimensat(pair.target_dir, pair.target, Some([src.st_atim, src.st_mtim]), flags);
            permissions.and(times)?;
        }
        Ok(())
    }
}

fn identity(info: Stat) -> Identity { (info.st_dev, info.st_ino) }

fn split_name(path: &[u8]) -> (&[u8], &[u8]) {
    let Some(end) = path.iter().rposition(|&byte| byte != b'/').map(|index| index + 1) else {
        return (b"/", b".");
    };
    match path[..end].iter().rposition(|&byte| byte == b'/') {
        Some(slash) => (&path[..=slash], &path[slash + 1..end]),
        None => (b".", &path[..end]),
    }
}

fn guard_destination(parent: i32, path: &[u8], source: Identity) -> CopyResult<()> {
    let flags = O_SEARCH | O_CLOEXEC;
    let mut dir = openat(parent, path, flags, 0)?;
    let result = (|| {
        let mut current = identity(fstat(dir)?);
        loop {
            if current == source {
                return Err(Error::Descendant);
            }
            let parent = openat(dir, b"..", flags, 0)?;
            let closed = close(dir);
            dir = parent;
            closed?;
            let next = identity(fstat(dir)?);
            if next == current {
                return Ok(());
            }
            current = next;
        }
    })();
    let closed = close(dir);
    result.and(closed.map_err(Into::into))
}

fn with_fd<T>(fd: i32, action: impl FnOnce(i32) -> CopyResult<T>) -> CopyResult<T> {
    let result = action(fd);
    let closed = close(fd);
    result.and_then(|value| closed.map(|()| value).map_err(Into::into))
}

fn preserve(fd: i32, src: Stat) -> CopyResult<()> {
    let dst = fstat(fd)?;
    let owner = (dst.st_uid, dst.st_gid) == (src.st_uid, src.st_gid)
        || fchown(fd, src.st_uid, src.st_gid).is_ok();
    let mut mode = src.st_mode & 0o7777;
    if !owner {
        mode &= !(S_ISUID | S_ISGID);
    }
    let modified = fchmod(fd, mode);
    let times = futimens(fd, Some([src.st_atim, src.st_mtim]));
    modified.and(times).map_err(Into::into)
}

fn approve(target: &[u8]) -> CopyResult<bool> {
    write_all(2, b"cp: overwrite ")?;
    write_all(2, target)?;
    write_all(2, b"? ")?;
    Ok(read_confirmation()?)
}

fn report(path: &[u8], error: Error) -> i32 {
    let message: &[u8] = match error {
        Error::NotDirectory | Error::Os(ENOTDIR) => b"destination is not a directory",
        Error::SourceDirectory => b"is a directory (use -R)",
        Error::Same => b"source and destination are the same file",
        Error::Descendant => b"cannot copy a directory into itself",
        Error::Cycle => b"directory cycle",
        Error::Changed => b"file changed during copy",
        Error::Unsupported => b"unsupported file type",
        Error::Os(ENOENT) => b"source or destination path does not exist",
        Error::Os(ENOSPC) => b"no space left on destination",
        Error::Os(EACCES | EPERM) => b"permission denied",
        Error::Os(_) => b"cannot copy file or preserve its metadata",
    };
    diagnostic(b"cp", path, message);
    1
}
