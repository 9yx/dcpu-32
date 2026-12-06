#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, write_all},
    startup::Startup,
};
use dcpu32_user::utsname::{uname, Utsname};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    const OPTIONS: &[u8] = b"snrvm";
    let mut args = start.operands().peekable();
    let mut selected = 0u8;
    while let Some(argument) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if argument == b"--" {
            break;
        }
        for &option in &argument[1..] {
            if option == b'a' {
                selected = (1 << OPTIONS.len()) - 1;
            } else if let Some(index) = OPTIONS.iter().position(|&flag| flag == option) {
                selected |= 1 << index;
            } else {
                return usage();
            }
        }
    }
    if args.next().is_some() {
        return usage();
    }
    if selected == 0 {
        selected = 1;
    }
    let Ok(identity) = uname() else {
        diagnostic(b"uname", b"", b"cannot read system identity");
        return 1;
    };
    let fields = [
        identity.sysname(),
        identity.nodename(),
        identity.release(),
        identity.version(),
        identity.machine(),
    ];
    let mut output = [0; Utsname::BYTES];
    let mut length = 0;
    let mut needs_separator = false;
    for (index, field) in fields.into_iter().enumerate() {
        if selected & (1 << index) == 0 {
            continue;
        }
        if needs_separator {
            output[length] = b' ';
            length += 1;
        }
        needs_separator = true;
        output[length..length + field.len()].copy_from_slice(field);
        length += field.len();
    }
    output[length] = b'\n';
    if write_all(1, &output[..=length]).is_err() {
        diagnostic(b"uname", b"", b"cannot write system identity");
        return 1;
    }
    0
}

fn usage() -> i32 {
    diagnostic(b"uname", b"", b"usage: uname [-amnrsv]");
    2
}
