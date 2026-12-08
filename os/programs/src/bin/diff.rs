#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;
#[path = "diff/changes.rs"]
mod changes;
#[path = "diff/compare.rs"]
mod compare;
#[path = "diff/render.rs"]
mod render;
#[path = "common/time_locale.rs"]
mod time_locale;

use alloc::vec::Vec;
use core::{cmp::Ordering, iter::Peekable};
use dcpu32_programs::{calendar::resolve_timezone, io::diagnostic, path::with_path_from, startup::Startup};
use dcpu32_user::{
    AT_FDCWD, EINVAL, EIO, ELOOP, ENAMETOOLONG, ENOMEM, EINTR, O_CLOEXEC, O_DIRECTORY,
    O_RDONLY, allocator::Buffer, calendar::TimeZone, close, dirent::DirEntry, fstat, fstatat,
    encoding::case::CaseMapping,
    openat, read, read_dir, stat, stat::{S_IFBLK, S_IFCHR, S_IFDIR, S_IFMT, S_IFREG, Stat, Timespec},
    time::{CLOCK_REALTIME, clock_gettime},
};
use changes::push;
use lines::BufferedOutput;
use compare::{Difference, decimal};
use render::Format;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"diff";

struct Options<'a> {
    format: Format,
    space: bool,
    recursive: bool,
    arguments: Vec<&'a [u8]>,
}

fn run(start: &Startup<'_>) -> i32 {
    let (left, right, options) = match parse(start) {
        Ok(value) => value,
        Err(EINVAL) => {
            diagnostic(NAME, b"", b"usage: diff [-bcruef] [-C lines|-U lines] file1 file2");
            return 2;
        }
        Err(_) => {
            diagnostic(NAME, b"", b"cannot read options");
            return 2;
        }
    };
    if matches!(options.format, Format::Context(_)) {
        time_locale::from_environment(start);
    }
    let timezone = start.environment().find_map(|value| value.strip_prefix(b"TZ=")).unwrap_or_default();
    let mut storage = Vec::new();
    let zone = if options.format.has_header() { resolve_timezone(timezone, &mut storage) } else { None };
    let mut diff = Diff {
        zone,
        ctype: compare::whitespace_locale(options.space),
        options, output: BufferedOutput::new(1),
    };
    let result = diff.compare(left, right);
    match result.and_then(|changed| diff.output.flush().map(|()| changed)) {
        Ok(changed) => i32::from(changed),
        Err(error) => {
            let message = match error {
                ELOOP => b"recursive directory loop".as_slice(),
                ENOMEM => b"not enough memory to compare files",
                ENAMETOOLONG => b"comparison path is too long",
                _ => b"cannot compare files or write differences",
            };
            diagnostic(NAME, b"", message);
            2
        }
    }
}

fn parse<'a>(start: &'a Startup<'a>) -> Result<(&'a [u8], &'a [u8], Options<'a>), u32> {
    let mut args = start.operands().peekable();
    let mut options = Options {
        format: Format::Normal, space: false, recursive: false, arguments: Vec::new(),
    };
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" {
            break;
        }
        push(&mut options.arguments, word)?;
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'b' => options.space = true,
                b'r' => options.recursive = true,
                b'c' => options.format = Format::Context(3),
                b'u' => options.format = Format::Unified(3),
                b'e' => options.format = Format::Ed,
                b'f' => options.format = Format::Forward,
                b'C' | b'U' => {
                    let value = if rest.is_empty() {
                        let value = args.next().ok_or(EINVAL)?;
                        push(&mut options.arguments, value)?;
                        value
                    } else {
                        rest
                    };
                    let width = decimal(value).ok_or(EINVAL)?;
                    options.format = if flag == b'U' { Format::Unified(width) }
                        else if width != 0 { Format::Context(width) } else { return Err(EINVAL) };
                    break;
                }
                _ => return Err(EINVAL),
            }
        }
    }
    let left = args.next().ok_or(EINVAL)?;
    let right = args.next().ok_or(EINVAL)?;
    if args.next().is_some() {
        return Err(EINVAL);
    }
    Ok((left, right, options))
}

struct Diff<'a> {
    options: Options<'a>,
    zone: Option<TimeZone<'a>>,
    ctype: Option<CaseMapping>,
    output: BufferedOutput,
}

impl Diff<'_> {
    fn compare(&mut self, left: &[u8], right: &[u8]) -> Result<bool, u32> {
        let left = Operand::new(left);
        let right = Operand::new(right);
        let a = left.root_metadata()?;
        if left.is_stdin() && right.is_stdin() {
            return Ok(false);
        }
        let b = right.root_metadata()?;
        match (kind(a), kind(b)) {
            (S_IFDIR, S_IFDIR) => self.directories(left, right, a, b),
            (S_IFDIR, _) => {
                let name = join(left.path, basename(right.path))?;
                let child = left.descendant(&name);
                self.files(child, right, child.metadata()?, b, false)
            }
            (_, S_IFDIR) => {
                let name = join(right.path, basename(left.path))?;
                let child = right.descendant(&name);
                self.files(left, child, a, child.metadata()?, false)
            }
            _ => self.files(left, right, a, b, false),
        }
    }

    fn files(&mut self, left: Operand<'_>, right: Operand<'_>, a: Stat, b: Stat, nested: bool) -> Result<bool, u32> {
        let a_bytes = left.with_fd(O_RDONLY, read_file)?;
        let b_bytes = right.with_fd(O_RDONLY, read_file)?;
        let difference = compare::files(&a_bytes, &b_bytes, self.options.format, self.ctype)?;
        if matches!(difference, Difference::Same) { return Ok(false); }
        if nested {
            self.command(left.path, right.path)?;
        }
        let context = self.options.format.has_header()
            && matches!(difference, Difference::Text { .. });
        difference.write(
            &mut self.output, self.options.format, self.zone.as_ref(),
            (left.path, stamp(left, a, context)?), (right.path, stamp(right, b, context)?),
        )?;
        Ok(true)
    }

    fn directories(&mut self, left: Operand<'_>, right: Operand<'_>, a: Stat, b: Stat) -> Result<bool, u32> {
        let mut stack = Vec::new();
        push(&mut stack, Directory::new(copy_path(left.path)?, copy_path(right.path)?, [left, right], a, b)?)?;
        let mut different = false;
        while let Some(frame) = stack.last_mut() {
            let order = match (frame.before.peek(), frame.after.peek()) {
                (Some(a), Some(b)) => a.cmp(b),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => {
                    stack.pop();
                    continue;
                }
            };
            match order {
                Ordering::Less => {
                    self.print(&[b"Only in ", &frame.left, b": ", &frame.before.next().unwrap(), b"\n"])?;
                    different = true;
                }
                Ordering::Greater => {
                    self.print(&[b"Only in ", &frame.right, b": ", &frame.after.next().unwrap(), b"\n"])?;
                    different = true;
                }
                Ordering::Equal => {
                    let x = join(&frame.left, &frame.before.next().unwrap())?;
                    let y = join(&frame.right, &frame.after.next().unwrap())?;
                    let before = left.descendant(&x);
                    let after = right.descendant(&y);
                    let a = before.metadata()?;
                    let b = after.metadata()?;
                    match (kind(a), kind(b)) {
                        (S_IFDIR, S_IFDIR) if self.options.recursive => {
                            let (before, after) = (identity(a), identity(b));
                            if stack.iter().any(|parent| parent.a == before || parent.b == after) {
                                return Err(ELOOP);
                            }
                            push(&mut stack, Directory::new(x, y, [left, right], a, b)?)?;
                        }
                        (S_IFDIR, S_IFDIR) => {
                            self.print(&[b"Common subdirectories: ", &x, b" and ", &y, b"\n"])?;
                        }
                        (S_IFREG, S_IFREG) => different |= self.files(before, after, a, b, true)?,
                        (a_kind, b_kind) if same_special_file(a_kind, b_kind, a, b) => (),
                        _ => {
                            self.print(&[b"Files ", &x, b" and ", &y, b" have different types or devices\n"])?;
                            different = true;
                        }
                    }
                }
            }
        }
        Ok(different)
    }

    fn command(&mut self, left: &[u8], right: &[u8]) -> Result<(), u32> {
        self.output.append(b"diff ")?;
        for option in &self.options.arguments {
            self.output.append(option)?;
            self.output.append(b" ")?;
        }
        self.print(&[left, b" ", right, b"\n"])
    }

    fn print(&mut self, parts: &[&[u8]]) -> Result<(), u32> {
        parts.iter().try_for_each(|part| self.output.append(part))
    }
}

struct Directory {
    left: Vec<u8>,
    right: Vec<u8>,
    before: Peekable<alloc::vec::IntoIter<Vec<u8>>>,
    after: Peekable<alloc::vec::IntoIter<Vec<u8>>>,
    a: (u32, u64),
    b: (u32, u64),
}

impl Directory {
    fn new(left: Vec<u8>, right: Vec<u8>, roots: [Operand<'_>; 2], a: Stat, b: Stat) -> Result<Self, u32> {
        let flags = O_RDONLY | O_DIRECTORY | O_CLOEXEC;
        let before = roots[0].descendant(&left).with_fd(flags, directory_names)?.into_iter().peekable();
        let after = roots[1].descendant(&right).with_fd(flags, directory_names)?.into_iter().peekable();
        Ok(Self { left, right, before, after, a: identity(a), b: identity(b) })
    }
}

#[derive(Clone, Copy)]
struct Operand<'a> {
    path: &'a [u8],
    stdin_root: bool,
}

impl<'a> Operand<'a> {
    fn new(path: &'a [u8]) -> Self {
        Self { path, stdin_root: path == b"-" }
    }

    fn descendant<'b>(self, path: &'b [u8]) -> Operand<'b> {
        Operand { path, stdin_root: self.stdin_root }
    }

    fn is_stdin(self) -> bool {
        self.stdin_root && self.path == b"-"
    }

    fn at<T>(self, access: impl FnMut(i32, &[u8]) -> Result<T, u32>) -> Result<T, u32> {
        if self.stdin_root {
            // Keep the '-' prefix for display. Lookup starts at the inherited directory.
            with_path_from(0, self.path.strip_prefix(b"-/").ok_or(EINVAL)?, access)
        } else {
            with_path_from(AT_FDCWD, self.path, access)
        }
    }

    fn root_metadata(self) -> Result<Stat, u32> {
        if self.is_stdin() {
            fstat(0)
        } else {
            stat(self.path)
        }
    }

    fn metadata(self) -> Result<Stat, u32> {
        self.at(|directory, name| fstatat(directory, name, 0))
    }

    fn with_fd<T>(self, flags: u32, read: impl FnOnce(i32) -> Result<T, u32>) -> Result<T, u32> {
        if self.is_stdin() {
            return read(0);
        }
        let fd = self.at(|directory, name| openat(directory, name, flags, 0))?;
        let result = read(fd);
        let closed = close(fd);
        result.and_then(|value| closed.map(|()| value))
    }
}

fn same_special_file(a_kind: u32, b_kind: u32, a: Stat, b: Stat) -> bool {
    a_kind == b_kind && (identity(a) == identity(b)
        || (matches!(a_kind, S_IFBLK | S_IFCHR) && a.st_rdev == b.st_rdev))
}

fn copy_path(path: &[u8]) -> Result<Vec<u8>, u32> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(path.len()).map_err(|_| ENOMEM)?;
    copy.extend_from_slice(path);
    Ok(copy)
}

fn stamp(operand: Operand<'_>, stat: Stat, context: bool) -> Result<Timespec, u32> {
    if operand.is_stdin() && context {
        clock_gettime(CLOCK_REALTIME)
    } else {
        Ok(stat.st_mtim)
    }
}

fn kind(stat: Stat) -> u32 {
    stat.st_mode & S_IFMT
}

fn identity(stat: Stat) -> (u32, u64) {
    (stat.st_dev, stat.st_ino)
}

fn basename(path: &[u8]) -> &[u8] {
    path.rsplit(|&byte| byte == b'/').next().unwrap_or(path)
}

fn join(parent: &[u8], child: &[u8]) -> Result<Vec<u8>, u32> {
    let slash = !parent.ends_with(b"/");
    let length = parent.len() + usize::from(slash) + child.len();
    let mut path = Vec::new();
    path.try_reserve_exact(length).map_err(|_| ENOMEM)?;
    path.extend_from_slice(parent);
    if slash {
        path.push(b'/');
    }
    path.extend_from_slice(child);
    Ok(path)
}

#[inline(never)]
fn directory_names(fd: i32) -> Result<Vec<Vec<u8>>, u32> {
    let mut entries = Vec::new();
    let mut batch = [DirEntry::EMPTY; 4];
    loop {
        let count = read_dir(fd, &mut batch, 0)?;
        if count == 0 {
            entries.sort_unstable();
            return Ok(entries);
        }
        for entry in &batch[..count] {
            let bytes = entry.name();
            if matches!(bytes, b"." | b"..") {
                continue;
            }
            if bytes.is_empty() || bytes.contains(&b'/') {
                return Err(EIO);
            }
            push(&mut entries, copy_path(bytes)?)?;
        }
    }
}

fn read_file(fd: i32) -> Result<Buffer<u8>, u32> {
    let mut data = Buffer::new();
    let mut chunk = [0; 4096];
    loop {
        match read(fd, &mut chunk) {
            Ok(0) => return Ok(data),
            Ok(count) => data.extend(&chunk[..count])?,
            Err(EINTR) => continue,
            Err(error) => return Err(error),
        }
    }
}
