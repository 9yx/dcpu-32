#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, write_all},
    startup::Startup,
};
use dcpu32_user::{config::LOGIN_NAME_MAX, login::getlogin};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    match args.next() {
        None => (),
        Some(b"--") if args.next().is_none() => (),
        _ => {
            diagnostic(b"logname", b"", b"usage: logname");
            return 2;
        }
    }

    let mut output = [0; LOGIN_NAME_MAX];
    let Ok(name) = getlogin(&mut output) else {
        diagnostic(b"logname", b"", b"cannot determine login name");
        return 1;
    };
    let length = name.len();
    output[length] = b'\n';
    if write_all(1, &output[..=length]).is_err() {
        diagnostic(b"logname", b"", b"cannot write standard output");
        return 1;
    }
    0
}
