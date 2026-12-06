#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, write_all},
    printf::{format_with_character_value, Error},
    startup::Startup,
};
use dcpu32_user::ffi::{__dcpu_mb_cur_max, btowc, mbrtowc, select_environment_ctype, MbState, WEOF};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let format_string = match args.next() {
        Some(b"--") => args.next(),
        format => format,
    };
    let Some(format_string) = format_string else {
        diagnostic(b"printf", b"", b"usage: printf format [argument ...]");
        return 2;
    };
    let _ = unsafe { select_environment_ctype() };
    // exec supplies at most 128 argv entries, including the program and format.
    let mut arguments: [&[u8]; 128] = [&[]; 128];
    let mut count = 0;
    for argument in args {
        let Some(slot) = arguments.get_mut(count) else {
            diagnostic(b"printf", b"", b"too many arguments");
            return 2;
        };
        *slot = argument;
        count += 1;
    }
    let mut buffer = [0; 512];
    let mut used = 0;
    let formatted = format_with_character_value(format_string, &arguments[..count], character_value, &mut |mut bytes| {
        while !bytes.is_empty() {
            let length = (buffer.len() - used).min(bytes.len());
            buffer[used..used + length].copy_from_slice(&bytes[..length]);
            used += length;
            bytes = &bytes[length..];
            if used == buffer.len() {
                write_all(1, &buffer).map_err(|_| Error::Output)?;
                used = 0;
            }
        }
        Ok(())
    }, &mut |argument| diagnostic(b"printf", argument, b"invalid number"));
    if formatted == Err(Error::Output) || write_all(1, &buffer[..used]).is_err() {
        diagnostic(b"printf", b"", b"cannot write output");
        return 1;
    }
    match formatted {
        Ok(valid) => i32::from(!valid),
        Err(Error::Format) => {
            diagnostic(b"printf", b"", b"invalid format");
            1
        }
        Err(Error::Output) => 1,
    }
}

fn character_value(input: &[u8]) -> Option<u32> {
    let byte = *input.first()?;
    if __dcpu_mb_cur_max() == 1 {
        return (btowc(i32::from(byte)) != WEOF).then_some(u32::from(byte));
    }
    let mut value = 0;
    let mut state = MbState::default();
    let count = unsafe { mbrtowc(&mut value, input.as_ptr().cast(), input.len(), &mut state) };
    (count <= input.len()).then_some(value as u32)
}
