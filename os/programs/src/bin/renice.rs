#![no_std]
#![no_main]

use dcpu32_programs::{accounts, io::diagnostic, priority::parse_increment, startup::Startup};
use dcpu32_user::{
    resource::{adjust_priority, PRIO_PGRP, PRIO_PROCESS, PRIO_USER},
    EACCES, EPERM, ESRCH,
};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut which = PRIO_PROCESS;
    let mut increment = None;
    while let Some(&option) = args.peek() {
        match option {
            b"-p" => which = PRIO_PROCESS,
            b"-g" => which = PRIO_PGRP,
            b"-u" => which = PRIO_USER,
            b"--" => {
                args.next();
                break;
            }
            _ if option.starts_with(b"-n") => {
                args.next();
                let number = if option == b"-n" { args.next() } else { Some(&option[2..]) };
                increment = number.and_then(parse_increment);
                if increment.is_none() {
                    diagnostic(b"renice", number.unwrap_or(b""), b"invalid increment");
                    return 2;
                }
                continue;
            }
            _ if option.starts_with(b"-") => {
                diagnostic(b"renice", option, b"invalid option");
                return 2;
            }
            _ => break,
        }
        args.next();
    }
    let Some(increment) = increment.filter(|_| args.peek().is_some()) else {
        diagnostic(b"renice", b"", b"usage: renice [-g|-p|-u] -n increment ID...");
        return 2;
    };

    let mut status = 0;
    for operand in args {
        let named = if which == PRIO_USER { accounts::uid(operand) } else { None };
        let id = named.or_else(|| {
            if !operand.first()?.is_ascii_digit() {
                return None;
            }
            core::str::from_utf8(operand).ok()?.parse().ok()
        });
        let Some(id) = id else {
            diagnostic(b"renice", operand, b"invalid identifier");
            status = 1;
            continue;
        };
        if let Err(error) = adjust_priority(which, id, increment) {
            let message: &[u8] = match error {
                EACCES | EPERM => b"permission denied",
                ESRCH => b"no matching process",
                _ => b"cannot change priority",
            };
            diagnostic(b"renice", operand, message);
            status = 1;
        }
    }
    status
}
