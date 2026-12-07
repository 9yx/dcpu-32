//! POSIX directory traversal over the guest filesystem client.
use core::{ffi::CStr, mem::MaybeUninit};

use crate::{
    allocator::Buffer,
    client::{directory_position, open_internal as open, openat_internal as openat},
    chdir, close, dirent::DirEntry, fchdir, fstat, fstatat, getcwd, read_dir,
    AT_FDCWD, AT_SYMLINK_NOFOLLOW,
    stat::{Stat, S_IFDIR, S_IFLNK, S_IFMT}, EACCES, EAGAIN, EINVAL, EIO, EMFILE, ENAMETOOLONG,
    ENOENT, ENOTDIR, ERANGE, O_CLOEXEC, O_CLOFORK, O_DIRECTORY, O_NOFOLLOW, O_RDONLY, O_SEARCH, PATH_MAX,
};

pub const FTW_PHYS: u32 = 1;
pub const FTW_MOUNT: u32 = 2;
pub const FTW_CHDIR: u32 = 4;
pub const FTW_DEPTH: u32 = 8;
pub const FTW_XDEV: u32 = 16;

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Visit {
    File = 0,
    Directory = 1,
    Unreadable = 2,
    NoStat = 3,
    Symlink = 4,
    DirectoryAfter = 5,
    Dangling = 6,
    Cycle,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Control {
    Continue,
    Prune,
    Stop(i32),
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Location {
    pub base: i32,
    pub level: i32,
}

/// An access path valid for the duration of a traversal callback.
/// The callback must leave any supplied descriptor open.
#[derive(Clone, Copy)]
pub enum Target<'a> {
    Entry { directory: i32, name: &'a [u8] },
    Directory(i32),
}

/// Walk a tree with at most one open directory. Return the first nonzero
/// callback result, or zero after visiting the tree. The reported path starts
/// with the supplied operand, even when callbacks use FTW_CHDIR.
pub fn walk(
    root: &[u8], flags: u32, callback: impl FnMut(&CStr, &Stat, Visit, Location) -> i32,
) -> Result<i32, u32> {
    walk_with_limit(root, flags, 1, callback)
}

pub(crate) fn walk_with_limit(
    root: &[u8], flags: u32, fd_limit: usize,
    mut callback: impl FnMut(&CStr, &Stat, Visit, Location) -> i32,
) -> Result<i32, u32> {
    traverse(root, flags, false, fd_limit >= 2, false, false, |path, info, visit, position, _| {
        let visit = match visit {
            Visit::Cycle if flags & FTW_DEPTH != 0 => return Control::Continue,
            Visit::Cycle => Visit::Directory,
            visit => visit,
        };
        let status = callback(path, info, visit, position);
        if status == 0 { Control::Continue } else { Control::Stop(status) }
    })
}

/// Traversal with pruning, cycle notifications and optional root-only link following.
/// Pruning is effective on preorder directory visits. A stat-able root
/// that cannot be opened for listing is reported as an unreadable visit,
/// allowing the callback to decide whether pruning makes this an error.
/// Reopening a long path may temporarily require a second directory descriptor.
pub fn walk_tree(
    root: &[u8], flags: u32, follow_root: bool,
    mut callback: impl FnMut(&CStr, &Stat, Visit, Location) -> Control,
) -> Result<i32, u32> {
    traverse(root, flags, follow_root, true, false, true, |path, info, visit, location, _| {
        callback(path, info, visit, location)
    })
}

/// Walk with descriptor-relative access to the reported entry.
/// Permission failure opening the root is returned to the caller.
pub fn walk_tree_at(
    root: &[u8], flags: u32, follow_root: bool,
    callback: impl FnMut(&CStr, &Stat, Visit, Location, Target<'_>) -> Control,
) -> Result<i32, u32> {
    traverse(root, flags, follow_root, true, true, false, callback)
}

fn traverse(
    root: &[u8], flags: u32, follow_root: bool, allow_pair: bool, keep_descriptor: bool,
    report_unreadable_root: bool,
    callback: impl FnMut(&CStr, &Stat, Visit, Location, Target<'_>) -> Control,
) -> Result<i32, u32> {
    if flags & !(FTW_PHYS | FTW_MOUNT | FTW_CHDIR | FTW_DEPTH | FTW_XDEV) != 0 || root.contains(&0) {
        return Err(EINVAL);
    }
    if root.is_empty() {
        return Err(ENOENT);
    }
    let mut saved_cwd = [0; PATH_MAX];
    let mut anchor = None;
    let cwd = if flags & FTW_CHDIR != 0 {
        match getcwd(&mut saved_cwd) {
            Ok(cwd) if !allow_pair || root.starts_with(b"/") || root.len() < PATH_MAX - cwd.len() - 1 => cwd,
            Ok(_) | Err(ERANGE | ENAMETOOLONG) if allow_pair => {
                // Reserve one descriptor for the original directory. FTW_CHDIR
                // uses at most one traversal descriptor at a time.
                anchor = Some(Directory(open(b".", O_SEARCH | O_DIRECTORY | O_CLOEXEC | O_CLOFORK)?));
                &[]
            }
            result => result?,
        }
    } else {
        &[]
    };
    let (path, position) = WalkPath::new(root, cwd)?;
    let mut walker = Walker {
        path, flags, follow_root, root_end: position.end, callback, root_device: 0, keep_descriptor,
        report_unreadable_root,
        start_fd: anchor.as_ref().map_or(AT_FDCWD, |directory| directory.0),
        allow_long: allow_pair && flags & FTW_CHDIR == 0,
        levels: Buffer::new(), directory: None,
    };
    let result = walker.run(position);
    drop(walker);
    let restored = if let Some(directory) = anchor {
        fchdir(directory.0)
    } else if !cwd.is_empty() {
        chdir(cwd)
    } else {
        Ok(())
    };
    if result == Ok(0) {
        restored?;
    }
    result
}

#[derive(Clone, Copy)]
struct Position {
    end: usize,
    base: usize,
}

struct WalkPath {
    bytes: Buffer<u8>,
    start: usize,
}

impl WalkPath {
    fn new(root: &[u8], cwd: &[u8]) -> Result<(Self, Position), u32> {
        let prefix = if root.starts_with(b"/") { &[][..] } else { cwd };
        let separator = !prefix.is_empty() && !prefix.ends_with(b"/");
        let start = prefix.len() + usize::from(separator);
        let end = start.checked_add(root.len()).filter(|&end| end < PATH_MAX).ok_or(ENAMETOOLONG)?;
        let mut bytes = Buffer::new();
        bytes.extend(prefix)?;
        if separator {
            bytes.extend(b"/")?;
        }
        bytes.extend(root)?;
        bytes.extend(b"\0")?;
        let name_end = root.iter().rposition(|&byte| byte != b'/').map_or(0, |last| last + 1);
        let base = start + root[..name_end].iter().rposition(|&byte| byte == b'/').map_or(0, |last| last + 1);
        Ok((Self { bytes, start }, Position { end, base }))
    }

    fn child(&mut self, parent: Position, name: &[u8], allow_long: bool) -> Result<Position, u32> {
        if name.is_empty() || name.contains(&b'/') {
            return Err(EIO);
        }
        let base = parent.end + usize::from(self.bytes[parent.end - 1] != b'/');
        let end = base + name.len();
        if end > i32::MAX as usize || (!allow_long && end >= PATH_MAX) {
            return Err(ENAMETOOLONG);
        }
        self.bytes.truncate(parent.end);
        if base != parent.end {
            self.bytes.extend(b"/")?;
        }
        self.bytes.extend(name)?;
        self.bytes.extend(b"\0")?;
        Ok(Position { end, base })
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Identity(u32, u64);

impl From<Stat> for Identity {
    fn from(stat: Stat) -> Self {
        Self(stat.st_dev, stat.st_ino)
    }
}

#[derive(Clone, Copy)]
struct Level {
    path: Position,
    identity: Identity,
    cookie: u64,
}

struct Directory(i32);

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

/// Reconstruct paths that exceed the service's pathname buffer. Each lookup
/// is relative to an open directory, so no request contains a long path.
pub(crate) fn cwd_from_parents(output: &mut [MaybeUninit<u8>]) -> Result<usize, u32> {
    use crate::{dirent::{DT_DIR, DT_UNKNOWN}, stat, ERANGE, O_CLOFORK, O_SEARCH};

    const FLAGS: u32 = O_DIRECTORY | O_CLOEXEC | O_CLOFORK;
    let root = Identity::from(stat(b"/")?);
    let mut child = Directory(open(b".", O_SEARCH | FLAGS)?);
    let mut identity = Identity::from(fstat(child.0)?);
    let end = output.len();
    let mut start = end - 1;
    output[start].write(0);
    let mut entries = [DirEntry::EMPTY; 4];
    while identity != root {
        let parent = Directory(openat(child.0, b"..", O_RDONLY | FLAGS, 0)?);
        let parent_identity = Identity::from(fstat(parent.0)?);
        if parent_identity == identity {
            return Err(ENOENT);
        }
        let name = 'find: loop {
            let count = read_dir(parent.0, &mut entries, 0)?;
            if count == 0 {
                return Err(ENOENT);
            }
            for entry in &entries[..count] {
                let name = entry.name();
                if matches!(name, b"" | b"." | b"..") || !matches!(entry.d_type, DT_DIR | DT_UNKNOWN) {
                    continue;
                }
                match fstatat(parent.0, name, AT_SYMLINK_NOFOLLOW) {
                    Ok(info) if Identity::from(info) == identity && info.st_mode & S_IFMT == S_IFDIR => {
                        break 'find name;
                    }
                    Ok(_) | Err(ENOENT) => (),
                    Err(error) => return Err(error),
                }
            }
        };
        let slash = start.checked_sub(1 + name.len()).ok_or(ERANGE)?;
        output[slash].write(b'/');
        for (byte, &value) in output[slash + 1..start].iter_mut().zip(name) {
            byte.write(value);
        }
        start = slash;
        child = parent;
        identity = parent_identity;
    }
    if start == end - 1 {
        start = start.checked_sub(1).ok_or(ERANGE)?;
        output[start].write(b'/');
    }
    output.copy_within(start.., 0);
    Ok(end - start)
}

struct Walker<F> {
    path: WalkPath,
    flags: u32,
    follow_root: bool,
    root_end: usize,
    callback: F,
    root_device: u32,
    allow_long: bool,
    start_fd: i32,
    keep_descriptor: bool,
    report_unreadable_root: bool,
    // The active directory is the last level. Its ancestors have saved cookies.
    levels: Buffer<Level>,
    directory: Option<Directory>,
}

enum Next {
    Visit(Position),
    Done(i32),
}

impl<F: FnMut(&CStr, &Stat, Visit, Location, Target<'_>) -> Control> Walker<F> {
    fn run(&mut self, mut path: Position) -> Result<i32, u32> {
        loop {
            if let Control::Stop(result) = self.visit(path)? {
                return Ok(result);
            }
            match self.next()? {
                Next::Visit(child) => path = child,
                Next::Done(result) => return Ok(result),
            }
        }
    }

    fn metadata(&self, path: Position, physical: bool) -> Result<(Stat, Visit), u32> {
        let (directory, start) = self.directory.as_ref().map_or((self.start_fd, 0), |dir| (dir.0, path.base));
        let path = &self.path.bytes[start..path.end];
        let flags = if physical { AT_SYMLINK_NOFOLLOW } else { 0 };
        let result = fstatat(directory, path, flags);
        match result {
            Ok(info) => {
                let visit = match info.st_mode & S_IFMT {
                    S_IFDIR => Visit::Directory,
                    S_IFLNK => Visit::Symlink,
                    _ => Visit::File,
                };
                Ok((info, visit))
            }
            Err(error @ (ENOENT | ENOTDIR)) if !physical => {
                match fstatat(directory, path, AT_SYMLINK_NOFOLLOW) {
                    Ok(info) if info.st_mode & S_IFMT == S_IFLNK => Ok((info, Visit::Dangling)),
                    _ => Err(error),
                }
            }
            Err(EACCES) if !self.levels.is_empty() => Ok((Stat::default(), Visit::NoStat)),
            Err(error) => Err(error),
        }
    }

    fn report(
        &mut self, path: Position, info: &Stat, visit: Visit, opened: Option<i32>,
    ) -> Result<Control, u32> {
        if self.flags & FTW_CHDIR != 0 {
            let parent = &self.path.bytes[..path.base];
            if self.start_fd != AT_FDCWD && !self.path.bytes.starts_with(b"/") {
                fchdir(self.start_fd)?;
                if !parent.is_empty() {
                    chdir(parent)?;
                }
            } else {
                chdir(if parent.is_empty() { b"/" } else { parent })?;
            }
        }
        self.path.bytes[path.end] = 0;
        // Each component is NUL-free and every position reserves its terminator.
        let name = unsafe { CStr::from_bytes_with_nul_unchecked(&self.path.bytes[self.path.start..=path.end]) };
        let location = Location { base: (path.base - self.path.start) as i32, level: self.levels.len() as i32 };
        let target = if let Some(fd) = opened {
            Target::Directory(fd)
        } else {
            let (directory, start) = self.directory.as_ref().map_or((self.start_fd, 0), |dir| (dir.0, path.base));
            Target::Entry { directory, name: &self.path.bytes[start..path.end] }
        };
        Ok((self.callback)(name, info, visit, location, target))
    }

    fn open_directory(&self, level: Level, parent: Option<&Directory>) -> Result<Directory, u32> {
        let mut flags = O_RDONLY | O_DIRECTORY | O_CLOEXEC;
        if self.physical(level.path) {
            flags |= O_NOFOLLOW;
        }
        let fd = if let Some(parent) = parent {
            openat(parent.0, &self.path.bytes[level.path.base..level.path.end], flags, 0)?
        } else if self.start_fd != AT_FDCWD {
            openat(self.start_fd, &self.path.bytes[..level.path.end], flags, 0)?
        } else {
            open(&self.path.bytes[..level.path.end], flags)?
        };
        let dir = Directory(fd);
        if Identity::from(fstat(dir.0)?) != level.identity {
            return Err(EAGAIN);
        }
        Ok(dir)
    }

    fn reopen(&self) -> Result<Directory, u32> {
        let mut start = self.levels.iter().rposition(|level| level.path.end < PATH_MAX).ok_or(EIO)?;
        let mut directory = loop {
            match self.open_directory(self.levels[start], None) {
                Err(ENAMETOOLONG) if self.allow_long && start > 0 => start -= 1,
                result => break result?,
            }
        };
        for &level in &self.levels[start + 1..] {
            directory = self.open_directory(level, Some(&directory))?;
        }
        Ok(directory)
    }

    fn suspend_directory(&mut self) -> Result<(), u32> {
        if let Some(parent) = self.directory.take() {
            self.levels.last_mut().ok_or(EIO)?.cookie = directory_position(parent.0, None)?;
        }
        Ok(())
    }

    fn physical(&self, path: Position) -> bool {
        self.flags & FTW_PHYS != 0 && !(self.follow_root && path.end == self.root_end)
    }

    fn visit(&mut self, path: Position) -> Result<Control, u32> {
        let (info, visit) = self.metadata(path, self.physical(path))?;
        if self.levels.is_empty() {
            self.root_device = info.st_dev;
        }
        let other_device = visit != Visit::NoStat && info.st_dev != self.root_device;
        if other_device && self.flags & FTW_MOUNT != 0 {
            return Ok(Control::Continue);
        }
        if visit != Visit::Directory {
            return self.report(path, &info, visit, None);
        }
        let after = self.flags & FTW_DEPTH != 0;
        let identity = Identity::from(info);
        if self.levels.iter().any(|level| level.identity == identity) {
            return self.report(path, &info, Visit::Cycle, None);
        }
        if other_device && self.flags & FTW_XDEV != 0 {
            let visit = if after { Visit::DirectoryAfter } else { Visit::Directory };
            return self.report(path, &info, visit, None);
        }
        let long = path.end >= PATH_MAX;
        let relative = long || (self.allow_long && !self.physical(path) && self.directory.is_some());
        if !relative {
            self.suspend_directory()?;
        }
        let level = Level { path, identity, cookie: 0 };
        let mut opened = self.open_directory(level, self.directory.as_ref());
        if relative && !long && matches!(opened, Err(EMFILE)) {
            self.suspend_directory()?;
            opened = self.open_directory(level, None);
        }
        let directory = match opened {
            Ok(directory) => directory,
            Err(EACCES) if self.report_unreadable_root || !self.levels.is_empty() => {
                return self.report(path, &info, Visit::Unreadable, None);
            }
            Err(error) => return Err(error),
        };
        if relative {
            self.suspend_directory()?;
        }
        if !after {
            let control = self.report(path, &info, Visit::Directory, Some(directory.0))?;
            if control != Control::Continue {
                return Ok(control);
            }
        }
        self.levels.extend(&[level])?;
        self.directory = Some(directory);
        Ok(Control::Continue)
    }

    fn next(&mut self) -> Result<Next, u32> {
        let mut entry = DirEntry::EMPTY;
        while let Some(&level) = self.levels.last() {
            if self.directory.is_none() {
                let directory = self.reopen()?;
                directory_position(directory.0, Some(level.cookie))?;
                self.directory = Some(directory);
            }
            let fd = self.directory.as_ref().unwrap().0;
            if read_dir(fd, core::slice::from_mut(&mut entry), 0)? != 0 {
                let name = entry.name();
                if !matches!(name, b"." | b"..") {
                    return self.path.child(level.path, name, self.allow_long).map(Next::Visit);
                }
                continue;
            }
            self.levels.truncate(self.levels.len() - 1);
            if self.flags & FTW_DEPTH != 0 {
                let info = fstat(fd)?;
                let directory = if self.keep_descriptor {
                    self.directory.take()
                } else {
                    drop(self.directory.take());
                    None
                };
                let descriptor = directory.as_ref().map(|directory| directory.0);
                if let Control::Stop(result) = self.report(level.path, &info, Visit::DirectoryAfter, descriptor)? {
                    return Ok(Next::Done(result));
                }
            } else {
                drop(self.directory.take());
            }
        }
        Ok(Next::Done(0))
    }
}
