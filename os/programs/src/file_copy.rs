//! Physical and logical file copying through the guest filesystem interface.
use crate::io::{LocalizedConfirmation, diagnostic, write_all};
use dcpu32_user::{
    allocator::Buffer, close, dirent::{DirEntry, directory_position}, fchmod, fchmodat, fchown, fcntl,
    fchownat, fstat, fstatat, ftruncate, futimens, getpid, renameat,
    lseek, mk_socket_at, mkfifoat, mkdirat, mknodat, openat, read, read_dir, readlinkat, symlinkat, unlinkat, utimensat,
    AT_REMOVEDIR, AT_SYMLINK_NOFOLLOW, EACCES, EEXIST, EFBIG, EINVAL, EISDIR, ENOENT, ENOSPC, ENOSYS, ENOTDIR, EOPNOTSUPP, ENXIO, EPERM, ESPIPE,
    F_DUPFD_CLOEXEC,
    O_CLOEXEC, O_CREAT, O_DIRECTORY, O_EXCL, O_NOFOLLOW, O_RDONLY, O_SEARCH, O_WRONLY,
    SEEK_DATA, SEEK_END, SEEK_HOLE, SEEK_SET,
    stat::{Stat, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK, S_ISGID, S_ISUID},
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

const READ_DIRECTORY: u32 = O_RDONLY | O_DIRECTORY | O_CLOEXEC;
const SEARCH_DIRECTORY: u32 = O_SEARCH | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC;

struct DirectoryFd(i32);

impl DirectoryFd {
    fn open(parent: i32, name: &[u8], flags: u32) -> CopyResult<Self> {
        Ok(Self(openat(parent, name, flags, 0)?))
    }

    fn reopen(&self, name: &[u8], flags: u32, expected: Stat) -> CopyResult<Self> {
        let opened = Self::open(self.0, name, flags)?;
        if identity(fstat(opened.0)?) != identity(expected) {
            return Err(Error::Changed);
        }
        Ok(opened)
    }
}

impl Drop for DirectoryFd {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

struct Directories {
    source: DirectoryFd,
    target: DirectoryFd,
}

#[derive(Clone, Copy)]
struct Level {
    entry: DirEntry,
    source: Stat,
    target: Stat,
    created: bool,
    cursor: u64,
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
    confirmation: Option<LocalizedConfirmation>,
    mask: u32,
    buffer: [u8; 4096],
    pub failed: bool,
    moving: bool,
}

impl Copier {
    pub fn new(options: Options, mask: u32, confirmation: Option<LocalizedConfirmation>) -> Self {
        Self { options, confirmation, mask, buffer: [0; 4096], failed: false, moving: false }
    }

    pub fn entry(&mut self, pair: Pair<'_>) {
        self.copy_entry(pair, None);
    }

    fn copy_entry(&mut self, pair: Pair<'_>, expected: Option<Identity>) {
        let result = self.copy(pair, &[], expected)
            .and_then(|directory| match directory {
                Some((fds, root)) => self.walk(fds, root, pair),
                None => Ok(()),
            });
        if let Err(error) = result { self.report(pair.source, error); }
    }

    fn report(&mut self, source: &[u8], error: Error) {
        report_for(self.program(), source, error);
        self.failed = true;
    }

    fn copy(&mut self, pair: Pair<'_>, ancestors: &[Level],
            expected: Option<Identity>) -> CopyResult<Option<(Directories, Level)>> {
        let follow = match self.options.links {
            Links::Default => !self.options.recursive,
            Links::Operands => ancestors.is_empty(),
            Links::Follow => true,
            Links::Physical => false,
        };
        let src = fstatat(pair.source_dir, pair.source, if follow { 0 } else { AT_SYMLINK_NOFOLLOW })?;
        if expected.is_some_and(|id| id != identity(src)) {
            return Err(Error::Changed);
        }
        let kind = src.st_mode & S_IFMT;
        if kind == S_IFREG || (!self.options.recursive && stream_kind(kind)) {
            return self.contents(pair, src, follow).map(|()| None);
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
            S_IFDIR if self.options.recursive => {
                self.directory(pair, src, dst, follow, ancestors).map(Some)
            }
            S_IFDIR => Err(Error::SourceDirectory),
            S_IFLNK if !follow => self.symbolic(pair, src, dst).map(|()| None),
            S_IFIFO | S_IFSOCK | S_IFCHR | S_IFBLK if self.options.recursive => {
                self.special(pair, src, dst).map(|()| None)
            }
            _ => Err(Error::Unsupported),
        }
    }

    fn permissions(&self, src: Stat) -> u32 {
        src.st_mode & 0o777 & if self.options.preserve { 0o777 } else { !self.mask }
    }

    fn directory(&mut self, pair: Pair<'_>, src: Stat, dst: Option<Stat>, follow: bool,
                 ancestors: &[Level]) -> CopyResult<(Directories, Level)> {
        if dst.is_some_and(|dst| dst.st_mode & S_IFMT != S_IFDIR) {
            return Err(Error::NotDirectory);
        }
        let source = identity(src);
        if ancestors.iter().any(|level| identity(level.source) == source) {
            return Err(Error::Cycle);
        }
        if ancestors.is_empty() || self.options.links == Links::Follow {
            let path = if dst.is_some() { pair.target } else { split_name(pair.target).0 };
            guard_destination(pair.target_dir, path, source)?;
        }
        let flags = READ_DIRECTORY | if follow { 0 } else { O_NOFOLLOW };
        let from = DirectoryFd::open(pair.source_dir, pair.source, flags)?;
        if identity(fstat(from.0)?) != source {
            return Err(Error::Changed);
        }
        let created = dst.is_none();
        if created {
            mkdirat(pair.target_dir, pair.target, self.permissions(src) | 0o700)?;
        }
        let to = DirectoryFd::open(pair.target_dir, pair.target, SEARCH_DIRECTORY)?;
        let opened = fstat(to.0)?;
        if identity(opened) == source || dst.is_some_and(|dst| identity(dst) != identity(opened)) {
            return Err(Error::Changed);
        }
        Ok((Directories { source: from, target: to },
            Level { entry: DirEntry::EMPTY, source: src, target: opened, created, cursor: 0 }))
    }

    fn walk(&mut self, mut fds: Directories, root: Level, operand: Pair<'_>) -> CopyResult<()> {
        let anchor = DirectoryFd(fcntl(fds.source.0, F_DUPFD_CLOEXEC, 0)?);
        let flags = READ_DIRECTORY | if self.options.links == Links::Follow { 0 } else { O_NOFOLLOW };
        let mut levels = Buffer::new();
        levels.extend(&[root])?;
        let mut entry = DirEntry::EMPTY;
        loop {
            let depth = levels.len() - 1;
            let level = levels[depth];
            match read_dir(fds.source.0, core::slice::from_mut(&mut entry), 0) {
                Ok(0) => {}
                Err(error) => {
                    let name = if depth == 0 { operand.source } else { level.entry.name() };
                    self.report(name, error.into());
                }
                Ok(_) => {
                    if matches!(entry.name(), b"." | b"..") {
                        continue;
                    }
                    let pair = Pair::new(fds.source.0, entry.name(), fds.target.0, entry.name());
                    let child = self.copy(pair, &levels, None);
                    match child {
                        Ok(Some((next, mut level))) => {
                            level.entry = entry;
                            let descend = directory_position(fds.source.0, None)
                                .and_then(|cursor| {
                                    levels[depth].cursor = cursor;
                                    levels.extend(&[level])
                                });
                            match descend {
                                Ok(()) => fds = next,
                                Err(error) => {
                                    let _ = self.finish_directory(&next, level, entry.name());
                                    self.report(entry.name(), error.into());
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(error) => self.report(entry.name(), error),
                    }
                    continue;
                }
            }
            let name = if depth == 0 { operand.target } else { level.entry.name() };
            if let Err(error) = self.finish_directory(&fds, level, name) {
                self.report(name, error);
            }
            if depth == 0 {
                return Ok(());
            }
            levels.truncate(depth);
            let parent = levels[depth - 1];
            let source = fds.source.reopen(b"..", READ_DIRECTORY | O_NOFOLLOW, parent.source)
                // A followed link or a directory without search permission can require the saved path.
                .or_else(|_| reopen_source(&anchor, &levels, flags))?;
            directory_position(source.0, Some(parent.cursor))?;
            let target = fds.target.reopen(b"..", SEARCH_DIRECTORY, parent.target)?;
            fds = Directories { source, target };
        }
    }

    fn finish_directory(&self, fds: &Directories, level: Level, name: &[u8]) -> CopyResult<()> {
        if self.options.preserve {
            self.metadata(name, preserve(fds.target.0, level.source, self.moving))
        } else if level.created && (level.target.st_mode & 0o777) != self.permissions(level.source) {
            fchmod(fds.target.0, self.permissions(level.source) | (level.target.st_mode & S_ISGID))
                .map_err(Into::into)
        } else {
            Ok(())
        }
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
        if (dst.is_some() || leaf.is_some()) && !self.approve(pair.target)? {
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
            if !self.approve(pair.target)? {
                return Ok(());
            }
        }
        let count = readlinkat(pair.source_dir, pair.source, &mut self.buffer)?;
        if identity(fstatat(pair.source_dir, pair.source, AT_SYMLINK_NOFOLLOW)?) != identity(src) {
            return Err(Error::Changed);
        }
        let create = |at: Pair<'_>| -> CopyResult<CopyResult<()>> {
            symlinkat(&self.buffer[..count], at.target_dir, at.target)?;
            let metadata = if self.options.preserve {
                let owner = fchownat(at.target_dir, at.target, src.st_uid, src.st_gid, AT_SYMLINK_NOFOLLOW);
                let times = utimensat(at.target_dir, at.target, Some([src.st_atim, src.st_mtim]), AT_SYMLINK_NOFOLLOW);
                self.metadata(pair.target, times.and(if self.moving { owner } else { Ok(()) }).map_err(Into::into))
            } else {
                Ok(())
            };
            // Publish an already created link even if preserving attributes fails.
            Ok(metadata)
        };
        match dst {
            Some(dst) => self.replace_leaf(pair, dst, create)?,
            None => create(pair)?,
        }
    }

    fn special(&mut self, pair: Pair<'_>, src: Stat, dst: Option<Stat>) -> CopyResult<()> {
        if let Some(dst) = dst {
            if dst.st_mode & S_IFMT == S_IFDIR {
                return Err(EISDIR.into());
            }
            if !self.approve(pair.target)? {
                return Ok(());
            }
            if self.options.force {
                return self.replace_leaf(pair, dst, |staged| self.create_special(staged, src));
            }
        }
        self.create_special(pair, src)
    }

    fn approve(&mut self, target: &[u8]) -> CopyResult<bool> {
        let Some(confirmation) = &mut self.confirmation else { return Ok(true); };
        write_all(2, b"cp: overwrite ")?;
        write_all(2, target)?;
        write_all(2, b"? ")?;
        Ok(confirmation.read_from(0)?)
    }

    fn replace_leaf<T>(
        &self, pair: Pair<'_>, dst: Stat, create: impl FnOnce(Pair<'_>) -> CopyResult<T>,
    ) -> CopyResult<T> {
        let (parent, name) = split_name(pair.target);
        let parent = DirectoryFd::open(pair.target_dir, parent, O_SEARCH | O_CLOEXEC)?;
        let temporary = temporary_directory(parent.0, b"cp")?;
        let opened = DirectoryFd::open(parent.0, &temporary, SEARCH_DIRECTORY)
            .and_then(|stage| Ok((identity(fstat(stage.0)?), stage)));
        let (stage_id, stage) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                let _ = unlinkat(parent.0, &temporary, AT_REMOVEDIR);
                return Err(error);
            }
        };
        let item = b"entry";
        let result = (|| {
            let staged = Pair::new(pair.source_dir, pair.source, stage.0, item);
            let value = create(staged)?;
            if identity(fstatat(parent.0, name, AT_SYMLINK_NOFOLLOW)?) != identity(dst) {
                return Err(Error::Changed);
            }
            renameat(stage.0, item, parent.0, name)?;
            Ok(value)
        })();
        if result.is_err() {
            let _ = unlinkat(stage.0, item, 0);
        }
        drop(stage);
        let named = fstatat(parent.0, &temporary, AT_SYMLINK_NOFOLLOW).map(identity);
        let cleanup = if named == Ok(stage_id) {
            unlinkat(parent.0, &temporary, AT_REMOVEDIR).map_err(Into::into)
        } else {
            Err(Error::Changed)
        };
        result.and_then(|value| cleanup.map(|()| value))
    }

    fn create_special(&self, pair: Pair<'_>, src: Stat) -> CopyResult<()> {
        let mode = self.permissions(src);
        match src.st_mode & S_IFMT {
            S_IFSOCK => mk_socket_at(pair.target_dir, pair.target, mode)?,
            S_IFIFO => mkfifoat(pair.target_dir, pair.target, mode)?,
            kind => mknodat(pair.target_dir, pair.target, kind | mode, src.st_rdev)?,
        }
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
        force: false, preserve: true, recursive: true, links: Links::Physical,
    }, 0, None);
    copy.moving = true;
    copy.copy_entry(pair, Some(identity(source)));
    !copy.failed
}

fn identity(info: Stat) -> Identity { (info.st_dev, info.st_ino) }

fn reopen_source(anchor: &DirectoryFd, levels: &[Level], flags: u32) -> CopyResult<DirectoryFd> {
    let mut source = anchor.reopen(b".", READ_DIRECTORY, levels[0].source)?;
    for level in &levels[1..] {
        source = source.reopen(level.entry.name(), flags, level.source)?;
    }
    Ok(source)
}

fn stream_kind(mode: u32) -> bool {
    matches!(mode & S_IFMT, S_IFIFO | S_IFCHR | S_IFBLK)
}

pub fn temporary_directory(parent: i32, prefix: &[u8; 2]) -> Result<[u8; 15], u32> {
    let mut name = *b".cp-00000000-00";
    name[1..3].copy_from_slice(prefix);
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

pub fn report(path: &[u8], error: Error) -> i32 {
    report_for(b"cp", path, error)
}

fn report_for(program: &[u8], path: &[u8], error: Error) -> i32 {
    let message: &[u8] = match error {
        Error::NotDirectory | Error::Os(ENOTDIR) => b"destination is not a directory",
        Error::SourceDirectory => b"is a directory (use -R)",
        Error::Os(EISDIR) => b"destination is a directory",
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
