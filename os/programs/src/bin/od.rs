#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
mod lines;
#[path = "common/display.rs"]
#[allow(dead_code)]
mod display;

use alloc::vec::Vec;
use dcpu32_programs::{
    io::{diagnostic, input},
    od::{Address, BLOCK, CHARACTER_LOOKAHEAD, CharacterRow, Format, count, old_offset},
    startup::Startup,
};
use dcpu32_user::{
    EINTR, EOVERFLOW, SEEK_CUR,
    ffi::{LC_NUMERIC, __dcpu_mb_cur_max, iswprint, locale_name_from_environment, named_numeric_symbols, wcwidth},
    fstat, lseek, read, stat::{S_IFMT, S_IFREG},
};
use lines::BufferedOutput;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut formats = Vec::new();
    let mut address = Address::Octal;
    let (mut skip, mut remaining) = (0, u64::MAX);
    let mut verbose = false;
    let mut legacy = true;
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            legacy = false;
            break;
        }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            let types: &[u8] = match flag {
                b'b' => b"o1",
                b'c' => b"c",
                b'd' => b"u2",
                b'o' => b"o2",
                b's' => b"d2",
                b'x' => b"x2",
                b'v' => {
                    verbose = true;
                    legacy = false;
                    continue;
                }
                b'A' | b'j' | b'N' | b't' => {
                    legacy = false;
                    let value = if rest.is_empty() { args.next().unwrap_or(b"") } else { rest };
                    flags = b"";
                    match flag {
                        b'A' => {
                            address = match value {
                                b"o" => Address::Octal,
                                b"d" => Address::Decimal,
                                b"x" => Address::Hex,
                                b"n" => Address::None,
                                _ => return usage(),
                            };
                            continue;
                        }
                        b'j' | b'N' => {
                            let Some(value) = count(value, flag == b'j') else { return usage() };
                            if flag == b'j' {
                                skip = value;
                            } else {
                                remaining = value;
                            }
                            continue;
                        }
                        _ => value,
                    }
                }
                _ => return usage(),
            };
            let mut types = types;
            if types.is_empty() {
                return usage();
            }
            while !types.is_empty() {
                let Some(format) = Format::parse(&mut types) else { return usage() };
                if formats.try_reserve(1).is_err() {
                    return exhausted();
                }
                formats.push(format);
            }
        }
    }

    let mut paths = Vec::new();
    for path in args {
        if paths.try_reserve(1).is_err() {
            return exhausted();
        }
        paths.push(path);
    }
    if legacy && paths.len() <= 2 {
        if let Some(last) = paths.last().filter(|last| {
            last.starts_with(b"+") || (paths.len() == 2 && last.first().is_some_and(u8::is_ascii_digit))
        }) {
            let Some(offset) = old_offset(last) else { return usage() };
            skip = offset;
            paths.pop();
        }
    }

    let decode = formats.iter().any(|format| format.is_character()).then(|| {
        let decode = display::decode_from_environment(|value, bytes| {
            (iswprint(value) != 0).then(|| (bytes, usize::try_from(wcwidth(value as i32)).unwrap_or(1)))
        }, None);
        move |data: &[u8]| decode(data).flatten()
    });
    let lookahead = if decode.is_some() && __dcpu_mb_cur_max() > 1 { CHARACTER_LOOKAHEAD } else { 0 };
    let radix = if formats.iter().any(|format| format.is_float()) {
        locale_name_from_environment(LC_NUMERIC, |name| start.environment_value(name))
            .and_then(|name| named_numeric_symbols(name).ok()).map_or(b".".as_slice(), |(radix, _)| radix)
    } else {
        b"."
    };
    let formats = if formats.is_empty() { &[Format::DEFAULT] } else { formats.as_slice() };
    let mut dump = Dump::new(address, formats, verbose, skip, decode, lookahead, radix);
    let default = paths.is_empty();
    for path in paths.into_iter().chain(default.then_some(b"-".as_slice())) {
        if input(path, |fd| dump.read(fd, &mut skip, &mut remaining)).is_err() {
            diagnostic(b"od", path, b"cannot process input or write output");
            return 1;
        }
        if skip == 0 && remaining == 0 {
            break;
        }
    }
    if skip != 0 {
        diagnostic(b"od", b"", b"cannot skip past end of combined input");
        return 1;
    }
    if dump.finish().is_err() {
        diagnostic(b"od", b"", b"cannot write output");
        return 1;
    }
    0
}

struct Dump<'a, D> {
    address: Address,
    formats: &'a [Format],
    verbose: bool,
    offset: u64,
    previous: [u8; BLOCK],
    previous_len: usize,
    repeated: bool,
    block: [u8; BLOCK + CHARACTER_LOOKAHEAD],
    lookahead: usize,
    radix: &'static [u8],
    decode: Option<D>,
    continued: usize,
    previous_characters: Option<CharacterRow>,
    used: usize,
    output: BufferedOutput,
}

impl<'a, D: Fn(&[u8]) -> Option<(usize, usize)>> Dump<'a, D> {
    fn new(
        address: Address, formats: &'a [Format], verbose: bool, offset: u64,
        decode: Option<D>, lookahead: usize, radix: &'static [u8],
    ) -> Self {
        Self {
            address, formats, verbose, offset,
            previous: [0; BLOCK], previous_len: 0, repeated: false,
            block: [0; BLOCK + CHARACTER_LOOKAHEAD], lookahead, radix, decode, continued: 0,
            previous_characters: None, used: 0, output: BufferedOutput::new(1),
        }
    }

    fn read(&mut self, fd: i32, skip: &mut u64, remaining: &mut u64) -> Result<(), u32> {
        let mut buffer = [0; 4096];
        if *skip != 0 {
            *skip -= seek_skip(fd, *skip);
        }
        while *skip != 0 {
            let length = (*skip).min(buffer.len() as u64) as usize;
            let read = read_retry(fd, &mut buffer[..length])?;
            if read == 0 {
                return Ok(());
            }
            *skip -= read as u64;
        }
        while *remaining != 0 {
            let length = (*remaining).min(buffer.len() as u64) as usize;
            let read = read_retry(fd, &mut buffer[..length])?;
            if read == 0 {
                break;
            }
            *remaining -= read as u64;
            let mut bytes = &buffer[..read];
            while !bytes.is_empty() {
                let capacity = BLOCK + self.lookahead;
                let count = bytes.len().min(capacity - self.used);
                self.block[self.used..self.used + count].copy_from_slice(&bytes[..count]);
                self.used += count;
                bytes = &bytes[count..];
                if self.used == capacity {
                    self.row()?;
                }
            }
        }
        Ok(())
    }

    fn row(&mut self) -> Result<(), u32> {
        let length = self.used.min(BLOCK);
        let data = &self.block[..length];
        let characters = self.decode.as_ref().map(|decode| {
            CharacterRow::render(&self.block[..self.used], length, &mut self.continued, decode)
        });
        let next = self.offset.checked_add(length as u64).ok_or(EOVERFLOW)?;
        let rendered = characters.as_ref().map(CharacterRow::as_bytes);
        let same = !self.verbose && self.previous_len != 0
            && self.formats.iter().all(|format| {
                if format.is_character() {
                    rendered == self.previous_characters.as_ref().map(CharacterRow::as_bytes)
                } else {
                    format.equivalent(data, &self.previous[..self.previous_len])
                }
            });
        if same {
            if !self.repeated {
                self.output.append(b"*\n")?;
            }
        } else {
            let mut digits = [0; 24];
            let address = self.address.format(self.offset, &mut digits);
            let spaces = [b' '; 24];
            for (index, format) in self.formats.iter().enumerate() {
                self.output.append(if index == 0 { address } else { &spaces[..address.len()] })?;
                if format.is_character() {
                    self.output.append(rendered.unwrap_or_default())?;
                } else {
                    format.write(data, self.radix, |bytes| self.output.append(bytes))?;
                }
                self.output.append(b"\n")?;
            }
            self.previous[..data.len()].copy_from_slice(data);
            self.previous_len = data.len();
            self.previous_characters = characters;
        }
        self.repeated = same;
        self.offset = next;
        self.block.copy_within(length..self.used, 0);
        self.used -= length;
        Ok(())
    }

    fn finish(mut self) -> Result<(), u32> {
        while self.used != 0 {
            self.row()?;
        }
        let mut digits = [0; 24];
        let address = self.address.format(self.offset, &mut digits);
        if !address.is_empty() {
            self.output.append(address)?;
            self.output.append(b"\n")?;
        }
        self.output.flush()
    }
}

fn read_retry(fd: i32, buffer: &mut [u8]) -> Result<usize, u32> {
    loop {
        match read(fd, buffer) {
            Err(EINTR) => continue,
            result => return result,
        }
    }
}

fn seek_skip(fd: i32, skip: u64) -> u64 {
    let Ok(stat) = fstat(fd) else { return 0 };
    if stat.st_mode & S_IFMT != S_IFREG {
        return 0;
    }
    let Ok(position) = lseek(fd, 0, SEEK_CUR) else { return 0 };
    let available = stat.st_size.saturating_sub(position).max(0) as u64;
    let advance = skip.min(available);
    if advance != 0 && lseek(fd, advance as i64, SEEK_CUR).is_ok() { advance } else { 0 }
}

fn exhausted() -> i32 {
    diagnostic(b"od", b"", b"cannot store arguments");
    1
}

fn usage() -> i32 {
    diagnostic(b"od", b"", b"usage: od [-v] [-A base] [-j skip] [-N count] [-t types] [file ...]");
    1
}
