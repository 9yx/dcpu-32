#![no_std]
#![no_main]

extern crate alloc;

use alloc::{string::String, vec::Vec};
use dcpu32_programs::{
    accounts, calendar::LocalTime, calendar_format,
    io::{diagnostic, number, write_all},
    listing::{permissions, Hidden, Mark, Sort, Timestamp},
    startup::Startup,
};
use dcpu32_user::{
    allocator::Allocator, close, dirent::DirEntry, fstat, fstatat, isatty, lstat, open, read_dir,
    readlinkat, stat,
    stat::{Stat, S_IFDIR, S_IFLNK, S_IFMT},
    time::{clock_gettime, CLOCK_REALTIME},
    AT_FDCWD, AT_SYMLINK_NOFOLLOW, EIO, ELOOP, ENAMETOOLONG, ENOMEM, O_CLOEXEC, O_DIRECTORY,
    O_NOFOLLOW, O_RDONLY, PATH_MAX,
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

const NAME: &[u8] = b"ls";

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Follow {
    #[default]
    Default,
    Arguments,
    All,
}

#[derive(Default)]
struct Options {
    hidden: Hidden,
    mark: Mark,
    sort: Sort,
    time: Timestamp,
    follow: Follow,
    directories_as_files: bool,
    inode: bool,
    long: bool,
    numeric: bool,
    quote: bool,
    recursive: bool,
    reverse: bool,
}

impl Options {
    fn flag(&mut self, byte: u8) -> bool {
        match byte {
            b'1' => (),
            b'a' => self.hidden = Hidden::All,
            b'A' => self.hidden = Hidden::AlmostAll,
            b'c' => self.time = Timestamp::Changed,
            b'd' => self.directories_as_files = true,
            b'F' => self.mark = Mark::FileType,
            b'H' => self.follow = Follow::Arguments,
            b'L' => self.follow = Follow::All,
            b'f' => self.sort = Sort::DirectoryOrder,
            b'i' => self.inode = true,
            b'l' => self.long = true,
            b'n' => { self.long = true; self.numeric = true; }
            b'p' => self.mark = Mark::Directory,
            b'q' => self.quote = true,
            b'R' => self.recursive = true,
            b'r' => self.reverse = true,
            b'S' if !matches!(self.sort, Sort::DirectoryOrder) => self.sort = Sort::Size,
            b't' if !matches!(self.sort, Sort::DirectoryOrder) => self.sort = Sort::Time,
            b'S' | b't' => (),
            b'u' => self.time = Timestamp::Accessed,
            _ => return false,
        }
        true
    }

    fn needs_metadata(&self) -> bool {
        self.long || self.mark != Mark::None || self.recursive || self.follow == Follow::All
            || matches!(self.sort, Sort::Size | Sort::Time)
    }

    fn sort_entries(&self, entries: &mut [Entry], operands: bool) {
        if matches!(self.sort, Sort::DirectoryOrder) {
            return;
        }
        entries.sort_unstable_by(|left, right| {
            let directories = if operands && !self.directories_as_files {
                left.is_directory().cmp(&right.is_directory())
            } else {
                core::cmp::Ordering::Equal
            };
            directories.then_with(|| {
                let order = self.sort.compare(self.time, (&left.name, &left.info), (&right.name, &right.info));
                if self.reverse { order.reverse() } else { order }
            })
        });
    }
}

struct Entry {
    name: Vec<u8>,
    info: Stat,
}

impl Entry {
    fn is_directory(&self) -> bool {
        self.info.st_mode & S_IFMT == S_IFDIR
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let mut options = Options::default();
    let mut args = start.operands().peekable();
    while let Some(option) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if option == b"--" {
            break;
        }
        if !option[1..].iter().all(|&byte| options.flag(byte)) {
            diagnostic(NAME, option, b"unknown option");
            diagnostic(NAME, b"", b"usage: ls [-1AaFHLRSacdfilnpqrtu] [file...]");
            return 2;
        }
    }
    if matches!(options.sort, Sort::DirectoryOrder) {
        options.hidden = Hidden::All;
    }
    options.quote |= isatty(1).unwrap_or(false);
    let mut listing = Listing {
        options,
        timezone: start.environment().find_map(|item| item.strip_prefix(b"TZ=")).unwrap_or(b"UTC0"),
        now: clock_gettime(CLOCK_REALTIME).map_or(0, |time| time.tv_sec),
        line: Vec::new(),
        printed: false,
        status: 0,
    };
    let first = args.next();
    let multiple = args.peek().is_some();
    let result = listing.operands(core::iter::once(first.unwrap_or(b".")).chain(args), multiple);
    if result.is_err() {
        listing.error(b"", b"cannot complete listing");
    }
    listing.status
}

struct Listing<'a> {
    options: Options,
    timezone: &'a [u8],
    now: i64,
    line: Vec<u8>,
    printed: bool,
    status: i32,
}

enum Visit {
    Enter(Vec<u8>, bool),
    Leave,
}

impl Listing<'_> {
    fn error(&mut self, name: &[u8], message: &[u8]) {
        self.status = 1;
        diagnostic(NAME, name, message);
    }

    fn operands<'a>(&mut self, names: impl Iterator<Item = &'a [u8]>, multiple: bool) -> Result<(), u32> {
        let mut entries = Vec::new();
        for name in names {
            match self.operand_info(name) {
                Ok(info) => append(&mut entries, Entry { name: copy_name(name)?, info })?,
                Err(_) => self.error(name, b"cannot access"),
            }
        }
        self.options.sort_entries(&mut entries, true);
        for entry in entries {
            if entry.is_directory() && !self.options.directories_as_files {
                self.walk(entry.name, multiple)?;
            } else {
                self.print_entry(AT_FDCWD, &entry)?;
            }
        }
        Ok(())
    }

    fn operand_info(&self, name: &[u8]) -> Result<Stat, u32> {
        if self.options.follow != Follow::Default {
            return stat(name);
        }
        let info = lstat(name)?;
        if info.st_mode & S_IFMT == S_IFLNK && !self.options.directories_as_files
            && !self.options.long && self.options.mark != Mark::FileType
        {
            if let Ok(target) = stat(name) {
                if target.st_mode & S_IFMT == S_IFDIR {
                    return Ok(target);
                }
            }
        }
        Ok(info)
    }

    fn walk(&mut self, name: Vec<u8>, heading: bool) -> Result<(), u32> {
        let mut visits = Vec::new();
        let mut ancestors = Vec::new();
        append(&mut visits, Visit::Enter(name, false))?;
        while let Some(visit) = visits.pop() {
            let Visit::Enter(path, child) = visit else { ancestors.pop(); continue; };
            let flags = O_RDONLY | O_DIRECTORY | O_CLOEXEC
                | if child && self.options.follow != Follow::All { O_NOFOLLOW } else { 0 };
            let fd = match open(&path, flags) {
                Ok(fd) => fd,
                Err(_) => { self.error(&path, b"cannot open directory"); continue; }
            };
            let result = self.print_directory(fd, &path, heading, &ancestors);
            let closed = close(fd);
            match result.and_then(|value| closed.map(|()| value)) {
                Ok((identity, entries)) if self.options.recursive => {
                    append(&mut ancestors, identity)?;
                    append(&mut visits, Visit::Leave)?;
                    for entry in entries.into_iter().rev().filter(|entry| entry.is_directory()) {
                        if matches!(entry.name.as_slice(), b"." | b"..") {
                            continue;
                        }
                        match child_path(&path, &entry.name) {
                            Ok(child) => append(&mut visits, Visit::Enter(child, true))?,
                            Err(ENAMETOOLONG) => self.error(&entry.name, b"path too long"),
                            Err(error) => return Err(error),
                        }
                    }
                }
                Ok(_) => (),
                Err(ELOOP) => self.error(&path, b"directory cycle"),
                Err(ENOMEM) => return Err(ENOMEM),
                Err(_) => self.error(&path, b"cannot list directory"),
            }
        }
        Ok(())
    }

    fn print_directory(
        &mut self, fd: i32, path: &[u8], heading: bool, ancestors: &[(u32, u64)],
    ) -> Result<((u32, u64), Vec<Entry>), u32> {
        let identity = if self.options.recursive {
            let info = fstat(fd)?;
            let identity = (info.st_dev, info.st_ino);
            if ancestors.contains(&identity) { return Err(ELOOP); }
            identity
        } else {
            (0, 0)
        };
        let mut entries = self.read_entries(fd)?;
        self.options.sort_entries(&mut entries, false);
        if heading || self.options.recursive {
            self.line.clear();
            if self.printed { self.line.push(b'\n'); }
            self.push_name(path);
            self.line.extend_from_slice(b":\n");
            self.output()?;
        }
        if self.options.long {
            let total = entries.iter().fold(0u64, |sum, entry| sum.saturating_add(entry.info.st_blocks.max(0) as u64));
            self.line.clear();
            self.line.extend_from_slice(b"total ");
            self.line.extend_from_slice(number(total, &mut [0; 20]));
            self.line.push(b'\n');
            self.output()?;
        }
        for entry in &entries {
            self.print_entry(fd, entry)?;
        }
        Ok((identity, entries))
    }

    fn read_entries(&mut self, fd: i32) -> Result<Vec<Entry>, u32> {
        let mut entries = Vec::new();
        let mut batch = [DirEntry::EMPTY; 4];
        let flags = if self.options.follow == Follow::All { 0 } else { AT_SYMLINK_NOFOLLOW };
        loop {
            let count = read_dir(fd, &mut batch, 0)?;
            if count == 0 { return Ok(entries); }
            for record in &batch[..count] {
                let name = record.name();
                if name.is_empty() || name.contains(&b'/') { return Err(EIO); }
                if !self.options.hidden.includes(name) { continue; }
                let info = if self.options.needs_metadata() {
                    match fstatat(fd, name, flags) {
                        Ok(info) => info,
                        Err(_) => { self.error(name, b"cannot access"); continue; }
                    }
                } else {
                    let mut info = Stat::default();
                    info.st_ino = record.d_ino;
                    info
                };
                append(&mut entries, Entry { name: copy_name(name)?, info })?;
            }
        }
    }

    fn print_entry(&mut self, fd: i32, entry: &Entry) -> Result<(), u32> {
        self.line.clear();
        let info = &entry.info;
        if self.options.inode {
            self.push_number(info.st_ino);
        }
        if self.options.long {
            self.line.extend_from_slice(&permissions(info.st_mode));
            self.line.push(b' ');
            self.push_number(u64::from(info.st_nlink));
            self.push_id(info.st_uid, accounts::user_name);
            self.push_id(info.st_gid, accounts::group_name);
            self.push_number(info.st_size.max(0) as u64);
            let seconds = self.options.time.select(info).tv_sec;
            let format = if (0..180 * 86_400).contains(&self.now.saturating_sub(seconds)) {
                "%b %e %H:%M"
            } else {
                "%b %e  %Y"
            };
            let mut date = String::new();
            if let Some(time) = LocalTime::new(seconds, self.timezone).or_else(|| LocalTime::new(seconds, b"UTC0")) {
                calendar_format::format(&mut date, format, &time).map_err(|_| EIO)?;
            }
            self.line.extend_from_slice(date.as_bytes());
            self.line.push(b' ');
        }
        self.push_name(&entry.name);
        if let Some(mark) = self.options.mark.suffix(info.st_mode) {
            if mark != b'/' || !entry.name.ends_with(b"/") { self.line.push(mark); }
        }
        if self.options.long && info.st_mode & S_IFMT == S_IFLNK {
            let mut target = [0u8; PATH_MAX];
            match readlinkat(fd, &entry.name, &mut target) {
                Ok(len) => { self.line.extend_from_slice(b" -> "); self.push_name(&target[..len]); }
                Err(_) => self.error(&entry.name, b"cannot read symbolic link"),
            }
        }
        self.line.push(b'\n');
        self.output()
    }

    fn push_name(&mut self, name: &[u8]) {
        self.line.extend(name.iter().map(|&byte| {
            if self.options.quote && !(byte == b' ' || byte.is_ascii_graphic()) { b'?' } else { byte }
        }));
    }

    fn push_number(&mut self, value: u64) {
        self.line.extend_from_slice(number(value, &mut [0; 20]));
        self.line.push(b' ');
    }

    fn push_id(&mut self, id: u32, lookup: impl FnOnce(u32, &mut [u8]) -> Option<usize>) {
        let mut name = [0u8; 128];
        if let Some(count) = (!self.options.numeric).then(|| lookup(id, &mut name)).flatten() {
            self.line.extend_from_slice(&name[..count]);
            self.line.push(b' ');
        } else {
            self.push_number(u64::from(id));
        }
    }

    fn output(&mut self) -> Result<(), u32> {
        write_all(1, &self.line)?;
        self.printed = true;
        Ok(())
    }
}

fn append<T>(entries: &mut Vec<T>, entry: T) -> Result<(), u32> {
    entries.try_reserve(1).map_err(|_| ENOMEM)?;
    entries.push(entry);
    Ok(())
}

fn copy_name(name: &[u8]) -> Result<Vec<u8>, u32> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(name.len()).map_err(|_| ENOMEM)?;
    bytes.extend_from_slice(name);
    Ok(bytes)
}

fn child_path(parent: &[u8], name: &[u8]) -> Result<Vec<u8>, u32> {
    let slash = usize::from(!parent.ends_with(b"/"));
    let len = parent.len() + slash + name.len();
    if len >= PATH_MAX { return Err(ENAMETOOLONG); }
    let mut path = Vec::new();
    path.try_reserve_exact(len).map_err(|_| ENOMEM)?;
    path.extend_from_slice(parent);
    if slash != 0 { path.push(b'/'); }
    path.extend_from_slice(name);
    Ok(path)
}
