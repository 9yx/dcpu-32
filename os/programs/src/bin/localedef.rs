#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/atomic_file.rs"]
mod atomic_file;
#[path = "localedef/source.rs"]
mod source;

use alloc::vec::Vec;
use core::{ffi::CStr, mem::MaybeUninit};
use dcpu32_programs::{io::{diagnostic, input}, startup::Startup};
use dcpu32_user::{
    EEXIST, EINTR, ENOMEM, ENOTDIR, PATH_MAX,
    encoding::conversion::Converter,
    locale_data::{DIRECTORY, MESSAGE_CATEGORY, MESSAGE_RECORD_MAX, Messages, valid_name},
    mkdir, read, stat, stat::{S_IFDIR, S_IFMT},
    regex::{Regex, Syntax},
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"localedef";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut input_path = None;
    let mut charmap = None;
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && *argument != b"-") {
        if option == b"--" {
            break;
        }
        let (&kind, attached) = match option[1..].split_first() {
            Some(parts) => parts,
            None => return usage(),
        };
        let value = if attached.is_empty() { args.next() } else { Some(attached) };
        let slot = match kind {
            b'i' => &mut input_path,
            b'f' => &mut charmap,
            _ => return usage(),
        };
        if value.is_none() || slot.is_some() {
            return usage();
        }
        *slot = value;
    }
    let Some(destination) = args.next() else { return usage() };
    if args.next().is_some() || destination.is_empty() {
        return usage();
    }

    let charmap = charmap.unwrap_or(b"UTF-8");
    let Some(converter) = Converter::new(charmap, b"UTF-8").filter(|converter| {
        !charmap.contains(&b'/') && converter.convert(b"A", &mut [MaybeUninit::uninit(); 4]).output == b"A"
    }) else {
        diagnostic(NAME, charmap, b"unsupported charmap");
        return 2;
    };
    let input_path = input_path.unwrap_or(b"-");
    let Ok(data) = input(input_path, read_source) else {
        diagnostic(NAME, input_path, b"cannot read locale source");
        return 2;
    };
    let [yes, no] = match source::parse(&data) {
        Ok(patterns) => patterns,
        Err(message) => {
            diagnostic(NAME, input_path, message);
            return 2;
        }
    };
    let mut yes_bytes = [MaybeUninit::uninit(); MESSAGE_RECORD_MAX];
    let mut no_bytes = [MaybeUninit::uninit(); MESSAGE_RECORD_MAX];
    let (Some(yes), Some(no)) = (pattern(&yes, converter, &mut yes_bytes), pattern(&no, converter, &mut no_bytes)) else {
        diagnostic(NAME, input_path, b"invalid or unrepresentable response expression");
        return 2;
    };
    let mut record = [0; MESSAGE_RECORD_MAX];
    let Some(record) = (Messages { yes, no }).write_record(&mut record) else {
        diagnostic(NAME, input_path, b"message category exceeds the record size");
        return 2;
    };
    if install(destination, record).is_err() {
        diagnostic(NAME, destination, b"cannot install locale category");
        return 2;
    }
    0
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: localedef [-f charmap] [-i source] name");
    2
}

fn read_source(fd: i32) -> Result<Vec<u8>, u32> {
    let mut source = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        match read(fd, &mut buffer) {
            Ok(0) => return Ok(source),
            Ok(count) => {
                if source.len() + count > 32768 {
                    return Err(dcpu32_user::EFBIG);
                }
                source.try_reserve(count).map_err(|_| ENOMEM)?;
                source.extend_from_slice(&buffer[..count]);
            }
            Err(EINTR) => (),
            Err(error) => return Err(error),
        }
    }
}

fn pattern<'a>(utf8: &[u8], converter: Converter, output: &'a mut [MaybeUninit<u8>]) -> Option<&'a CStr> {
    Regex::compile(utf8, Syntax::Extended { minimal: false }).ok()?;
    let used = {
        let limit = output.len().checked_sub(1)?;
        let result = converter.convert(utf8, &mut output[..limit]);
        if result.error.is_some() || result.nonidentical != 0 {
            return None;
        }
        result.output.len()
    };
    output[used].write(0);
    // The converter initialized the prefix and we added the terminator.
    let bytes = unsafe { core::slice::from_raw_parts(output.as_ptr().cast(), used + 1) };
    CStr::from_bytes_with_nul(bytes).ok()
}

fn install(destination: &[u8], record: &[u8]) -> Result<(), u32> {
    let mut path = Vec::new();
    if !destination.contains(&b'/') {
        if !valid_name(destination) || matches!(destination, b"C" | b"POSIX") {
            return Err(dcpu32_user::EINVAL);
        }
        path.extend_from_slice(DIRECTORY);
        path.push(b'/');
    }
    if path.len() + destination.len() + MESSAGE_CATEGORY.len() + 1 >= PATH_MAX {
        return Err(dcpu32_user::ENAMETOOLONG);
    }
    path.extend_from_slice(destination);
    match mkdir(&path, 0o777) {
        Ok(()) => (),
        Err(EEXIST) if stat(&path)?.st_mode & S_IFMT == S_IFDIR => (),
        Err(EEXIST) => return Err(ENOTDIR),
        Err(error) => return Err(error),
    }
    if !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(MESSAGE_CATEGORY);
    let mode = stat(&path).ok().map(|file| file.st_mode & 0o777);
    atomic_file::publish(&path, mode, record, b".localedef.XXXXXX")
}
