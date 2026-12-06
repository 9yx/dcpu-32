//! Physical file removal and bounded directory traversal.
use crate::io::{LocalizedConfirmation, write_all};
use dcpu32_user::{
    allocator::Buffer, close, dirent::{DirEntry, directory_position}, faccessat, fstat, fstatat, openat, read_dir,
    unlinkat, AT_EACCESS, AT_REMOVEDIR, AT_SYMLINK_NOFOLLOW, EACCES, EAGAIN,
    EINVAL, EIO, ENAMETOOLONG, ENOENT, ENOMEM, ENOTDIR, ENOTEMPTY, EPERM, O_CLOEXEC, O_DIRECTORY, O_NOFOLLOW,
    O_RDONLY, W_OK,
    stat::{Stat, S_IFDIR, S_IFLNK, S_IFMT},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Confirmation {
    Terminal,
    Force,
    Always,
}

#[derive(Clone, Copy)]
pub struct Options {
    pub confirmation: Confirmation,
    pub directories: bool,
    pub recursive: bool,
    pub verbose: bool,
}

pub type Identity = (u32, u64);
const DIRECTORY: u32 = O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC;

#[derive(Clone, Copy)]
struct EntryPath {
    start: usize,
    end: usize,
}

impl EntryPath {
    const OPERAND: Self = Self { start: 0, end: 0 };
}

#[derive(Clone, Copy)]
struct Level {
    path: EntryPath,
    directory: Identity,
    cursor: u64,
    empty: bool,
}

impl Level {
    const fn new(path: EntryPath, directory: Identity) -> Self {
        Self { path, directory, cursor: 0, empty: true }
    }
}

struct Removal<'a> {
    program: &'a [u8],
    directory: i32,
    options: Options,
    responses: Option<&'a mut LocalizedConfirmation>,
    operand: &'a [u8],
    root: Identity,
    expected: Option<Identity>,
    suffix: Buffer<u8>,
    failed: bool,
}

pub fn remove(
    program: &[u8], directory: i32, operand: &[u8], root: Identity,
    options: Options, responses: Option<&mut LocalizedConfirmation>, expected: Option<Identity>,
) -> bool {
    let mut removal = Removal {
        program, directory, options, responses, operand, root, expected, suffix: Buffer::new(),
        failed: false,
    };
    removal.run();
    !removal.failed
}

impl Removal<'_> {
    fn run(&mut self) {
        let path = EntryPath::OPERAND;
        let end = self.operand.iter().rposition(|&byte| byte != b'/').map_or(0, |index| index + 1);
        let trimmed = &self.operand[..end];
        let basename = trimmed.rsplit(|&byte| byte == b'/').next().unwrap_or_default();
        if matches!(basename, b"." | b"..") {
            self.error(path, b"refusing to remove dot or dot-dot");
            return;
        }
        if end == 0 && !self.operand.is_empty() {
            self.error(path, b"refusing to remove root directory");
            return;
        }
        let info = match fstatat(self.directory, trimmed, AT_SYMLINK_NOFOLLOW) {
            Ok(info) => info,
            Err(error) => return self.report(path, error),
        };
        if self.expected.is_some_and(|expected| identity(info) != expected) {
            self.report(path, EAGAIN);
            return;
        }
        let kind = info.st_mode & S_IFMT;
        if kind != S_IFDIR && end != self.operand.len() {
            self.report(path, ENOTDIR);
            return;
        }
        if kind == S_IFDIR && identity(info) == self.root {
            self.error(path, b"refusing to remove root directory");
            return;
        }
        if kind == S_IFDIR && self.options.recursive {
            if !self.approve(self.directory, path, kind, b"descend into directory ") {
                return;
            }
            let empty = match self.open_directory(self.directory, self.name(path), identity(info)) {
                Ok(mut fd) => {
                    let empty = self.walk(&mut fd, Level::new(path, identity(info)));
                    if let Err(error) = close(fd) {
                        self.report(path, error);
                        return;
                    }
                    empty
                }
                Err(EACCES) => true, // rmdir may still remove an empty unreadable directory.
                Err(error) => return self.report(path, error),
            };
            if empty && self.confirm_directory(path) {
                self.delete(self.directory, path, kind, identity(info));
            }
        } else {
            self.remove_leaf(self.directory, path, info);
        }
    }

    fn walk(&mut self, fd: &mut i32, root: Level) -> bool {
        let mut levels = Buffer::new();
        if let Err(error) = levels.extend(&[root]) {
            self.report(root.path, error);
            return false;
        }
        let mut depth = 0;
        let mut entry = DirEntry::EMPTY;
        loop {
            let current = levels[depth];
            match read_dir(*fd, core::slice::from_mut(&mut entry), 0) {
                Ok(0) => {}
                Err(error) => {
                    self.report(current.path, error);
                    levels[depth].empty = false;
                }
                Ok(_) => {
                    let name = entry.name();
                    if matches!(name, b"." | b"..") {
                        continue;
                    }
                    let child = match self.child_path(current.path, name) {
                        Ok(child) => child,
                        Err(error) => {
                            self.report(current.path, error);
                            levels[depth].empty = false;
                            continue;
                        }
                    };
                    let info = match fstatat(*fd, name, AT_SYMLINK_NOFOLLOW) {
                        Ok(info) => info,
                        Err(error) => {
                            self.report(child, error);
                            levels[depth].empty &= self.missing(error);
                            continue;
                        }
                    };
                    let kind = info.st_mode & S_IFMT;
                    if kind != S_IFDIR {
                        levels[depth].empty &= self.remove_leaf(*fd, child, info);
                        continue;
                    }
                    if !self.approve(*fd, child, kind, b"descend into directory ") {
                        levels[depth].empty = false;
                        continue;
                    }
                    let next = match self.open_directory(*fd, name, identity(info)) {
                        Ok(next) => next,
                        Err(EACCES) => {
                            let empty = self.confirm_directory(child) && self.delete(*fd, child, kind, identity(info));
                            levels[depth].empty &= empty;
                            continue;
                        }
                        Err(error) => {
                            self.report(child, error);
                            levels[depth].empty &= self.missing(error);
                            continue;
                        }
                    };
                    let cursor = match directory_position(*fd, None) {
                        Ok(cursor) => cursor,
                        Err(error) => {
                            let _ = close(next);
                            self.report(current.path, error);
                            return false;
                        }
                    };
                    if let Err(error) = levels.extend(&[Level::new(child, identity(info))]) {
                        let _ = close(next);
                        self.report(child, error);
                        levels[depth].empty = false;
                        continue;
                    }
                    let closed = close(*fd);
                    *fd = next;
                    if let Err(error) = closed {
                        self.report(current.path, error);
                        return false;
                    }
                    levels[depth].cursor = cursor;
                    depth += 1;
                    continue;
                }
            }

            let done = levels[depth];
            if depth == 0 {
                return done.empty;
            }
            let parent = levels[depth - 1];
            // Reopen '..' through the child and verify it before using the saved cookie.
            let previous = match self.open_directory(*fd, b"..", parent.directory) {
                Ok(fd) => fd,
                Err(error) => {
                    self.report(done.path, error);
                    return false;
                }
            };
            let closed = close(*fd);
            *fd = previous;
            if let Err(error) = closed.and_then(|()| directory_position(*fd, Some(parent.cursor))) {
                self.report(parent.path, error);
                return false;
            }
            depth -= 1;
            levels.truncate(depth + 1);
            levels[depth].empty &= done.empty && self.confirm_directory(done.path)
                && self.delete(*fd, done.path, S_IFDIR, done.directory);
        }
    }

    fn child_path(&mut self, parent: EntryPath, name: &[u8]) -> Result<EntryPath, u32> {
        if name.is_empty() || name.contains(&b'/') {
            return Err(EIO);
        }
        self.suffix.truncate(parent.end);
        if parent.end != 0 {
            self.suffix.extend(b"/")?;
        }
        let start = self.suffix.len();
        self.suffix.extend(name)?;
        Ok(EntryPath { start, end: self.suffix.len() })
    }

    fn name(&self, entry: EntryPath) -> &[u8] {
        if entry.end == 0 { self.operand } else { &self.suffix[entry.start..entry.end] }
    }

    fn display(&self, fd: i32, entry: EntryPath) -> Result<(), u32> {
        write_all(fd, self.operand)?;
        if entry.end != 0 {
            if !self.operand.ends_with(b"/") {
                write_all(fd, b"/")?;
            }
            write_all(fd, &self.suffix[..entry.end])?;
        }
        Ok(())
    }

    fn open_directory(&self, fd: i32, name: &[u8], expected: Identity) -> Result<i32, u32> {
        let opened = openat(fd, name, DIRECTORY, 0)?;
        match fstat(opened) {
            Ok(info) if identity(info) == expected => Ok(opened),
            result => {
                let _ = close(opened);
                Err(result.err().unwrap_or(EAGAIN))
            }
        }
    }

    fn remove_leaf(&mut self, fd: i32, path: EntryPath, info: Stat) -> bool {
        let kind = info.st_mode & S_IFMT;
        if kind == S_IFDIR && !self.options.directories {
            self.error(path, b"is a directory");
            return false;
        }
        self.approve(fd, path, kind, b"remove ") && self.delete(fd, path, kind, identity(info))
    }

    fn approve(&mut self, fd: i32, path: EntryPath, kind: u32, action: &[u8]) -> bool {
        let always = self.options.confirmation == Confirmation::Always;
        let protected = self.options.confirmation == Confirmation::Terminal
            && self.responses.is_some() && kind != S_IFLNK
            && faccessat(fd, self.name(path), W_OK, AT_EACCESS).is_err();
        (!always && !protected) || self.prompt(path, action)
    }

    fn confirm_directory(&mut self, path: EntryPath) -> bool {
        self.options.confirmation != Confirmation::Always || self.prompt(path, b"remove directory ")
    }

    fn prompt(&mut self, path: EntryPath, action: &[u8]) -> bool {
        let response = write_all(2, self.program).and_then(|()| write_all(2, b": "))
            .and_then(|()| write_all(2, action))
            .and_then(|()| self.display(2, path)).and_then(|()| write_all(2, b"? "))
            .and_then(|()| self.responses.as_mut().ok_or(EINVAL)?.read_from(0));
        match response {
            Ok(answer) => answer,
            Err(_) => {
                self.error(path, b"cannot read confirmation");
                false
            }
        }
    }

    fn delete(&mut self, fd: i32, path: EntryPath, kind: u32, expected: Identity) -> bool {
        let name = self.name(path);
        let result = fstatat(fd, name, AT_SYMLINK_NOFOLLOW).and_then(|info| {
            if identity(info) != expected || info.st_mode & S_IFMT != kind {
                return Err(EAGAIN);
            }
            unlinkat(fd, name, if kind == S_IFDIR { AT_REMOVEDIR } else { 0 })
        });
        match result {
            Err(error) => {
                self.report(path, error);
                self.missing(error)
            }
            Ok(()) => {
                if self.options.verbose && self.display(1, path).and_then(|()| write_all(1, b"\n")).is_err() {
                    self.error(path, b"cannot write removed pathname");
                }
                true
            }
        }
    }

    fn missing(&self, error: u32) -> bool {
        error == ENOENT && self.options.confirmation == Confirmation::Force && self.expected.is_none()
    }

    fn report(&mut self, path: EntryPath, error: u32) {
        if self.missing(error) {
            return;
        }
        self.error(path, match error {
            ENOENT => b"no such file or directory",
            ENOTDIR => b"path component is not a directory",
            ENOTEMPTY => b"directory not empty",
            EACCES | EPERM => b"permission denied",
            EAGAIN => b"entry changed during removal",
            ENOMEM => b"not enough memory to continue traversal",
            ENAMETOOLONG => b"pathname too long",
            _ => b"cannot remove entry",
        });
    }

    fn error(&mut self, path: EntryPath, message: &[u8]) {
        self.failed = true;
        let _ = write_all(2, self.program);
        let _ = write_all(2, b": ");
        let _ = self.display(2, path);
        let _ = write_all(2, b": ");
        let _ = write_all(2, message);
        let _ = write_all(2, b"\n");
    }
}

pub fn identity(info: Stat) -> Identity {
    (info.st_dev, info.st_ino)
}
