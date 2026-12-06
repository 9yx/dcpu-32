#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, write_all},
    startup::Startup,
    tr::{Options, Translator},
};
use dcpu32_user::{EINTR, read};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let _ = unsafe { dcpu32_user::ffi::select_environment_ctype() };
    let mut args = start.operands().peekable();
    let mut options = Options::default();
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        for &flag in &option[1..] {
            match flag {
                b'c' | b'C' => options.complement = true,
                b'd' => options.delete = true,
                b's' => options.squeeze = true,
                _ => return usage(),
            }
        }
    }

    let (Some(first), second, None) = (args.next(), args.next(), args.next()) else {
        return usage();
    };
    let Ok(mut translator) = Translator::new_with_classes(options, first, second, dcpu32_user::ffi::locale_byte_class) else {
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
