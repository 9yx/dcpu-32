#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/c_escape.rs"]
mod c_escape;
#[path = "common/display.rs"]
#[allow(dead_code)]
mod display;
#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;
#[path = "file/magic.rs"]
mod magic;

use alloc::vec::Vec;
use dcpu32_programs::{io::{diagnostic, number}, startup::Startup};
use dcpu32_user::{
    EINTR, EINVAL, ENOENT, ENOTDIR, O_NONBLOCK, O_RDONLY, PATH_MAX,
    close, fstat, lstat, open, pread, readlink, stat,
    ffi::{ctype_codeset, iswprint, select_environment_ctype},
    stat::{S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK},
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"file";
const CANNOT_OPEN: &[u8] = b"cannot open";

enum Stage {
    Defaults,
    Custom(Vec<magic::Rule>),
}

#[derive(Default)]
struct Options {
    no_follow: bool,
    metadata_only: bool,
    context_defaults: bool,
    stages: Vec<Stage>,
}

#[derive(Clone, Copy)]
enum Input<'a> {
    Defaults,
    Magic(&'a [u8]),
}

enum Type {
    Static(&'static [u8]),
    EncodedText(&'static [u8]),
    Custom(Vec<u8>),
    Link(Vec<u8>),
}

enum ProbeError {
    Io,
    RuleFormat,
}

impl From<u32> for ProbeError {
    fn from(_: u32) -> Self {
        Self::Io
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let Some((mut options, inputs, paths)) = parse(start) else {
        diagnostic(NAME, b"", b"usage: file [-dh] [-M magicfile] [-m magicfile] file ...");
        diagnostic(NAME, b"", b"       file -i [-h] file ...");
        return 2;
    };
    for input in inputs {
        match input {
            Input::Defaults => options.stages.push(Stage::Defaults),
            Input::Magic(path) => {
                let Ok(mut rules) = load_magic(path) else { return 1; };
                if let Some(Stage::Custom(previous)) = options.stages.last_mut() {
                    previous.append(&mut rules);
                } else {
                    options.stages.push(Stage::Custom(rules));
                }
            }
        }
    }
    if options.context_defaults && !options.metadata_only {
        let _ = unsafe { select_environment_ctype() };
    }

    let mut output = lines::BufferedOutput::new(1);
    let mut failed = false;
    for path in paths {
        let kind = match classify(path, &options) {
            Ok(kind) => kind,
            Err(ProbeError::RuleFormat) => {
                diagnostic(NAME, path, b"cannot format magic rule message");
                failed = true;
                Type::Static(b"data")
            }
            Err(ProbeError::Io) => Type::Static(CANNOT_OPEN),
        };
        let result = output.append(path).and_then(|()| output.append(b": ")).and_then(|()| {
            match &kind {
                Type::Static(kind) => output.append(kind),
                Type::EncodedText(encoding) => output.append(encoding).and_then(|()| output.append(b" text")),
                Type::Custom(kind) => output.append(kind),
                Type::Link(target) => output.append(b"symbolic link to ").and_then(|()| output.append(target)),
            }
        }).and_then(|()| output.append(b"\n"));
        if result.is_err() { return output_error(); }
    }
    if output.flush().is_err() { return output_error(); }
    i32::from(failed)
}

fn output_error() -> i32 {
    diagnostic(NAME, b"", b"cannot write stdout");
    1
}

fn parse<'a>(start: &Startup<'a>) -> Option<(Options, Vec<Input<'a>>, Vec<&'a [u8]>)> {
    let mut options = Options::default();
    let mut args = start.operands().peekable();
    let mut inputs = Vec::new();
    let mut explicit_defaults = false;
    let mut replace_defaults = false;
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" { break; }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'i' => options.metadata_only = true,
                b'h' => options.no_follow = true,
                b'd' => {
                    explicit_defaults = true;
                    inputs.push(Input::Defaults);
                }
                b'm' | b'M' => {
                    let path = if rest.is_empty() { args.next()? } else { rest };
                    if path.is_empty() { return None; }
                    replace_defaults |= flag == b'M';
                    inputs.push(Input::Magic(path));
                    break;
                }
                _ => return None,
            }
        }
    }
    let paths = args.collect::<Vec<_>>();
    if paths.is_empty() || (options.metadata_only && !inputs.is_empty()) {
        return None;
    }
    if !explicit_defaults && !replace_defaults {
        inputs.push(Input::Defaults);
    }
    options.context_defaults = explicit_defaults || !replace_defaults;
    Some((options, inputs, paths))
}

fn load_magic(path: &[u8]) -> Result<Vec<magic::Rule>, u32> {
    let fd = open(path, O_RDONLY).inspect_err(|_| diagnostic(NAME, path, b"cannot open magic file"))?;
    let result = (|| {
        let mut rules = Vec::new();
        let mut reader = lines::LineReader::new();
        let mut index = 0u64;
        while let Some(line) = reader.next(fd).inspect_err(|_| diagnostic(NAME, path, b"cannot read magic file"))? {
            index += 1;
            match magic::Rule::parse(line.trim_ascii_end()) {
                Ok(Some(rule)) => rules.push(rule),
                Ok(None) => {}
                Err(message) => {
                    let mut line = b"line ".to_vec();
                    line.extend_from_slice(number(index, &mut [0; 20]));
                    line.extend_from_slice(b": ");
                    line.extend_from_slice(message);
                    diagnostic(NAME, path, &line);
                    return Err(EINVAL);
                }
            }
        }
        Ok(rules)
    })();
    let closed = close(fd).inspect_err(|_| diagnostic(NAME, path, b"cannot close magic file"));
    result.and_then(|rules| closed.map(|()| rules))
}

fn classify(path: &[u8], options: &Options) -> Result<Type, ProbeError> {
    let metadata = lstat(path)?;
    let kind = if metadata.st_mode & S_IFMT == S_IFLNK {
        let target = if options.no_follow { Err(ENOENT) } else { stat(path) };
        match target {
            Ok(info) => info.st_mode & S_IFMT,
            Err(ENOENT | ENOTDIR) => {
                let mut target = [0; PATH_MAX - 1];
                let length = readlink(path, &mut target)?;
                return Ok(Type::Link(target[..length].to_vec()));
            }
            Err(error) => return Err(error.into()),
        }
    } else {
        metadata.st_mode & S_IFMT
    };
    if kind != S_IFREG || options.metadata_only {
        return Ok(Type::Static(mode_type(kind)));
    }
    // A replacement FIFO between lstat and open must not block classification.
    let fd = open(path, O_RDONLY | O_NONBLOCK)?;
    let result = classify_open(fd, options);
    let closed = close(fd);
    result.and_then(|kind| closed.map(|()| kind).map_err(Into::into))
}

fn mode_type(kind: u32) -> &'static [u8] {
    match kind {
        S_IFREG => b"regular file",
        S_IFDIR => b"directory",
        S_IFIFO => b"fifo",
        S_IFSOCK => b"socket",
        S_IFBLK => b"block special",
        S_IFCHR => b"character special",
        _ => b"unknown file type",
    }
}

fn classify_open(fd: i32, options: &Options) -> Result<Type, ProbeError> {
    let metadata = fstat(fd)?;
    let kind = metadata.st_mode & S_IFMT;
    if kind != S_IFREG {
        return Ok(Type::Static(mode_type(kind)));
    }
    if metadata.st_size == 0 {
        return Ok(Type::Static(b"empty"));
    }
    let mut sample = [0; 4096];
    let mut length = None;
    for stage in &options.stages {
        match stage {
            Stage::Defaults => {
                let count = fill_sample(fd, &mut sample, &mut length)?;
                if let Some(kind) = position_type(&sample[..count]) {
                    return Ok(Type::Static(kind));
                }
            }
            Stage::Custom(rules) => {
                let result = magic::classify(rules, &mut |offset, bytes| {
                    if offset >= metadata.st_size { return Ok(0); }
                    let remaining = (metadata.st_size - offset) as u64;
                    let count = (bytes.len() as u64).min(remaining) as usize;
                    read_at(fd, offset, &mut bytes[..count])
                }).map_err(|error| match error {
                    magic::Error::Read => ProbeError::Io,
                    magic::Error::Format => ProbeError::RuleFormat,
                })?;
                if let Some(kind) = result {
                    return Ok(Type::Custom(kind));
                }
            }
        }
    }
    if options.context_defaults {
        let count = fill_sample(fd, &mut sample, &mut length)?;
        let clipped = count == sample.len() && metadata.st_size > count as i64;
        return Ok(context_type(&sample[..count], clipped));
    }
    Ok(Type::Static(b"data"))
}

fn fill_sample(fd: i32, sample: &mut [u8], length: &mut Option<usize>) -> Result<usize, u32> {
    if let Some(length) = *length {
        return Ok(length);
    }
    let count = read_at(fd, 0, sample)?;
    *length = Some(count);
    Ok(count)
}

fn read_at(fd: i32, offset: i64, data: &mut [u8]) -> Result<usize, u32> {
    let mut used = 0;
    while used < data.len() {
        let Some(position) = offset.checked_add(used as i64) else { break; };
        match pread(fd, &mut data[used..], position) {
            Ok(0) => break,
            Ok(count) => used += count,
            Err(EINTR) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(used)
}

fn position_type(sample: &[u8]) -> Option<&'static [u8]> {
    if sample.starts_with(b"\x7fELF") && matches!(sample.get(4), Some(1 | 2)) {
        return match (sample.get(5), sample.get(16..18)) {
            (Some(1), Some([2 | 3, 0])) | (Some(2), Some([0, 2 | 3])) => Some(b"ELF executable"),
            (Some(1), Some([1, 0])) | (Some(2), Some([0, 1])) => Some(b"ELF relocatable object"),
            _ => Some(b"ELF data"),
        };
    }
    if sample.starts_with(b"!<arch>\n") || sample.starts_with(b"!<thin>\n") {
        return Some(b"ar archive");
    }
    if sample.get(257..262) == Some(b"ustar") {
        return Some(b"tar archive");
    }
    if [b"070707", b"070701", b"070702"].iter().any(|magic| sample.starts_with(*magic))
        || sample.starts_with(b"\xc7\x71") || sample.starts_with(b"\x71\xc7")
    {
        return Some(b"cpio archive");
    }
    if sample.starts_with(b"\x1f\x8b") {
        return Some(b"gzip compressed data");
    }
    None
}

fn context_type(sample: &[u8], clipped: bool) -> Type {
    let mut remaining = sample;
    while !remaining.is_empty() {
        match display::wide_character(remaining) {
            Some((value, width)) if matches!(value, 9 | 10 | 12 | 13) || iswprint(value) != 0 => {
                remaining = &remaining[width..];
            }
            None if clipped => break,
            _ => return Type::Static(b"data"),
        }
    }
    for line in sample.split(|&byte| byte == b'\n').map(<[u8]>::trim_ascii) {
        if let Some(interpreter) = line.strip_prefix(b"#!") {
            if interpreter.split(|byte| matches!(byte, b'/' | b' ' | b'\t'))
                .any(|word| matches!(word, b"sh" | b"bash" | b"dash" | b"ksh" | b"zsh" | b"csh" | b"tcsh"))
            {
                return Type::Static(b"shell commands text");
            }
        }
        if line.starts_with(b"#include ") || line.starts_with(b"#include<")
            || line.starts_with(b"int main(") || line.starts_with(b"int main (")
        {
            return Type::Static(b"c program text");
        }
        let mut words = line.split(u8::is_ascii_whitespace).filter(|word| !word.is_empty());
        if words.next().is_some_and(|word| [b"program".as_slice(), b"subroutine", b"function"]
            .iter().any(|keyword| word.eq_ignore_ascii_case(keyword))) && words.next().is_some()
        {
            return Type::Static(b"fortran program text");
        }
    }
    if sample.is_ascii() { Type::Static(b"ASCII text") } else { Type::EncodedText(ctype_codeset().name()) }
}
