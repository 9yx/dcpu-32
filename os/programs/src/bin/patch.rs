#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/atomic_file.rs"]
mod atomic_file;
#[path = "patch/apply.rs"]
mod apply;
#[path = "patch/parse.rs"]
mod parse;

use alloc::vec::Vec;
use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{
    EINVAL, EINTR, ENOENT, ENOTDIR, O_CLOEXEC, O_NOCTTY, O_NONBLOCK, O_RDONLY, O_WRONLY, PATH_MAX,
    chdir, close, fstat, open, read, realpath_allow_missing, stat, unlink,
    stat::{S_IFMT, S_IFREG},
};
use parse::{Format, Section, extend, push};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"patch";

#[derive(Default)]
struct Options<'a> {
    format: Option<Format>,
    backup: bool,
    relaxed: bool,
    skip_applied: bool,
    reverse: bool,
    directory: Option<&'a [u8]>,
    define: Option<&'a [u8]>,
    patch: Option<&'a [u8]>,
    target: Option<&'a [u8]>,
    output: Option<&'a [u8]>,
    rejects: Option<&'a [u8]>,
    strip: Option<usize>,
}

fn run(start: &Startup<'_>) -> i32 {
    let options = match options(start) {
        Ok(options) => options,
        Err(_) => {
            diagnostic(NAME, b"", b"usage: patch [-blNR] [-c|-e|-n|-u] [-d dir] [-D macro] [-i patchfile] [-o outfile] [-p num] [-r rejectfile] [file]");
            return 2;
        }
    };
    if let Some(directory) = options.directory {
        if chdir(directory).is_err() {
            diagnostic(NAME, directory, b"cannot change directory");
            return 2;
        }
    }
    let file = options.patch.unwrap_or(b"-");
    let data = match input(file, read_contents) {
        Ok(data) => data,
        Err(_) => {
            diagnostic(NAME, file, b"cannot read patch input");
            return 2;
        }
    };
    let sections = match parse::parse(&data, options.format) {
        Ok(sections) => sections,
        Err(_) => {
            diagnostic(NAME, file, b"invalid patch input");
            return 2;
        }
    };
    let mut session = Session { options, latest: Vec::new(), backups: Vec::new(), rejected: Vec::new(), combined: Vec::new() };
    match session.apply(sections) {
        Ok(rejected) => i32::from(rejected),
        Err(_) => {
            diagnostic(NAME, b"", b"cannot apply or write patch");
            2
        }
    }
}

fn options<'a>(start: &Startup<'a>) -> Result<Options<'a>, u32> {
    let mut args = start.operands().peekable();
    let mut result = Options::default();
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" { break; }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'b' => result.backup = true,
                b'l' => result.relaxed = true,
                b'N' => result.skip_applied = true,
                b'R' => result.reverse = true,
                b'c' => result.format = Some(Format::Context),
                b'e' => result.format = Some(Format::Ed),
                b'n' => result.format = Some(Format::Normal),
                b'u' => result.format = Some(Format::Unified),
                b'd' | b'D' | b'i' | b'o' | b'p' | b'r' => {
                    let value = if rest.is_empty() { args.next().ok_or(EINVAL)? } else { rest };
                    match flag {
                        b'd' => result.directory = Some(value),
                        b'D' => {
                            let (&first, tail) = value.split_first().ok_or(EINVAL)?;
                            if !(first.is_ascii_alphabetic() || first == b'_')
                                || !tail.iter().all(|&byte| byte.is_ascii_alphanumeric() || byte == b'_')
                            {
                                return Err(EINVAL);
                            }
                            result.define = Some(value);
                        }
                        b'i' => result.patch = Some(value),
                        b'o' => result.output = Some(value),
                        b'r' => result.rejects = Some(value),
                        b'p' => {
                            let mut digits = value;
                            let count = parse::number(&mut digits)?;
                            if !digits.is_empty() { return Err(EINVAL); }
                            result.strip = Some(count);
                        }
                        _ => unreachable!(),
                    }
                    break;
                }
                _ => return Err(EINVAL),
            }
        }
    }
    result.target = args.next();
    if args.next().is_some() || (result.reverse && result.format == Some(Format::Ed)) {
        return Err(EINVAL);
    }
    Ok(result)
}

struct Existing {
    data: Vec<u8>,
    mode: u32,
}

struct Session<'a> {
    options: Options<'a>,
    latest: Vec<(Vec<u8>, Existing)>,
    backups: Vec<Vec<u8>>,
    rejected: Vec<(Vec<u8>, Vec<u8>)>,
    combined: Vec<u8>,
}

impl Session<'_> {
    fn apply(&mut self, sections: Vec<Section<'_>>) -> Result<bool, u32> {
        for mut section in sections {
            if self.options.reverse {
                if !section.ed.is_empty() { return Err(EINVAL); }
                section.paths.swap(0, 1);
                apply::reverse(&mut section.hunks);
            }
            let target = self.resolve(&section)?;
            let previous = if self.options.output.is_some() {
                self.latest.iter().position(|(name, _)| name == &target).map(|index| self.latest.remove(index).1)
            } else { None };
            let existing = match previous {
                Some(file) => Some(file),
                None => load(&target)?,
            };
            let source = existing.as_ref().map_or(b"".as_slice(), |file| file.data.as_slice());
            if !self.options.reverse && !self.options.skip_applied {
                if let Some(hunk) = section.hunks.first() {
                    if apply::appears_reversed(source, hunk, self.options.relaxed)?
                        && prompt(b"Reverse this patch? [y/N] ").is_some_and(|answer| matches!(answer.as_slice(), b"y" | b"Y" | b"yes"))
                    {
                        apply::reverse(&mut section.hunks);
                        section.paths.swap(0, 1);
                    }
                }
            }

            let result = if section.ed.is_empty() {
                apply::apply(source, &section.hunks, self.options.relaxed, self.options.skip_applied, self.options.define)?
            } else {
                if self.options.define.is_some() { return Err(EINVAL); }
                apply::ed(source, &section.ed)?
            };

            if !result.rejects.is_empty() {
                let name = match self.options.rejects {
                    Some(path) => copy(path)?,
                    None => suffix(self.options.output.unwrap_or(&target), b".rej")?,
                };
                if let Some((_, data)) = self.rejected.iter_mut().find(|(path, _)| path == &name) {
                    extend(data, &result.rejects)?;
                } else {
                    push(&mut self.rejected, (name, result.rejects))?;
                }
                diagnostic(NAME, &target, b"one or more hunks rejected");
            }

            let mode = existing.as_ref().map(|file| file.mode);
            if self.options.output.is_some() {
                extend(&mut self.combined, &result.content)?;
                let mode = match mode { Some(value) => value, None => 0o666 & !dcpu32_user::current_umask()? };
                push(&mut self.latest, (target, Existing { data: result.content, mode }))?;
            } else if source != result.content || existing.is_none() && section.paths[0] == Some(b"/dev/null") {
                self.backup(&target, existing.as_ref())?;
                if section.paths[1] == Some(b"/dev/null") && result.content.is_empty()
                    && self.options.define.is_none() && existing.is_some()
                {
                    writable(&target)?;
                    unlink(&target)?;
                } else {
                    publish(&target, mode, &result.content)?;
                }
            }
        }

        if let Some(path) = self.options.output {
            let path = canonical(path)?;
            let existing = if self.options.backup { load(&path)? } else { None };
            self.backup(&path, existing.as_ref())?;
            publish(&path, existing.as_ref().map(|file| file.mode), &self.combined)?;
        }
        let rejected = !self.rejected.is_empty();
        for (path, data) in &self.rejected {
            publish(&canonical(path)?, None, data)?;
        }
        Ok(rejected)
    }

    fn resolve(&self, section: &Section<'_>) -> Result<Vec<u8>, u32> {
        if let Some(target) = self.options.target {
            return canonical(target);
        }
        let mut create = None;
        for value in section.paths.into_iter().chain([section.index]).flatten() {
            if value == b"/dev/null" {
                continue;
            }
            let Some(name) = strip(value, self.options.strip) else { continue };
            match stat(name) {
                Ok(_) => return canonical(name),
                Err(ENOENT | ENOTDIR) => {
                    if create.is_none() { create = Some(name); }
                }
                Err(error) => return Err(error),
            }
        }
        if section.paths[0] == Some(b"/dev/null") {
            if let Some(name) = create { return canonical(name); }
        }
        let name = prompt(b"File to patch: ").ok_or(EINVAL)?;
        canonical(&name)
    }

    fn backup(&mut self, path: &[u8], original: Option<&Existing>) -> Result<(), u32> {
        if let Some(original) = original.filter(|_| self.options.backup && !self.backups.iter().any(|name| name == path)) {
            publish(&suffix(path, b".orig")?, Some(original.mode), &original.data)?;
            push(&mut self.backups, copy(path)?)?;
        }
        Ok(())
    }
}

fn strip(mut path: &[u8], components: Option<usize>) -> Option<&[u8]> {
    if let Some(count) = components {
        for _ in 0..count {
            let slash = path.iter().position(|&byte| byte == b'/')?;
            path = &path[slash..];
            let after = path.iter().position(|&byte| byte != b'/').unwrap_or(path.len());
            path = &path[after..];
        }
    } else {
        path = path.rsplit(|&byte| byte == b'/').next()?;
    }
    (!path.is_empty()).then_some(path)
}

fn copy(bytes: &[u8]) -> Result<Vec<u8>, u32> {
    let mut value = Vec::new();
    extend(&mut value, bytes)?;
    Ok(value)
}

fn suffix(path: &[u8], suffix: &[u8]) -> Result<Vec<u8>, u32> {
    let mut name = copy(path)?;
    extend(&mut name, suffix)?;
    Ok(name)
}

fn canonical(path: &[u8]) -> Result<Vec<u8>, u32> {
    let mut output = [0; PATH_MAX];
    copy(realpath_allow_missing(path, &mut output)?)
}

fn read_contents(fd: i32) -> Result<Vec<u8>, u32> {
    let mut out = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        match read(fd, &mut buffer) {
            Ok(0) => return Ok(out),
            Ok(count) => extend(&mut out, &buffer[..count])?,
            Err(EINTR) => continue,
            Err(error) => return Err(error),
        }
    }
}

fn load(path: &[u8]) -> Result<Option<Existing>, u32> {
    let fd = match open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC) {
        Ok(fd) => fd,
        Err(ENOENT) => return Ok(None),
        Err(error) => return Err(error),
    };
    let result = (|| {
        let stat = fstat(fd)?;
        if stat.st_mode & S_IFMT != S_IFREG { return Err(EINVAL); }
        Ok(Some(Existing { data: read_contents(fd)?, mode: stat.st_mode & 0o777 }))
    })();
    let closed = close(fd);
    result.and_then(|file| closed.map(|()| file))
}

fn writable(path: &[u8]) -> Result<(), u32> {
    let fd = match open(path, O_WRONLY | O_NONBLOCK | O_CLOEXEC) {
        Ok(fd) => fd,
        Err(ENOENT) => return Ok(()),
        Err(error) => return Err(error),
    };
    let result = fstat(fd).and_then(|stat| {
        if stat.st_mode & S_IFMT == S_IFREG { Ok(()) } else { Err(EINVAL) }
    });
    result.and(close(fd))
}

fn publish(path: &[u8], mode: Option<u32>, data: &[u8]) -> Result<(), u32> {
    writable(path)?;
    atomic_file::publish(path, mode, data, b".patch.XXXXXX")
}

fn prompt(message: &[u8]) -> Option<Vec<u8>> {
    let fd = open(b"/dev/tty", O_RDONLY | O_NOCTTY | O_CLOEXEC).ok()?;
    let result = (|| {
        write_all(1, message).ok()?;
        let mut buffer = [0; PATH_MAX];
        let count = read(fd, &mut buffer).ok()?;
        let answer = buffer[..count].trim_ascii();
        if answer.is_empty() { None } else { copy(answer).ok() }
    })();
    let _ = close(fd);
    result
}
