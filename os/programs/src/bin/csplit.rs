#![no_std]
#![no_main]

extern crate alloc;

#[path = "csplit/sections.rs"]
mod sections;
#[path = "common/regular_output.rs"]
mod regular_output;

use alloc::vec::Vec;
use dcpu32_programs::{io::{diagnostic, input, number, write_all}, startup::Startup};
use dcpu32_user::{
    allocator::Buffer, close, fstat, fstatat, openat, read, unlinkat,
    config::{PC_NAME_MAX, fpathconf},
    ffi::{LC_COLLATE, locale_name_from_environment, locale_regex_case, locale_regex_class,
        named_collation, select_environment_ctype},
    regex::{CompileError, Regex, Syntax},
    stat::Stat,
    AT_FDCWD, AT_SYMLINK_NOFOLLOW, EEXIST, EINTR, EINVAL, ENAMETOOLONG, ENOMEM, EOVERFLOW,
    O_CLOEXEC, O_CREAT, O_EXCL, O_NONBLOCK, O_SEARCH, O_WRONLY, PATH_MAX,
};
use sections::{Sections, decimal};
use regular_output::{same_file, truncate_output};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;
const NAME: &[u8] = b"csplit";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let (mut prefix, mut digits) = (b"xx".as_slice(), 2);
    let (mut keep, mut silent) = (false, false);
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" {
            break;
        }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'k' => keep = true,
                b's' => silent = true,
                b'f' | b'n' => {
                    let value = if rest.is_empty() { args.next() } else { Some(rest) };
                    let Some(value) = value else { return usage() };
                    if flag == b'f' {
                        prefix = value;
                    } else {
                        let Some(width) = decimal(value).filter(|&width| width != 0) else { return usage() };
                        digits = width;
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    let Some(file) = args.next() else { return usage() };
    if args.peek().is_none() {
        return usage();
    }

    let compile = |pattern: &[u8]| {
        let _ = unsafe { select_environment_ctype() };
        let collation = locale_name_from_environment(LC_COLLATE, |name| start.environment_value(name))
            .and_then(|name| named_collation(name).ok())
            .and_then(|profile| profile.pattern_record());
        Regex::compile_with_ctype(
            pattern, Syntax::Basic, locale_regex_class, collation, locale_regex_case(), false,
        ).map_err(|error| match error {
            CompileError::Syntax(_) => EINVAL,
            CompileError::Space => ENOMEM,
        })
    };
    match input(file, |fd| split(fd, prefix, digits, keep, silent, &mut args, compile)) {
        Ok(()) => 0,
        Err(error) => {
            let message = match error {
                EINVAL => b"invalid split operand, line range, or output file".as_slice(),
                ENAMETOOLONG => b"output name is too long",
                EOVERFLOW => b"split range or output suffixes exhausted",
                ENOMEM => b"not enough memory to split input",
                _ => b"cannot read input or write output files",
            };
            diagnostic(NAME, file, message);
            1
        }
    }
}
fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: csplit [-ks] [-f prefix] [-n digits] file operand...");
    1
}

fn split<'a>(
    fd: i32, prefix: &[u8], digits: usize, keep: bool, silent: bool,
    args: impl Iterator<Item = &'a [u8]>,
    compile: impl Fn(&[u8]) -> Result<Regex, u32>,
) -> Result<(), u32> {
    if prefix.len().checked_add(digits).is_none_or(|size| size >= PATH_MAX) {
        return Err(ENAMETOOLONG);
    }
    let source = fstat(fd)?;
    let (parent, stem) = match prefix.iter().rposition(|&byte| byte == b'/') {
        Some(slash) => prefix.split_at(slash + 1),
        None => (b".".as_slice(), prefix),
    };
    let dir = openat(AT_FDCWD, parent, O_SEARCH | O_CLOEXEC, 0)?;
    let result = (|| {
        if fpathconf(dir, PC_NAME_MAX)?.is_some_and(|max| stem.len() + digits > max as usize) {
            return Err(ENAMETOOLONG);
        }
        let mut bytes = Buffer::new();
        let mut block = [0; 4096];
        loop {
            match read(fd, &mut block) {
                Ok(0) => break,
                Ok(count) => bytes.extend(&block[..count])?,
                Err(EINTR) => continue,
                Err(error) => return Err(error),
            }
        }
        let mut name = [b'0'; PATH_MAX];
        name[..stem.len()].copy_from_slice(stem);
        let mut output = Output {
            source, dir, name: &mut name[..stem.len() + digits], digits,
            next: 0, created: Vec::new(), keep, silent,
        };
        let result = Sections::new(&bytes)?.split(args, compile, |section| output.write(section));
        if result.is_err() && !keep {
            output.remove_created();
        }
        result
    })();
    result.and(close(dir))
}

struct Output<'a> {
    source: Stat,
    dir: i32,
    name: &'a mut [u8],
    digits: usize,
    next: u64,
    created: Vec<(u64, Stat)>,
    keep: bool,
    silent: bool,
}

impl Output<'_> {
    fn set_suffix(&mut self, index: u64) -> Result<(), u32> {
        let mut decimal = [0; 20];
        let value = number(index, &mut decimal);
        if value.len() > self.digits {
            return Err(EOVERFLOW);
        }
        let end = self.name.len();
        self.name[end - self.digits..end - value.len()].fill(b'0');
        self.name[end - value.len()..].copy_from_slice(value);
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), u32> {
        self.set_suffix(self.next)?;
        if !self.keep {
            self.created.try_reserve(1).map_err(|_| ENOMEM)?;
        }
        let flags = O_WRONLY | O_CLOEXEC | O_NONBLOCK;
        let (fd, new) = match openat(self.dir, self.name, flags | O_CREAT | O_EXCL, 0o666) {
            Ok(fd) => (fd, true),
            Err(EEXIST) => (openat(self.dir, self.name, flags, 0)?, false),
            Err(error) => return Err(error),
        };
        let result = (|| {
            if !new {
                truncate_output(fd, self.source)?;
            } else if !self.keep {
                self.created.push((self.next, fstat(fd)?));
            }
            write_all(fd, bytes)
        })();
        result.and(close(fd))?;
        self.next = self.next.checked_add(1).ok_or(EOVERFLOW)?;
        if !self.silent {
            write_all(1, number(bytes.len() as u64, &mut [0; 20]))?;
            write_all(1, b"\n")?;
        }
        Ok(())
    }

    fn remove_created(&mut self) {
        while let Some((index, stat)) = self.created.pop() {
            if self.set_suffix(index).is_ok()
                && fstatat(self.dir, self.name, AT_SYMLINK_NOFOLLOW).is_ok_and(|found| same_file(found, stat))
                && unlinkat(self.dir, self.name, 0).is_err()
            {
                diagnostic(NAME, self.name, b"cannot remove output file");
            }
        }
    }
}
