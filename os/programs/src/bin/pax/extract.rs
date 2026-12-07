//! Restore entries below a directory descriptor without following parent symlinks.
use super::{
    NAME, Options,
    archive::{Kind, Member},
    create::{Identity, Source, identity},
    stream::Fd,
};
use alloc::{format, vec::Vec};
use dcpu32_programs::{io::{diagnostic, write_all}, path::with_path_at};
use dcpu32_user::{
    AT_FDCWD, AT_SYMLINK_FOLLOW, AT_SYMLINK_NOFOLLOW, EEXIST, EINVAL, ENOENT, ENOSPC, EOVERFLOW, O_CLOEXEC,
    O_CREAT, O_DIRECTORY, O_EXCL, O_NOFOLLOW, O_SEARCH, O_WRONLY, current_umask, fchmodat,
    fchownat, fstatat, getpid, linkat, mkdirat, mkfifoat, mknodat, openat, renameat,
    stat::{
        S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_ISGID, S_ISUID, S_ISVTX, Timespec, UTIME_OMIT,
    },
    symlinkat, unlinkat, utimensat,
};

pub(super) fn clean(name: &[u8], allow_absolute: bool) -> Result<Vec<u8>, u32> {
    if name.is_empty() || name.contains(&0) || (!allow_absolute && name.starts_with(b"/")) {
        return Err(EINVAL);
    }
    let mut result = Vec::new();
    for component in name.split(|&byte| byte == b'/') {
        if matches!(component, b"" | b".") {
            continue;
        }
        if component == b".." {
            return Err(EINVAL);
        }
        if !result.is_empty() {
            result.push(b'/');
        }
        result.extend_from_slice(component);
    }
    if result.is_empty() {
        result.push(b'.');
    }
    Ok(result)
}

pub(super) struct Extractor<'a> {
    options: &'a Options,
    root: Fd,
    directories: Vec<Member>,
    pending: Vec<Member>,
    serial: u32,
    pid: u32,
    mask: u32,
    progress_pending: bool,
    pub failed: bool,
}

impl<'a> Extractor<'a> {
    pub fn new(path: &[u8], options: &'a Options) -> Result<Self, u32> {
        let root = Fd(openat(
            AT_FDCWD,
            path,
            O_SEARCH | O_DIRECTORY | O_CLOEXEC,
            0,
        )?);
        Ok(Self {
            options,
            root,
            directories: Vec::new(),
            pending: Vec::new(),
            serial: 0,
            pid: getpid()?,
            mask: current_umask()?,
            progress_pending: false,
            failed: false,
        })
    }

    pub fn name_limits(&self) -> (usize, usize) {
        super::invalid::limits(self.root.0)
    }

    pub fn newer_than_destination(&self, member: &Member) -> bool {
        clean(&member.name, false)
            .and_then(|name| {
                let (dir, base) = parent(self.root.0, &name, false)?;
                fstatat(dir.0, base, AT_SYMLINK_NOFOLLOW)
            })
            .map_or(true, |info| newer(member.mtime, info.st_mtim))
    }

    pub fn file_identity(&self, name: &[u8]) -> Option<Identity> {
        let name = clean(name, false).ok()?;
        let (dir, base) = parent(self.root.0, &name, false).ok()?;
        let info = fstatat(dir.0, base, AT_SYMLINK_NOFOLLOW).ok()?;
        matches!(info.st_mode & S_IFMT, S_IFREG | S_IFLNK | S_IFIFO | S_IFCHR | S_IFBLK)
            .then_some(identity(&info))
    }

    pub fn receive(
        &mut self,
        member: &Member,
        source: Option<&Source<'_>>,
        data: impl FnOnce(Option<i32>) -> Result<(), u32>,
    ) -> Result<bool, u32> {
        let received = self.receive_member(member, source, data);
        let progress = self.finish_progress();
        let installed = received?;
        progress?;
        Ok(installed)
    }

    fn receive_member(
        &mut self,
        member: &Member,
        source: Option<&Source<'_>>,
        data: impl FnOnce(Option<i32>) -> Result<(), u32>,
    ) -> Result<bool, u32> {
        let name = match clean(&member.name, false) {
            Ok(name) => name,
            Err(_) => {
                self.error(&member.name, b"unsafe archive pathname");
                return data(None).map(|()| false);
            }
        };
        if member.kind == Kind::Directory && name == b"." {
            return data(None).map(|()| false);
        }
        let (parent, base) = match parent(self.root.0, &name, true) {
            Ok(path) => path,
            Err(_) => {
                self.error(&member.name, b"cannot open destination directory");
                return data(None).map(|()| false);
            }
        };
        let existing = match fstatat(parent.0, base, AT_SYMLINK_NOFOLLOW) {
            Ok(info) => Some(info),
            Err(ENOENT) => None,
            Err(_) => {
                self.error(&member.name, b"cannot stat destination");
                return data(None).map(|()| false);
            }
        };
        if let Some(info) = existing {
            if source.is_some_and(|source| identity(source.info) == identity(&info)) {
                self.error(&member.name, b"source and destination are the same file");
                return data(None).map(|()| false);
            }
            if self.options.keep || self.options.update && !newer(member.mtime, info.st_mtim) {
                return data(None).map(|()| false);
            }
        }
        if self.options.verbose {
            write_all(2, &member.name)?;
            self.progress_pending = true;
        }
        if member.kind == Kind::Directory {
            data(None)?;
            if existing.is_none_or(|info| info.st_mode & S_IFMT != S_IFDIR) {
                if mkdirat(parent.0, base, 0o777).is_err() {
                    self.error(&member.name, b"cannot create directory");
                    return Ok(false);
                }
            }
            let mut member = member.clone();
            member.name = name;
            self.directories.retain(|entry| entry.name != member.name);
            self.directories.push(member);
            return Ok(false);
        }
        if let Some(source) = source.filter(|_| {
            self.options.link_copy
                && (member.kind == Kind::Hardlink || member.kind.tracks_links())
        }) {
            if let Ok(temporary) = self.stage_source_link(source, parent.0) {
                if let Err(error) = data(None) {
                    let _ = unlinkat(parent.0, &temporary, 0);
                    return Err(error);
                }
                return match self.publish(parent.0, &temporary, base) {
                    Ok(published) => Ok(published && member.kind.tracks_links()),
                    Err(_) => {
                        self.error(&member.name, b"cannot publish destination link");
                        Ok(false)
                    }
                };
            }
        }
        if member.kind == Kind::Hardlink {
            data(None)?;
            match self.hardlink(parent.0, base, &member.target) {
                Ok(installed) => return Ok(installed),
                Err(ENOENT) => {
                    let mut member = member.clone();
                    member.name = name;
                    self.pending.push(member);
                }
                Err(_) => self.error(&member.name, b"cannot restore hard link"),
            }
            return Ok(false);
        }
        if (member.kind == Kind::Fifo
            && existing.is_some_and(|info| info.st_mode & S_IFMT == S_IFIFO))
            || member.kind == Kind::Unsupported
        {
            if member.kind == Kind::Unsupported {
                self.error(&member.name, b"unsupported file type");
            }
            return data(None).map(|()| false);
        }

        let (temporary, fd) = match self.stage(|name| match member.kind {
            Kind::File => openat(
                parent.0,
                name,
                O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW | O_CLOEXEC,
                0o600,
            )
            .map(|fd| Some(Fd(fd))),
            Kind::Symlink => symlinkat(&member.target, parent.0, name).map(|()| None),
            Kind::Fifo => mkfifoat(parent.0, name, 0o600).map(|()| None),
            kind => {
                let (mode, number) = kind.device().ok_or(EINVAL)?;
                mknodat(parent.0, name, mode | 0o600, number.ok_or(EOVERFLOW)?).map(|()| None)
            }
        }) {
            Ok(stage) => stage,
            Err(_) => {
                self.error(&member.name, b"cannot create destination member");
                return data(None).map(|()| false);
            }
        };
        let consumed = data(fd.as_ref().map(|fd| fd.0));
        let closed = fd.map_or(Ok(()), Fd::close);
        if consumed.is_ok() && closed.is_ok() {
            if !self.metadata(parent.0, &temporary, member) {
                self.error(&member.name, b"cannot preserve all file attributes");
            }
            match self.publish(parent.0, &temporary, base) {
                Ok(published) => return Ok(published && member.kind.tracks_links()),
                Err(_) => self.error(&member.name, b"cannot publish destination member"),
            }
        } else {
            if closed.is_err() {
                self.error(&member.name, b"cannot close destination member");
            }
            let _ = unlinkat(parent.0, &temporary, 0);
        }
        consumed.map(|()| false)
    }

    pub fn finish(&mut self) {
        let mut pending = core::mem::take(&mut self.pending);
        while !pending.is_empty() {
            let count = pending.len();
            pending.retain(|member| {
                let restored = parent(self.root.0, &member.name, false)
                    .and_then(|(dir, base)| self.hardlink(dir.0, base, &member.target));
                match restored {
                    Ok(_) => false,
                    Err(ENOENT) => true,
                    Err(_) => {
                        self.error(&member.name, b"cannot restore hard link");
                        false
                    }
                }
            });
            if pending.len() == count {
                for member in pending {
                    self.error(&member.name, b"archive hard-link target was not extracted");
                    diagnostic(NAME, &member.target, b"hard-link target");
                }
                break;
            }
        }
        let mut directories = core::mem::take(&mut self.directories);
        // Give children their final permissions before restricting their parents.
        directories.sort_by_key(|member| member.name.iter().filter(|&&byte| byte == b'/').count());
        for member in directories.iter().rev() {
            if !parent(self.root.0, &member.name, false)
                .is_ok_and(|(dir, base)| self.metadata(dir.0, base, member))
            {
                self.error(&member.name, b"cannot preserve directory attributes");
            }
        }
    }

    fn metadata(&self, parent: i32, name: &[u8], member: &Member) -> bool {
        let mut success = true;
        let mut mode = member.mode & 0o777;
        if self.options.mode && member.kind == Kind::Directory {
            mode |= member.mode & S_ISVTX;
        }
        if self.options.owner {
            let restored =
                fchownat(parent, name, member.uid, member.gid, AT_SYMLINK_NOFOLLOW).is_ok();
            success &= restored;
            if restored && self.options.mode && member.uid != u32::MAX && member.gid != u32::MAX {
                mode |= member.mode & (S_ISUID | S_ISGID);
            }
        }
        if !self.options.mode {
            mode &= !self.mask;
        }
        if member.kind != Kind::Symlink {
            success &= fchmodat(parent, name, mode, AT_SYMLINK_NOFOLLOW).is_ok();
        }
        let omit = Timespec::new(0, UTIME_OMIT);
        let atime = if self.options.atime {
            member.atime.unwrap_or(omit)
        } else {
            omit
        };
        let mtime = if self.options.mtime {
            member.mtime
        } else {
            omit
        };
        if atime != omit || mtime != omit {
            success &= utimensat(parent, name, Some([atime, mtime]), AT_SYMLINK_NOFOLLOW).is_ok();
        }
        success
    }

    fn hardlink(&mut self, parent_fd: i32, name: &[u8], target: &[u8]) -> Result<bool, u32> {
        let target = clean(target, false)?;
        let (source, base) = parent(self.root.0, &target, false)?;
        let info = fstatat(source.0, base, AT_SYMLINK_NOFOLLOW)?;
        if !matches!(info.st_mode & S_IFMT, S_IFREG | S_IFLNK | S_IFIFO | S_IFCHR | S_IFBLK) {
            return Err(EINVAL);
        }
        if fstatat(parent_fd, name, AT_SYMLINK_NOFOLLOW)
            .is_ok_and(|existing| identity(&existing) == identity(&info))
        {
            return Ok(true);
        }
        let (temporary, ()) =
            self.stage(|temporary| linkat(source.0, base, parent_fd, temporary, 0))?;
        self.publish(parent_fd, &temporary, name)
    }

    fn stage_source_link(&mut self, source: &Source<'_>, dir: i32) -> Result<Vec<u8>, u32> {
        let flags = if source.follow { AT_SYMLINK_FOLLOW } else { 0 };
        let (temporary, ()) = self.stage(|name| {
            with_path_at(source.path, |from, base| linkat(from, base, dir, name, flags))
        })?;
        // Check the inode after linking in case the source name was replaced.
        if !fstatat(dir, &temporary, AT_SYMLINK_NOFOLLOW)
            .is_ok_and(|info| identity(&info) == identity(source.info))
        {
            unlinkat(dir, &temporary, 0)?;
            return Err(EINVAL);
        }
        Ok(temporary)
    }

    fn stage<T>(
        &mut self,
        mut create: impl FnMut(&[u8]) -> Result<T, u32>,
    ) -> Result<(Vec<u8>, T), u32> {
        for _ in 0..128 {
            self.serial = self.serial.checked_add(1).ok_or(ENOSPC)?;
            let name = format!(".pax.{}.{}", self.pid, self.serial).into_bytes();
            match create(&name) {
                Ok(result) => return Ok((name, result)),
                Err(EEXIST) => {}
                Err(error) => return Err(error),
            }
        }
        Err(EEXIST)
    }

    fn publish(&self, dir: i32, temporary: &[u8], name: &[u8]) -> Result<bool, u32> {
        let result = if self.options.keep {
            match linkat(dir, temporary, dir, name, 0) {
                Err(EEXIST) => Ok(false),
                result => result.map(|()| true),
            }
        } else {
            renameat(dir, temporary, dir, name).map(|()| true)
        };
        if self.options.keep || result.is_err() {
            let _ = unlinkat(dir, temporary, 0);
        }
        result
    }

    fn finish_progress(&mut self) -> Result<(), u32> {
        if core::mem::take(&mut self.progress_pending) {
            write_all(2, b"\n")?;
        }
        Ok(())
    }

    fn error(&mut self, name: &[u8], message: &[u8]) {
        let _ = self.finish_progress();
        diagnostic(NAME, name, message);
        self.failed = true;
    }
}

fn newer(first: Timespec, second: Timespec) -> bool {
    (first.tv_sec, first.tv_nsec) > (second.tv_sec, second.tv_nsec)
}

fn parent(root: i32, path: &[u8], create: bool) -> Result<(Fd, &[u8]), u32> {
    const FLAGS: u32 = O_SEARCH | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC;
    let mut dir = Fd(openat(root, b".", FLAGS, 0)?);
    let mut parts = path.split(|&byte| byte == b'/').peekable();
    while let Some(component) = parts.next() {
        if parts.peek().is_none() {
            return Ok((dir, component));
        }
        let fd = match openat(dir.0, component, FLAGS, 0) {
            Err(ENOENT) if create => {
                match mkdirat(dir.0, component, 0o777) {
                    Ok(()) | Err(EEXIST) => {}
                    Err(error) => return Err(error),
                }
                openat(dir.0, component, FLAGS, 0)?
            }
            result => result?,
        };
        dir = Fd(fd);
    }
    Err(EINVAL)
}
