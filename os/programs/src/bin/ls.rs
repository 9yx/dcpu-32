#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/collation.rs"]
mod collation;
#[path = "common/display.rs"]
mod display;
#[path = "common/time_locale.rs"]
mod time_locale;

use alloc::vec::Vec;
use core::cmp::Ordering;
use dcpu32_programs::{
    accounts, calendar::resolve_timezone, calendar_format,
    io::{diagnostic, number, write_all},
    listing::{block_units, display_name, permissions, Grid, Hidden, Layout, Mark, NameCharacter, NameDecoder, Sort, Timestamp},
    startup::Startup,
};
use dcpu32_user::{
    allocator::Allocator, close, dirent::DirEntry, fstat, fstatat, isatty, lstat, open, openat, read_dir,
    readlinkat, stat, tcgetwinsize,
    calendar::{TimeLocale, TimeZone},
    ffi::wcwidth,
    stat::{Stat, Timespec, S_IFBLK, S_IFCHR, S_IFDIR, S_IFLNK, S_IFMT},
    time::{clock_gettime, CLOCK_REALTIME},
    AT_FDCWD, AT_SYMLINK_NOFOLLOW, EAGAIN, EIO, ELOOP, ENAMETOOLONG, ENOMEM, O_CLOEXEC, O_DIRECTORY,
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
    layout: Layout,
    time_sort: bool,
    directories_as_files: bool,
    inode: bool,
    blocks: bool,
    kibibytes: bool,
    omit_user: bool,
    omit_group: bool,
    numeric: bool,
    quote: bool,
    recursive: bool,
    reverse: bool,
}

impl Options {
    fn flag(&mut self, byte: u8) -> bool {
        match byte {
            b'1' if self.long() => (),
            b'1' => self.layout = Layout::Lines,
            b'a' => self.hidden = Hidden::All,
            b'A' => self.hidden = Hidden::AlmostAll,
            b'C' => self.layout = Layout::Columns,
            b'c' => self.use_time(Timestamp::Changed),
            b'd' => self.directories_as_files = true,
            b'F' => self.mark = Mark::FileType,
            b'H' => self.follow = Follow::Arguments,
            b'L' => self.follow = Follow::All,
            b'f' => self.sort = Sort::DirectoryOrder,
            b'g' => { self.layout = Layout::Long; self.omit_user = true; }
            b'i' => self.inode = true,
            b'k' => self.kibibytes = true,
            b'l' => self.layout = Layout::Long,
            b'm' => self.layout = Layout::Commas,
            b'n' => { self.layout = Layout::Long; self.numeric = true; }
            b'o' => { self.layout = Layout::Long; self.omit_group = true; }
            b'p' => self.mark = Mark::Directory,
            b'q' => self.quote = true,
            b'R' => self.recursive = true,
            b'r' => self.reverse = true,
            b's' => self.blocks = true,
            b'S' if !matches!(self.sort, Sort::DirectoryOrder) => self.sort = Sort::Size,
            b't' if !matches!(self.sort, Sort::DirectoryOrder) => {
                self.time_sort = true;
                self.sort = Sort::Time;
            }
            b'S' | b't' => (),
            b'u' => self.use_time(Timestamp::Accessed),
            b'x' => self.layout = Layout::Across,
            _ => return false,
        }
        true
    }

    fn use_time(&mut self, time: Timestamp) {
        self.time = time;
        if self.time_sort && !matches!(self.sort, Sort::DirectoryOrder) {
            self.sort = Sort::Time;
        }
    }

    fn long(&self) -> bool {
        self.layout == Layout::Long
    }

    fn needs_metadata(&self) -> bool {
        self.long() || self.blocks || self.mark != Mark::None || self.recursive || self.follow == Follow::All
            || matches!(self.sort, Sort::Size | Sort::Time)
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
            diagnostic(NAME, b"", b"usage: ls [-1ACFHLRSacdfgiklmnopqrstux] [file...]");
            return 2;
        }
    }
    if matches!(options.sort, Sort::DirectoryOrder) {
        options.hidden = Hidden::All;
    }
    options.quote |= isatty(1).unwrap_or(false);
    let width = if options.layout.uses_width() { output_width(start) } else { 0 };
    let decode = (options.quote || options.layout.uses_width()).then(|| {
        display::decode_from_environment(|value, bytes| NameCharacter {
            bytes,
            columns: usize::try_from(wcwidth(value as i32)).ok(),
        }, NameCharacter::UNDECODED)
    });
    let (now, timestamp_locale) = if options.long() {
        (clock_gettime(CLOCK_REALTIME).unwrap_or_default(), time_locale::from_environment(start))
    } else {
        (Timespec::default(), dcpu32_user::ffi::time_locale())
    };
    let collate = (!matches!(options.sort, Sort::DirectoryOrder)).then(|| collation::from_environment(start));
    let mut zone_data = Vec::new();
    let timezone = if options.long() {
        let name = start.environment().find_map(|item| item.strip_prefix(b"TZ=")).unwrap_or_default();
        resolve_timezone(name, &mut zone_data).unwrap_or(TimeZone::UTC)
    } else {
        TimeZone::UTC
    };
    let mut listing = Listing {
        options,
        collate,
        decode_name: decode.as_ref().map(|decode| decode as &NameDecoder<'_>),
        timezone,
        timestamp_locale,
        width,
        now,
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

fn output_width(start: &Startup<'_>) -> usize {
    start.environment().find_map(|item| item.strip_prefix(b"COLUMNS="))
        .and_then(|value| core::str::from_utf8(value).ok())
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|&width| width != 0)
        .or_else(|| tcgetwinsize(1).ok().map(|size| usize::from(size.ws_col)).filter(|&width| width != 0))
        .unwrap_or(80)
}

struct Listing<'a, C> {
    options: Options,
    collate: Option<C>,
    decode_name: Option<&'a NameDecoder<'a>>,
    timezone: TimeZone<'a>,
    timestamp_locale: &'a TimeLocale,
    width: usize,
    now: Timespec,
    line: Vec<u8>,
    printed: bool,
    status: i32,
}

enum Visit {
    Enter(Vec<u8>, bool),
    Leave,
}

struct Ancestor {
    end: usize,
    identity: (u32, u64),
}

impl<C: Fn(&[u8], &[u8]) -> Ordering> Listing<'_, C> {
    fn error(&mut self, name: &[u8], message: &[u8]) {
        self.status = 1;
        diagnostic(NAME, name, message);
    }

    fn sort_entries(&self, entries: &mut [Entry]) {
        let Some(collate) = &self.collate else { return };
        entries.sort_unstable_by(|left, right| {
            let order = self.options.sort.compare(
                self.options.time, (&left.name, &left.info), (&right.name, &right.info), collate,
            );
            if self.options.reverse { order.reverse() } else { order }
        });
    }

    fn operands<'a>(&mut self, names: impl Iterator<Item = &'a [u8]>, multiple: bool) -> Result<(), u32> {
        let mut files = Vec::new();
        let mut directories = Vec::new();
        for name in names {
            match self.operand_info(name) {
                Ok(info) => {
                    let entry = Entry { name: copy_name(name)?, info };
                    let group = if entry.is_directory() && !self.options.directories_as_files {
                        &mut directories
                    } else {
                        &mut files
                    };
                    append(group, entry)?;
                }
                Err(_) => self.error(name, b"cannot access"),
            }
        }
        self.sort_entries(&mut files);
        self.sort_entries(&mut directories);
        self.print_entries(AT_FDCWD, &files)?;
        for entry in directories {
            self.walk(entry.name, multiple)?;
        }
        Ok(())
    }

    fn operand_info(&self, name: &[u8]) -> Result<Stat, u32> {
        if self.options.follow != Follow::Default {
            return stat(name);
        }
        let info = lstat(name)?;
        if info.st_mode & S_IFMT == S_IFLNK && !self.options.directories_as_files
            && !self.options.long() && self.options.mark != Mark::FileType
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
            let opened = match open(&path, flags) {
                Err(ENAMETOOLONG) if child => open_deep_directory(&path, flags, &ancestors),
                result => result,
            };
            let fd = match opened {
                Ok(fd) => fd,
                Err(_) => { self.error(&path, b"cannot open directory"); continue; }
            };
            let result = self.print_directory(fd, &path, heading, &ancestors);
            let closed = close(fd);
            match result.and_then(|value| closed.map(|()| value)) {
                Ok((identity, entries)) if self.options.recursive => {
                    append(&mut ancestors, Ancestor { end: path.len(), identity })?;
                    append(&mut visits, Visit::Leave)?;
                    for entry in entries.into_iter().rev().filter(|entry| entry.is_directory()) {
                        if matches!(entry.name.as_slice(), b"." | b"..") {
                            continue;
                        }
                        append(&mut visits, Visit::Enter(child_path(&path, &entry.name)?, true))?;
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
        &mut self, fd: i32, path: &[u8], heading: bool, ancestors: &[Ancestor],
    ) -> Result<((u32, u64), Vec<Entry>), u32> {
        let identity = if self.options.recursive {
            let info = fstat(fd)?;
            let identity = (info.st_dev, info.st_ino);
            if ancestors.iter().any(|entry| entry.identity == identity) { return Err(ELOOP); }
            identity
        } else {
            (0, 0)
        };
        let mut entries = self.read_entries(fd)?;
        self.sort_entries(&mut entries);
        if heading || self.options.recursive {
            self.line.clear();
            if self.printed { self.line.push(b'\n'); }
            self.push_name(path);
            self.line.extend_from_slice(b":\n");
            self.output()?;
        }
        if self.options.long() || self.options.blocks {
            let total = entries.iter().fold(0u64, |sum, entry| sum.saturating_add(entry.info.st_blocks.max(0) as u64));
            self.line.clear();
            self.line.extend_from_slice(b"total ");
            self.line.extend_from_slice(number(block_units(total, self.options.kibibytes), &mut [0; 20]));
            self.line.push(b'\n');
            self.output()?;
        }
        self.print_entries(fd, &entries)?;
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

    fn print_entries(&mut self, fd: i32, entries: &[Entry]) -> Result<(), u32> {
        match self.options.layout {
            Layout::Lines | Layout::Long => {
                for entry in entries {
                    self.line.clear();
                    self.append_entry(fd, entry)?;
                    self.finish_line()?;
                }
            }
            Layout::Columns | Layout::Across => {
                let longest = entries.iter().map(|entry| self.short_width(entry)).max().unwrap_or(0);
                let grid = Grid::new(entries.len(), longest, self.width, self.options.layout == Layout::Across);
                for row in 0..grid.rows {
                    self.line.clear();
                    let mut columns = 0;
                    for (column, index) in grid.row(row).enumerate() {
                        let start = column * grid.stride;
                        let padding = start.saturating_sub(columns);
                        self.line.try_reserve(padding).map_err(|_| ENOMEM)?;
                        self.line.resize(self.line.len() + padding, b' ');
                        columns = start.saturating_add(self.append_entry(fd, &entries[index])?);
                    }
                    self.finish_line()?;
                }
            }
            Layout::Commas => {
                self.line.clear();
                let mut columns = 0usize;
                for (index, entry) in entries.iter().enumerate() {
                    if !self.line.is_empty() {
                        self.line.extend_from_slice(b", ");
                        columns = columns.saturating_add(2);
                        let suffix = 2 * usize::from(index + 1 < entries.len());
                        if columns.saturating_add(self.short_width(entry)).saturating_add(suffix) > self.width {
                            self.finish_line()?;
                            self.line.clear();
                            columns = 0;
                        }
                    }
                    columns = columns.saturating_add(self.append_entry(fd, entry)?);
                }
                if !entries.is_empty() {
                    self.finish_line()?;
                }
            }
        }
        Ok(())
    }

    fn short_width(&self, entry: &Entry) -> usize {
        let inode = self.options.inode.then(|| number(entry.info.st_ino, &mut [0; 20]).len() + 1);
        let blocks = self.options.blocks.then(|| number(self.blocks(entry), &mut [0; 20]).len() + 1);
        let width = self.decode_name.map_or(entry.name.len(), |decode| {
            display_name(&entry.name, self.options.quote, decode, |_| ())
        });
        let extra = usize::from(self.mark(entry).is_some()) + inode.unwrap_or(0) + blocks.unwrap_or(0);
        width.saturating_add(extra)
    }

    fn blocks(&self, entry: &Entry) -> u64 {
        block_units(entry.info.st_blocks.max(0) as u64, self.options.kibibytes)
    }

    fn mark(&self, entry: &Entry) -> Option<u8> {
        self.options.mark.suffix(entry.info.st_mode)
            .filter(|&mark| mark != b'/' || !entry.name.ends_with(b"/"))
    }

    fn append_entry(&mut self, fd: i32, entry: &Entry) -> Result<usize, u32> {
        let info = &entry.info;
        let start = self.line.len();
        if self.options.inode {
            self.push_number(info.st_ino);
        }
        if self.options.blocks {
            self.push_number(self.blocks(entry));
        }
        if self.options.long() {
            self.line.extend_from_slice(&permissions(info.st_mode));
            self.line.push(b' ');
            self.push_number(u64::from(info.st_nlink));
            if !self.options.omit_user {
                self.push_id(info.st_uid, accounts::user_name);
            }
            if !self.options.omit_group {
                self.push_id(info.st_gid, accounts::group_name);
            }
            if matches!(info.st_mode & S_IFMT, S_IFCHR | S_IFBLK) {
                self.line.extend_from_slice(number(u64::from(info.st_rdev >> 16), &mut [0; 20]));
                self.line.push(b',');
                self.push_number(u64::from(info.st_rdev & u32::from(u16::MAX)));
            } else {
                self.push_number(info.st_size.max(0) as u64);
            }
            calendar_format::long_listing_date(&mut |bytes| {
                self.line.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
                self.line.extend_from_slice(bytes);
                Ok(())
            }, self.options.time.select(info), self.now, &self.timezone, self.timestamp_locale)?;
            self.line.push(b' ');
        }
        let prefix = self.line.len() - start;
        let mut width = prefix.saturating_add(self.push_name(&entry.name));
        if let Some(mark) = self.mark(entry) {
            self.line.push(mark);
            width = width.saturating_add(1);
        }
        if self.options.long() && info.st_mode & S_IFMT == S_IFLNK {
            let mut target = [0u8; PATH_MAX];
            match readlinkat(fd, &entry.name, &mut target) {
                Ok(len) => { self.line.extend_from_slice(b" -> "); self.push_name(&target[..len]); }
                Err(_) => self.error(&entry.name, b"cannot read symbolic link"),
            }
        }
        Ok(width)
    }

    fn finish_line(&mut self) -> Result<(), u32> {
        self.line.push(b'\n');
        self.output()
    }

    fn push_name(&mut self, name: &[u8]) -> usize {
        if let Some(decode) = self.decode_name {
            display_name(name, self.options.quote, decode, |bytes| self.line.extend_from_slice(bytes))
        } else {
            self.line.extend_from_slice(name);
            name.len()
        }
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

fn open_deep_directory(path: &[u8], flags: u32, ancestors: &[Ancestor]) -> Result<i32, u32> {
    // Keep the full name for output, but restart lookup at a prefix the server
    // accepts and pass only one component per subsequent open.
    let mut index = ancestors.iter().rposition(|ancestor| ancestor.end < PATH_MAX).ok_or(ENAMETOOLONG)?;
    let mut fd = loop {
        let prefix_flags = if index == 0 { flags & !O_NOFOLLOW } else { flags };
        match open(&path[..ancestors[index].end], prefix_flags) {
            Err(ENAMETOOLONG) if index > 0 => index -= 1,
            result => break result?,
        }
    };
    let ends = ancestors[index + 1..].iter().map(|ancestor| ancestor.end)
        .chain(core::iter::once(path.len()));
    for (ancestor, end) in ancestors[index..].iter().zip(ends) {
        let component = &path[ancestor.end..end];
        let name = component.strip_prefix(b"/").unwrap_or(component);
        let next = fstat(fd).and_then(|info| {
            if (info.st_dev, info.st_ino) != ancestor.identity {
                return Err(EAGAIN);
            }
            openat(fd, name, flags, 0)
        });
        let _ = close(fd);
        fd = next?;
    }
    Ok(fd)
}

fn child_path(parent: &[u8], name: &[u8]) -> Result<Vec<u8>, u32> {
    let slash = usize::from(!parent.ends_with(b"/"));
    let len = parent.len() + slash + name.len();
    let mut path = Vec::new();
    path.try_reserve_exact(len).map_err(|_| ENOMEM)?;
    path.extend_from_slice(parent);
    if slash != 0 { path.push(b'/'); }
    path.extend_from_slice(name);
    Ok(path)
}
