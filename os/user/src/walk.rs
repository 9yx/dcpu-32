//! POSIX directory traversal over the guest filesystem client.
use core::ffi::CStr;

use crate::{
    chdir, close, dirent::DirEntry, fstat, fstatat, getcwd, lseek, open, read_dir,
    AT_FDCWD, AT_SYMLINK_NOFOLLOW,
    stat::{Stat, S_IFDIR, S_IFLNK, S_IFMT}, EACCES, EAGAIN, EINVAL, EIO, ENAMETOOLONG,
    ENOENT, ENOTDIR, O_CLOEXEC, O_DIRECTORY, O_NOFOLLOW, O_RDONLY, PATH_MAX, SEEK_CUR, SEEK_SET,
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

/// Walk a tree with at most one open directory. Return the first nonzero
/// callback result, or zero after visiting the tree. The reported path starts
/// with the supplied operand, even when callbacks use FTW_CHDIR.
pub fn walk(
    root: &[u8], flags: u32, mut callback: impl FnMut(&CStr, &Stat, Visit, Location) -> i32,
) -> Result<i32, u32> {
    walk_tree(root, flags, false, |path, info, visit, position| {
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
/// Pruning is effective on preorder directory visits.
pub fn walk_tree(
    root: &[u8], flags: u32, follow_root: bool,
    callback: impl FnMut(&CStr, &Stat, Visit, Location) -> Control,
) -> Result<i32, u32> {
    if flags & !(FTW_PHYS | FTW_MOUNT | FTW_CHDIR | FTW_DEPTH | FTW_XDEV) != 0 || root.contains(&0) {
        return Err(EINVAL);
    }
    if root.is_empty() {
        return Err(ENOENT);
    }
    let mut saved_cwd = [0; PATH_MAX];
    let cwd = if flags & FTW_CHDIR != 0 { getcwd(&mut saved_cwd)? } else { &[] };
    let (path, position) = WalkPath::new(root, cwd)?;
    let mut walker = Walker {
        path, flags, follow_root, root_end: position.end, callback, root_device: 0, depth: 0,
        levels: [Level::EMPTY; PATH_MAX.div_ceil(2) + 1], directory: None,
    };
    let result = walker.run(position);
    drop(walker);
    if !cwd.is_empty() {
        let restored = chdir(cwd);
        if result == Ok(0) {
            restored?;
        }
    }
    result
}

#[derive(Clone, Copy)]
struct Position {
    end: usize,
    base: usize,
}

struct WalkPath {
    bytes: [u8; PATH_MAX],
    start: usize,
}

impl WalkPath {
    fn new(root: &[u8], cwd: &[u8]) -> Result<(Self, Position), u32> {
        let prefix = if root.starts_with(b"/") { &[][..] } else { cwd };
        let separator = !prefix.is_empty() && !prefix.ends_with(b"/");
        let start = prefix.len() + usize::from(separator);
        let end = start.checked_add(root.len()).filter(|&end| end < PATH_MAX).ok_or(ENAMETOOLONG)?;
        let mut path = Self { bytes: [0; PATH_MAX], start };
        path.bytes[..prefix.len()].copy_from_slice(prefix);
        if separator {
            path.bytes[prefix.len()] = b'/';
        }
        path.bytes[start..end].copy_from_slice(root);
        let name_end = root.iter().rposition(|&byte| byte != b'/').map_or(0, |last| last + 1);
        let base = start + root[..name_end].iter().rposition(|&byte| byte == b'/').map_or(0, |last| last + 1);
        Ok((path, Position { end, base }))
    }

    fn child(&mut self, parent: Position, name: &[u8]) -> Result<Position, u32> {
        if name.is_empty() || name.contains(&b'/') {
            return Err(EIO);
        }
        let base = parent.end + usize::from(self.bytes[parent.end - 1] != b'/');
        let end = base + name.len();
        if end >= PATH_MAX {
            return Err(ENAMETOOLONG);
        }
        if base != parent.end {
            self.bytes[parent.end] = b'/';
        }
        self.bytes[base..end].copy_from_slice(name);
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
    cookie: i64,
}

impl Level {
    const EMPTY: Self = Self {
        path: Position { end: 0, base: 0 }, identity: Identity(0, 0), cookie: 0,
    };
}

struct Directory(i32);

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

struct Walker<F> {
    path: WalkPath,
    flags: u32,
    follow_root: bool,
    root_end: usize,
    callback: F,
    root_device: u32,
    // The active directory is the last level. Its ancestors have saved cookies.
    depth: usize,
    levels: [Level; PATH_MAX.div_ceil(2) + 1],
    directory: Option<Directory>,
}

enum Next {
    Visit(Position),
    Done(i32),
}

impl<F: FnMut(&CStr, &Stat, Visit, Location) -> Control> Walker<F> {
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
        let (directory, start) = self.directory.as_ref().map_or((AT_FDCWD, 0), |dir| (dir.0, path.base));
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
            Err(EACCES) if self.depth != 0 => Ok((Stat::default(), Visit::NoStat)),
            Err(error) => Err(error),
        }
    }

    fn report(&mut self, path: Position, info: &Stat, visit: Visit) -> Result<Control, u32> {
        if self.flags & FTW_CHDIR != 0 {
            let parent = if path.base == 0 { b"/" } else { &self.path.bytes[..path.base] };
            chdir(parent)?;
        }
        self.path.bytes[path.end] = 0;
        // Each component is NUL-free and every position reserves its terminator.
        let name = unsafe { CStr::from_bytes_with_nul_unchecked(&self.path.bytes[self.path.start..=path.end]) };
        let location = Location { base: (path.base - self.path.start) as i32, level: self.depth as i32 };
        Ok((self.callback)(name, info, visit, location))
    }

    fn open_directory(&self, level: Level) -> Result<Directory, u32> {
        let mut flags = O_RDONLY | O_DIRECTORY | O_CLOEXEC;
        if self.physical(level.path) {
            flags |= O_NOFOLLOW;
        }
        let dir = Directory(open(&self.path.bytes[..level.path.end], flags)?);
        if Identity::from(fstat(dir.0)?) != level.identity {
            return Err(EAGAIN);
        }
        Ok(dir)
    }

    fn physical(&self, path: Position) -> bool {
        self.flags & FTW_PHYS != 0 && !(self.follow_root && path.end == self.root_end)
    }

    fn visit(&mut self, path: Position) -> Result<Control, u32> {
        let (info, visit) = self.metadata(path, self.physical(path))?;
        if self.depth == 0 {
            self.root_device = info.st_dev;
        }
        let other_device = visit != Visit::NoStat && info.st_dev != self.root_device;
        if other_device && self.flags & FTW_MOUNT != 0 {
            return Ok(Control::Continue);
        }
        if visit != Visit::Directory {
            return self.report(path, &info, visit);
        }
        let after = self.flags & FTW_DEPTH != 0;
        let identity = Identity::from(info);
        if self.levels[..self.depth].iter().any(|level| level.identity == identity) {
            return self.report(path, &info, Visit::Cycle);
        }
        if other_device && self.flags & FTW_XDEV != 0 {
            let visit = if after { Visit::DirectoryAfter } else { Visit::Directory };
            return self.report(path, &info, visit);
        }
        if let Some(parent) = self.directory.take() {
            self.levels[self.depth - 1].cookie = lseek(parent.0, 0, SEEK_CUR)?;
        }
        let level = Level { path, identity, cookie: 0 };
        let directory = match self.open_directory(level) {
            Ok(directory) => directory,
            Err(EACCES) if self.depth != 0 => return self.report(path, &info, Visit::Unreadable),
            Err(error) => return Err(error),
        };
        if !after {
            let control = self.report(path, &info, Visit::Directory)?;
            if control != Control::Continue {
                return Ok(control);
            }
        }
        self.levels[self.depth] = level;
        self.depth += 1;
        self.directory = Some(directory);
        Ok(Control::Continue)
    }

    fn next(&mut self) -> Result<Next, u32> {
        let mut entry = DirEntry::EMPTY;
        while self.depth != 0 {
            let level = self.levels[self.depth - 1];
            if self.directory.is_none() {
                let directory = self.open_directory(level)?;
                lseek(directory.0, level.cookie, SEEK_SET)?;
                self.directory = Some(directory);
            }
            let fd = self.directory.as_ref().unwrap().0;
            if read_dir(fd, core::slice::from_mut(&mut entry), 0)? != 0 {
                let name = entry.name();
                if !matches!(name, b"." | b"..") {
                    return self.path.child(level.path, name).map(Next::Visit);
                }
                continue;
            }
            self.depth -= 1;
            if self.flags & FTW_DEPTH != 0 {
                let info = fstat(fd)?;
                drop(self.directory.take());
                if let Control::Stop(result) = self.report(level.path, &info, Visit::DirectoryAfter)? {
                    return Ok(Next::Done(result));
                }
            } else {
                drop(self.directory.take());
            }
        }
        Ok(Next::Done(0))
    }
}
