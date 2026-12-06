#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/collation.rs"]
mod collation;

use dcpu32_programs::{
    io::{diagnostic, write_all},
    startup::Startup,
    tr::{Options, Translator},
};
use dcpu32_user::{
    EINTR, ffi::{__dcpu_mb_cur_max, btowc, locale_byte_class, select_environment_ctype, tolower, toupper, WEOF}, read,
};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let _ = unsafe { select_environment_ctype() };
    let mut args = start.operands().peekable();
    let mut options = Options::default();
    let mut character_complement = false;
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        for &flag in &option[1..] {
            match flag {
                b'c' | b'C' => {
                    options.complement = true;
                    character_complement = flag == b'C';
                }
                b'd' => options.delete = true,
                b's' => options.squeeze = true,
                _ => return usage(),
            }
        }
    }

    let (Some(first), second, None) = (args.next(), args.next(), args.next()) else {
        return usage();
    };
    let mut alphabet = [0; 256];
    let complement_order = if character_complement && __dcpu_mb_cur_max() == 1 {
        let mut length = 0;
        for byte in 0..=u8::MAX {
            if btowc(i32::from(byte)) != WEOF {
                alphabet[length] = byte;
                length += 1;
            }
        }
        let alphabet = &mut alphabet[..length];
        if !options.delete && second.is_some() {
            let compare = collation::from_environment(start);
            alphabet.sort_unstable_by(|&left, &right| compare(&[left], &[right]).then(left.cmp(&right)));
        }
        Some(&*alphabet)
    } else {
        None
    };
    let case_map = |byte: u8, upper| {
        let value = i32::from(byte);
        (if upper { toupper(value) } else { tolower(value) }) as u8
    };
    let Ok(mut translator) = Translator::new_with_locale(options, first, second, locale_byte_class, case_map, complement_order) else {
        return usage();
    };
    let mut block = [0; 4096];
    loop {
        let length = match read(0, &mut block) {
            Ok(0) => return 0,
            Ok(length) => length,
            Err(EINTR) => continue,
            Err(_) => {
                diagnostic(b"tr", b"", b"cannot read input");
                return 1;
            }
        };
        let length = translator.apply(&mut block[..length]);
        if write_all(1, &block[..length]).is_err() {
            diagnostic(b"tr", b"", b"cannot write output");
            return 1;
        }
    }
}

fn usage() -> i32 {
    diagnostic(b"tr", b"", b"invalid character set or usage: tr [-cCds] string1 [string2]");
    1
}
