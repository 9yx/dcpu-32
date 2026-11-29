#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, read_byte, write_all}, startup::Startup};
use dcpu32_user::{
    close, dirent::DirEntry, faccessat, fstat, fstatat, lseek, openat, read_dir, stat, tcgetattr,
    unlinkat, AT_EACCESS, AT_FDCWD, AT_REMOVEDIR, AT_SYMLINK_NOFOLLOW, EACCES, EAGAIN,
    ENAMETOOLONG, ENOENT, ENOTDIR, ENOTEMPTY, EPERM, O_CLOEXEC, O_DIRECTORY, O_NOFOLLOW,
    O_RDONLY, PATH_MAX, SEEK_CUR, SEEK_SET, W_OK,
    stat::{Stat, S_IFDIR, S_IFLNK, S_IFMT},
};

dcpu32_programs::entry!(run);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirmation {
    Terminal,
    Force,
    Always,
}

#[derive(Clone, Copy)]
struct Options {
    confirmation: Confirmation,
    directories: bool,
    recursive: bool,
    verbose: bool,
}

type Identity = (u32, u64);
const DIRECTORY: u32 = O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC;

fn run(start: &Startup<'_>) -> i32 {
    let mut options = Options {
        confirmation: Confirmation::Terminal, directories: false, recursive: false, verbose: false,
    };
    let mut args = start.operands().peekable();
    while let Some(arg) = args.peek().copied() {
        if arg == b"-" || !arg.starts_with(b"-") {
            break;
        }
        args.next();
        if arg == b"--" {
            break;
        }
        for flag in &arg[1..] {
            match flag {
                b'd' => options.directories = true,
                b'f' => options.confirmation = Confirmation::Force,
                b'i' => options.confirmation = Confirmation::Always,
                b'R' | b'r' => options.recursive = true,
                b'v' => options.verbose = true,
                _ => return usage(),
            }
        }
    }
    if args.peek().is_none() {
        return if options.confirmation == Confirmation::Force { 0 } else { usage() };
    }
    let Ok(root) = stat(b"/") else {
        diagnostic(b"rm", b"/", b"cannot identify root directory");
        return 1;
    };
    let terminal = options.confirmation == Confirmation::Terminal && tcgetattr(0).is_ok();
    let mut status = 0;
    for operand in args {
        let mut removal = Removal {
            options, terminal, operand, root: identity(root), suffix: [0; PATH_MAX], failed: false,
        };
        removal.run();
        status |= i32::from(removal.failed);
    }
    status
}

fn usage() -> i32 {
    diagnostic(b"rm", b"", b"usage: rm [-dfiRrv] file...");
    2
}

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
    cursor: i64,
    empty: bool,
}

impl Level {
    const EMPTY: Self = Self::new(EntryPath::OPERAND, (0, 0));

    const fn new(path: EntryPath, directory: Identity) -> Self {
        Self { path, directory, cursor: 0, empty: true }
    }
}

struct Removal<'a> {
    options: Options,
    terminal: bool,
    operand: &'a [u8],
    root: Identity,
    suffix: [u8; PATH_MAX],
    failed: bool,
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
        let info = match fstatat(AT_FDCWD, trimmed, AT_SYMLINK_NOFOLLOW) {
            Ok(info) => info,
            Err(error) => return self.report(path, error),
        };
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
            if !self.approve(AT_FDCWD, path, kind, b"descend into directory ") {
                return;
            }
            let empty = match self.open_directory(AT_FDCWD, self.name(path), identity(info)) {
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
                self.delete(AT_FDCWD, path, kind, identity(info));
            }
        } else {
            self.remove_leaf(AT_FDCWD, path, info);
        }
    }

    fn walk(&mut self, fd: &mut i32, root: Level) -> bool {
        // One frame per possible component in the guest namespace, independent of descriptor limits.
        let mut levels = [Level::EMPTY; PATH_MAX.div_ceil(2) + 1];
        let mut depth = 0;
        levels[0] = root;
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
                    let Some(child) = self.child_path(current.path, name) else {
                        self.report(current.path, ENAMETOOLONG);
                        levels[depth].empty = false;
                        continue;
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
                    let cursor = lseek(*fd, 0, SEEK_CUR);
                    let cursor = match cursor {
                        Ok(cursor) => cursor,
                        Err(error) => {
                            let _ = close(next);
                            self.report(current.path, error);
                            return false;
                        }
                    };
                    let closed = close(*fd);
                    *fd = next;
                    if let Err(error) = closed {
                        self.report(current.path, error);
                        return false;
                    }
                    levels[depth].cursor = cursor;
                    depth += 1;
                    levels[depth] = Level::new(child, identity(info));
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
            if let Err(error) = closed.and_then(|()| lseek(*fd, parent.cursor, SEEK_SET).map(|_| ())) {
                self.report(parent.path, error);
                return false;
            }
            depth -= 1;
            levels[depth].empty &= done.empty && self.confirm_directory(done.path)
                && self.delete(*fd, done.path, S_IFDIR, done.directory);
        }
    }

    fn child_path(&mut self, parent: EntryPath, name: &[u8]) -> Option<EntryPath> {
        let start = parent.end + usize::from(parent.end != 0);
        let end = start + name.len();
        if name.is_empty() || name.contains(&b'/') || end > self.suffix.len() {
            return None;
        }
        if parent.end != 0 {
            self.suffix[parent.end] = b'/';
        }
        self.suffix[start..end].copy_from_slice(name);
        Some(EntryPath { start, end })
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
        let protected = self.terminal && kind != S_IFLNK
            && faccessat(fd, self.name(path), W_OK, AT_EACCESS).is_err();
        (!always && !protected) || self.prompt(path, action)
    }

    fn confirm_directory(&mut self, path: EntryPath) -> bool {
        self.options.confirmation != Confirmation::Always || self.prompt(path, b"remove directory ")
    }

    fn prompt(&mut self, path: EntryPath, action: &[u8]) -> bool {
        let response = write_all(2, b"rm: ").and_then(|()| write_all(2, action))
            .and_then(|()| self.display(2, path)).and_then(|()| write_all(2, b"? "))
            .and_then(|()| read_answer());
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
        error == ENOENT && self.options.confirmation == Confirmation::Force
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
            ENAMETOOLONG => b"pathname too long",
            _ => b"cannot remove entry",
        });
    }

    fn error(&mut self, path: EntryPath, message: &[u8]) {
        self.failed = true;
        let _ = write_all(2, b"rm: ");
        let _ = self.display(2, path);
        let _ = write_all(2, b": ");
        let _ = write_all(2, message);
        let _ = write_all(2, b"\n");
    }
}

fn identity(info: Stat) -> Identity {
    (info.st_dev, info.st_ino)
}

fn read_answer() -> Result<bool, u32> {
    let first = read_byte(0)?;
    if !matches!(first, None | Some(b'\n')) {
        while !matches!(read_byte(0)?, None | Some(b'\n')) {}
    }
    Ok(matches!(first, Some(b'y' | b'Y')))
}
