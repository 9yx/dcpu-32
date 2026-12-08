#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/charmap.rs"]
mod charmap_syntax;
#[path = "iconv/charmaps.rs"]
mod charmaps;

use core::{ffi::CStr, mem::MaybeUninit};
use dcpu32_programs::{
    io::{diagnostic, input, write_all},
    startup::Startup,
};
use dcpu32_user::{
    encoding::conversion::{supported_names, Converter, REPLACEMENT_MAX},
    ffi::{locale_name_from_environment, nl_langinfo, setlocale, CODESET, LC_CTYPE},
    read, E2BIG, EINTR, EINVAL, PIPE_BUF,
};

const NAME: &[u8] = b"iconv";

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let (mut from, mut to) = (None, None);
    let (mut omit, mut quiet, mut list) = (false, false, false);

    while let Some(option) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if option == b"--" {
            break;
        }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'c' => omit = true,
                b's' => quiet = true,
                b'l' => list = true,
                b'f' | b't' => {
                    let value = if rest.is_empty() { args.next() } else { Some(rest) };
                    let slot = if flag == b'f' { &mut from } else { &mut to };
                    if value.is_none() || slot.is_some() {
                        return usage();
                    }
                    *slot = value;
                    break;
                }
                _ => return usage(),
            }
        }
    }

    if list {
        if omit || quiet || from.is_some() || to.is_some() || args.next().is_some() {
            return usage();
        }
        for name in supported_names() {
            if write_all(1, name).and_then(|()| write_all(1, b"\n")).is_err() {
                return output_error();
            }
        }
        return 0;
    }
    if from.is_none() && to.is_none() {
        return usage();
    }

    let from_map = from.filter(|name| name.contains(&b'/'));
    let to_map = to.filter(|name| name.contains(&b'/'));
    if let (Some(from), Some(to)) = (from_map, to_map) {
        let load = |path| charmaps::load(path).inspect_err(|message| diagnostic(NAME, path, message));
        let (Ok(from), Ok(to)) = (load(from), load(to)) else { return 1 };
        let conversion = charmaps::Conversion::new(&from, &to, omit);
        return convert_files(args, quiet, |fd, emit| conversion.stream(fd, emit));
    }
    if from_map.is_some() || to_map.is_some() {
        diagnostic(NAME, b"", b"conversion requires two charmap files");
        return 1;
    }

    let (from, to) = match (from, to) {
        (Some(from), Some(to)) => (from, to),
        (from, to) => {
            let name = locale_name_from_environment(LC_CTYPE, |name| start.environment_value(name))
                .expect("LC_CTYPE is a locale category");
            if unsafe { setlocale(LC_CTYPE, name.as_ptr()) }.is_null() {
                diagnostic(NAME, name.to_bytes(), b"unsupported locale");
                return 1;
            }
            let codeset = unsafe { CStr::from_ptr(nl_langinfo(CODESET)) }.to_bytes();
            (from.unwrap_or(codeset), to.unwrap_or(codeset))
        }
    };
    let Some(converter) = Converter::new(to, from) else {
        diagnostic(NAME, b"", b"unsupported conversion");
        return 1;
    };
    let converter = converter.recover_invalid(omit);
    convert_files(args, quiet, |fd, emit| convert_stream(fd, converter, emit))
}

fn convert_files<'a>(
    mut args: impl Iterator<Item = &'a [u8]>,
    quiet: bool,
    mut convert: impl FnMut(i32, &mut dyn FnMut(&[u8]) -> Result<(), u32>) -> Result<bool, u32>,
) -> i32 {
    let mut status = 0;
    let first = args.next().unwrap_or(b"-");
    for file in core::iter::once(first).chain(args) {
        let mut failed_output = false;
        let result = input(file, |fd| {
            convert(fd, &mut |bytes| {
                write_all(1, bytes).inspect_err(|_| failed_output = true)
            })
        });
        if failed_output {
            return output_error();
        }
        match result {
            Ok(false) => {}
            Ok(true) => {
                if !quiet {
                    diagnostic(NAME, file, b"invalid or unrepresentable characters");
                }
                status = 1;
            }
            Err(_) => {
                diagnostic(NAME, file, b"cannot read input");
                status = 1;
            }
        }
    }
    status
}

fn convert_stream(
    fd: i32,
    converter: Converter,
    mut emit: impl FnMut(&[u8]) -> Result<(), u32>,
) -> Result<bool, u32> {
    let mut input = [0; PIPE_BUF];
    let mut output = [MaybeUninit::<u8>::uninit(); PIPE_BUF];
    let mut stream = converter.stream();
    let mut pending = 0;
    let mut altered = false;
    loop {
        let count = match read(fd, &mut input[pending..]) {
            Err(EINTR) => continue,
            result => result?,
        };
        if count == 0 {
            if pending != 0 {
                let mut replacement = [0; REPLACEMENT_MAX];
                emit(stream.incomplete_replacement(&mut replacement))?;
            }
            return Ok(altered || pending != 0);
        }

        let end = pending + count;
        let mut start = 0;
        loop {
            let progress = stream.convert(&input[start..end], &mut output);
            emit(progress.output)?;
            altered |= progress.nonidentical != 0;
            start += progress.consumed;
            match progress.error {
                Some(E2BIG) => continue,
                Some(EINVAL) => {
                    input.copy_within(start..end, 0);
                    pending = end - start;
                }
                Some(errno) => return Err(errno),
                None => pending = 0,
            }
            break;
        }
    }
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: iconv [-cs] [-f fromcode] [-t tocode] [file ...] | iconv -l");
    2
}

fn output_error() -> i32 {
    diagnostic(NAME, b"", b"cannot write stdout");
    1
}
