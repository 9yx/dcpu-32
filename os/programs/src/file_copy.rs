//! Physical and logical file copying through the guest filesystem interface.
use crate::io::{diagnostic, read_confirmation, write_all};
use dcpu32_user::{
    close, dirent::DirEntry, fchmod, fchmodat, fchown, fchownat, fstat, fstatat, ftruncate, futimens,
    lseek, mkfifoat, mkdirat, openat, read, read_dir, readlinkat, symlinkat, unlinkat, utimensat,
    AT_SYMLINK_NOFOLLOW, EACCES, EFBIG, EINVAL, ENOENT, ENOSPC, ENOSYS, ENOTDIR, EOPNOTSUPP, ENXIO, EPERM, ESPIPE,
    O_CLOEXEC, O_CREAT, O_DIRECTORY, O_EXCL, O_NOFOLLOW, O_RDONLY, O_SEARCH, O_WRONLY,
    SEEK_DATA, SEEK_END, SEEK_HOLE, SEEK_SET,
    stat::{Stat, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_ISGID, S_ISUID},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Links {
    Default,
    Operands,
    Follow,
    Physical,
}

pub struct Options {
    pub force: bool,
    pub interactive: bool,
    pub preserve: bool,
    pub recursive: bool,
    pub links: Links,
}

#[derive(Clone, Copy)]
pub struct Pair<'a> {
    source_dir: i32,
    source: &'a [u8],
    target_dir: i32,
    target: &'a [u8],
}

impl<'a> Pair<'a> {
    pub const fn new(source_dir: i32, source: &'a [u8], target_dir: i32, target: &'a [u8]) -> Self {
        Self { source_dir, source, target_dir, target }
    }
}

type Identity = (u32, u64);
type CopyResult<T> = Result<T, Error>;

struct Ancestor<'a> {
    source: Identity,
    parent: Option<&'a Self>,
}

pub enum Error {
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

pub struct Copier {
    options: Options,
    mask: u32,
    buffer: [u8; 4096],
    pub failed: bool,
    moving: bool,
}

impl Copier {
    pub fn new(options: Options, mask: u32) -> Self {
        Self { options, mask, buffer: [0; 4096], failed: false, moving: false }
    }

    pub fn entry(&mut self, pair: Pair<'_>) {
        self.copy_entry(pair, None, None);
    }

    fn copy_entry(&mut self, pair: Pair<'_>, ancestors: Option<&Ancestor<'_>>, expected: Option<Identity>) {
        if let Err(error) = self.copy(pair, ancestors, expected) {
            report_for(self.program(), pair.source, error);
            self.failed = true;
        }
    }

    fn copy(&mut self, pair: Pair<'_>, ancestors: Option<&Ancestor<'_>>, expected: Option<Identity>) -> CopyResult<()> {
        let follow = match self.options.links {
            Links::Default => !self.options.recursive,
            Links::Operands => ancestors.is_none(),
            Links::Follow => true,
            Links::Physical => false,
        };
        let src = fstatat(pair.source_dir, pair.source, if follow { 0 } else { AT_SYMLINK_NOFOLLOW })?;
        if expected.is_some_and(|id| id != identity(src)) {
            return Err(Error::Changed);
        }
        let kind = src.st_mode & S_IFMT;
        if kind == S_IFREG || (!self.options.recursive && stream_kind(kind)) {
            return self.contents(pair, src, follow);
        }
        let dst = match fstatat(pair.target_dir, pair.target, AT_SYMLINK_NOFOLLOW) {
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
                        self.copy_entry(Pair::new(from, name, to, name), Some(&level), None);
                    }
                };
                let metadata = if self.options.preserve {
                    self.metadata(pair.target, preserve(to, src, self.moving))
                } else if created && (opened.st_mode & 0o777) != self.permissions(src) {
                    fchmod(to, self.permissions(src) | (opened.st_mode & S_ISGID)).map_err(Into::into)
                } else {
                    Ok(())
                };
                copied.and(metadata)
            })
        })
    }

    fn contents(&mut self, pair: Pair<'_>, src: Stat, follow: bool) -> CopyResult<()> {
        let resolved = fstatat(pair.target_dir, pair.target, 0);
        let leaf = if self.options.force || resolved.is_err() {
            match fstatat(pair.target_dir, pair.target, AT_SYMLINK_NOFOLLOW) {
                Ok(info) => Some(info),
                Err(ENOENT) => None,
                Err(error) => return Err(resolved.err().unwrap_or(error).into()),
            }
        } else {
            None
        };
        let dst = match resolved {
            Ok(info) => Some(info),
            Err(_) if leaf.is_some_and(|info| info.st_mode & S_IFMT == S_IFLNK) => None,
            Err(ENOENT) if leaf.is_none() => None,
            Err(ENOENT) => return Err(Error::Changed),
            Err(error) => return Err(error.into()),
        };
        if dst.is_some_and(|info| identity(info) == identity(src)) {
            return Err(Error::Same);
        }
        if dst.is_some_and(|dst| dst.st_mode & S_IFMT != S_IFREG && !stream_kind(dst.st_mode)) {
            return Err(Error::Unsupported);
        }
        if (dst.is_some() || leaf.is_some()) && self.options.interactive && !approve(pair.target)? {
            return Ok(());
        }
        let flags = O_RDONLY | O_CLOEXEC | if follow { 0 } else { O_NOFOLLOW };
        let from = openat(pair.source_dir, pair.source, flags, 0)?;
        with_fd(from, |from| {
            let source = fstat(from)?;
            if identity(source) != identity(src) || source.st_mode & S_IFMT != src.st_mode & S_IFMT {
                return Err(Error::Changed);
            }
            let (to, expected) = self.open_target(pair, dst, leaf, self.permissions(src))?;
            with_fd(to, |to| {
                let opened = fstat(to)?;
                if identity(opened) == identity(source) {
                    return Err(Error::Same);
                }
                if expected.is_some_and(|id| id != identity(opened)) {
                    return Err(Error::Changed);
                }
                let regular_target = opened.st_mode & S_IFMT == S_IFREG;
                if regular_target {
                    ftruncate(to, 0)?;
                } else if expected.is_none() || !stream_kind(opened.st_mode) {
                    return Err(Error::Changed);
                }
                if regular_target && source.st_mode & S_IFMT == S_IFREG {
                    self.copy_contents(from, to, source.st_size)?;
                } else {
                    // Streams receive every byte, including zeros in sparse extents.
                    self.copy_data(from, to, i64::MAX)?;
                }
                if self.options.preserve {
                    self.metadata(pair.target, preserve(to, src, self.moving))?;
                }
                Ok(())
            })
        })
    }

    fn copy_contents(&mut self, from: i32, to: i32, size: i64) -> Result<(), u32> {
        // Some virtual regular files advertise zero bytes but return a stream.
        if size <= 0 {
            return self.copy_data(from, to, i64::MAX).map(|_| ());
        }

        let mut position = 0;
        while position < size {
            let hole = match lseek(from, position, SEEK_HOLE) {
                Ok(hole) if (position..size).contains(&hole) => hole,
                Ok(_) => break,
                Err(EINVAL | ENOSYS | EOPNOTSUPP | ENXIO | ESPIPE) => {
                    return self.copy_data(from, to, i64::MAX).map(|_| ());
                }
                Err(error) => return Err(error),
            };
            if hole != position {
                lseek(from, position, SEEK_SET)?;
                if !self.copy_data(from, to, hole - position)? {
                    return Ok(());
                }
            }

            position = match lseek(from, hole, SEEK_DATA) {
                Ok(data) => data,
                Err(ENXIO) => {
                    // A seek alone cannot publish the length of a trailing hole.
                    let end = lseek(from, 0, SEEK_END)?;
                    return if end > hole { ftruncate(to, end) } else { Ok(()) };
                }
                Err(EINVAL | ENOSYS | EOPNOTSUPP | ESPIPE) => {
                    return self.copy_data(from, to, i64::MAX).map(|_| ());
                }
                Err(error) => return Err(error),
            };
            if position == hole {
                break;
            }
            lseek(to, position, SEEK_SET)?;
        }

        lseek(from, position, SEEK_SET)?;
        self.copy_data(from, to, i64::MAX).map(|_| ())
    }

    /// Return whether the requested extent was copied before encountering EOF.
    fn copy_data(&mut self, from: i32, to: i32, mut length: i64) -> Result<bool, u32> {
        while length > 0 {
            let limit = length.min(self.buffer.len() as i64) as usize;
            let count = read(from, &mut self.buffer[..limit])?;
            if count == 0 {
                return Ok(false);
            }
            write_all(to, &self.buffer[..count])?;
            length -= count as i64;
        }
        Ok(true)
    }

    fn open_target(&self, pair: Pair<'_>, dst: Option<Stat>, leaf: Option<Stat>, mode: u32)
        -> CopyResult<(i32, Option<Identity>)> {
        let flags = O_WRONLY | O_CLOEXEC;
        let create = flags | O_CREAT | O_EXCL;
        let open_flags = match (dst, leaf) {
            (Some(_), _) => flags,
            (None, Some(_)) => flags | O_CREAT,
            (None, None) => create,
        };
        match openat(pair.target_dir, pair.target, open_flags, mode) {
            Ok(fd) => return Ok((fd, dst.map(identity))),
            Err(error) if !self.options.force || leaf.is_none() => return Err(error.into()),
            Err(_) => (),
        }
        let current = fstatat(pair.target_dir, pair.target, AT_SYMLINK_NOFOLLOW)?;
        if Some(identity(current)) != leaf.map(identity) {
            return Err(Error::Changed);
        }
        unlinkat(pair.target_dir, pair.target, 0)?;
        let fd = openat(pair.target_dir, pair.target, create, mode)?;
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
            let owner = fchownat(pair.target_dir, pair.target, src.st_uid, src.st_gid, AT_SYMLINK_NOFOLLOW);
            let times = utimensat(pair.target_dir, pair.target, Some([src.st_atim, src.st_mtim]), AT_SYMLINK_NOFOLLOW);
            self.metadata(pair.target, times.and(if self.moving { owner } else { Ok(()) }).map_err(Into::into))?;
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
            let owner = fchownat(pair.target_dir, pair.target, src.st_uid, src.st_gid, flags);
            if owner.is_err() {
                mode &= !(S_ISUID | S_ISGID);
            }
            let permissions = fchmodat(pair.target_dir, pair.target, mode, flags);
            let times = utimensat(pair.target_dir, pair.target, Some([src.st_atim, src.st_mtim]), flags);
            self.metadata(pair.target, permissions.and(times)
                .and(if self.moving { owner } else { Ok(()) }).map_err(Into::into))?;
        }
        Ok(())
    }

    fn program(&self) -> &'static [u8] {
        if self.moving { b"mv" } else { b"cp" }
    }

    fn metadata(&self, target: &[u8], result: CopyResult<()>) -> CopyResult<()> {
        if self.moving && result.is_err() {
            diagnostic(b"mv", target, b"cannot preserve all file metadata");
            return Ok(());
        }
        result
    }
}

/// Duplicate the source physically under a new name before committing a move.
pub fn copy_for_move(pair: Pair<'_>, source: Stat) -> bool {
    let mut copy = Copier::new(Options {
        force: false, interactive: false, preserve: true, recursive: true, links: Links::Physical,
    }, 0);
    copy.moving = true;
    copy.copy_entry(pair, None, Some(identity(source)));
    !copy.failed
}

fn identity(info: Stat) -> Identity { (info.st_dev, info.st_ino) }

fn stream_kind(mode: u32) -> bool {
    matches!(mode & S_IFMT, S_IFIFO | S_IFCHR | S_IFBLK)
}

pub fn split_name(path: &[u8]) -> (&[u8], &[u8]) {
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

fn preserve(fd: i32, src: Stat, moving: bool) -> CopyResult<()> {
    let dst = fstat(fd)?;
    let owner = if (dst.st_uid, dst.st_gid) == (src.st_uid, src.st_gid) {
        Ok(())
    } else {
        fchown(fd, src.st_uid, src.st_gid)
    };
    let mut mode = src.st_mode & 0o7777;
    if owner.is_err() {
        mode &= !(S_ISUID | S_ISGID);
    }
    let modified = fchmod(fd, mode);
    let times = futimens(fd, Some([src.st_atim, src.st_mtim]));
    modified.and(times).and(if moving { owner } else { Ok(()) }).map_err(Into::into)
}

fn approve(target: &[u8]) -> CopyResult<bool> {
    write_all(2, b"cp: overwrite ")?;
    write_all(2, target)?;
    write_all(2, b"? ")?;
    Ok(read_confirmation()?)
}

pub fn report(path: &[u8], error: Error) -> i32 {
    report_for(b"cp", path, error)
}

fn report_for(program: &[u8], path: &[u8], error: Error) -> i32 {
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
        Error::Os(EFBIG) => b"destination file exceeds file size limit",
        Error::Os(EACCES | EPERM) => b"permission denied",
        Error::Os(_) => b"cannot copy file or preserve its metadata",
    };
    diagnostic(program, path, message);
    1
}
