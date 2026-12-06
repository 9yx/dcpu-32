#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
mod lines;

use core::num::NonZeroUsize;
use dcpu32_programs::{fold::{Character, Fold}, io::{diagnostic, input}, startup::Startup};
use dcpu32_user::{
    ffi::{__dcpu_mb_cur_max, btowc, iswblank, mbrtowc, select_environment_ctype, wcwidth, MbState},
    read,
};
use lines::{BufferedOutput, LineReader};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut options = Fold { width: NonZeroUsize::new(80).unwrap(), bytes: false, spaces: false };
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'b' => options.bytes = true,
                b's' => options.spaces = true,
                b'w' => {
                    let value = if rest.is_empty() { args.next().unwrap_or(b"") } else { rest };
                    let Some(width) = parse_width(value) else { return usage() };
                    options.width = width;
                    break;
                }
                _ => return usage(),
            }
        }
    }

    let _ = unsafe { select_environment_ctype() };
    let multibyte = __dcpu_mb_cur_max() > 1;
    let single_byte = core::array::from_fn::<_, 256, _>(|byte| {
        character(btowc(byte as i32), 1, options)
    });
    let decode = |input: &[u8]| {
        let byte = input[0];
        if !multibyte || byte.is_ascii() {
            return Some(single_byte[usize::from(byte)]);
        }
        let mut value = 0;
        let mut state = MbState::default();
        let width = unsafe { mbrtowc(&mut value, input.as_ptr().cast(), input.len(), &mut state) };
        match width {
            n if n == usize::MAX - 1 => None,
            usize::MAX => Some(Character::UNDECODED),
            width => Some(character(value as u32, width, options)),
        }
    };

    let default = args.peek().is_none();
    let mut output = BufferedOutput::new(1);
    let mut output_failed = false;
    let mut failed = false;
    for path in args.chain(default.then_some(b"-".as_slice())) {
        let result = input(path, |fd| {
            if !options.spaces {
                let mut position = None;
                const BLOCK: usize = 4096;
                let mut block = [0; BLOCK + 3];
                let mut pending = 0;
                loop {
                    let count = read(fd, &mut block[pending..pending + BLOCK])?;
                    let end = pending + count;
                    let consumed = options.hard_wrap(&block[..end], &mut position, count == 0, &decode, |part| {
                        emit(&mut output, &mut output_failed, part)
                    })?;
                    if count == 0 {
                        return Ok(());
                    }
                    block.copy_within(consumed..end, 0);
                    pending = end - consumed;
                }
            }
            let mut reader = LineReader::new();
            while let Some((mut line, terminated)) = reader.next_record(fd)? {
                while !line.is_empty() {
                    let split = options.break_at(line, &decode);
                    let (segment, remainder) = line.split_at(split);
                    emit(&mut output, &mut output_failed, segment)?;
                    if !remainder.is_empty() {
                        emit(&mut output, &mut output_failed, b"\n")?;
                    }
                    line = remainder;
                }
                if terminated {
                    emit(&mut output, &mut output_failed, b"\n")?;
                }
            }
            Ok(())
        });
        if output_failed {
            return 1;
        }
        if result.is_err() {
            diagnostic(b"fold", path, b"cannot process input");
            failed = true;
        }
    }
    if output.flush().is_err() {
        diagnostic(b"fold", b"", b"cannot write output");
        return 1;
    }
    i32::from(failed)
}

fn character(value: u32, bytes: usize, options: Fold) -> Character {
    Character {
        bytes,
        columns: if options.bytes { 0 } else { usize::try_from(wcwidth(value as i32)).unwrap_or(1) },
        blank: options.spaces && iswblank(value) != 0,
    }
}

fn emit(output: &mut BufferedOutput, failed: &mut bool, bytes: &[u8]) -> Result<(), u32> {
    output.append(bytes).inspect_err(|_| {
        *failed = true;
        diagnostic(b"fold", b"", b"cannot write output");
    })
}

fn parse_width(bytes: &[u8]) -> Option<NonZeroUsize> {
    let width = bytes.iter().try_fold(0usize, |width, &digit| {
        if !digit.is_ascii_digit() {
            return None;
        }
        width.checked_mul(10)?.checked_add(usize::from(digit - b'0'))
    })?;
    NonZeroUsize::new(width)
}

fn usage() -> i32 {
    diagnostic(b"fold", b"", b"usage: fold [-bs] [-w width] [file ...]");
    1
}
