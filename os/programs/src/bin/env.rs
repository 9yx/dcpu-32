#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{E2BIG, ENOENT, ENOTDIR, allocator::Allocator, execvp_iter};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

type Binding<'a> = (&'a [u8], &'a [u8]);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut clear = false;
    while let Some(option) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if option == b"--" {
            break;
        }
        if !option[1..].iter().all(|&flag| flag == b'i') {
            diagnostic(b"env", option, b"usage: env [-i] [name=value...] [utility [argument...]]");
            return 2;
        }
        clear = true;
    }

    let inherited = start.environment().filter(|_| !clear);
    let assignments = core::iter::from_fn(|| args.next_if(|entry| entry.contains(&b'=')));
    let mut bindings = Vec::new();
    for entry in inherited.chain(assignments) {
        if insert(&mut bindings, entry).is_err() {
            diagnostic(b"env", b"", b"cannot allocate environment");
            return 125;
        }
    }

    let entries = bindings.iter().map(|&(_, entry)| entry);
    let Some(utility) = args.next() else {
        for entry in entries {
            if write_all(1, entry).and_then(|()| write_all(1, b"\n")).is_err() {
                diagnostic(b"env", b"", b"cannot write stdout");
                return 1;
            }
        }
        return 0;
    };
    let path = entries.clone().find_map(|entry| entry.strip_prefix(b"PATH="));
    match execvp_iter(utility, path, core::iter::once(utility).chain(args), entries) {
        Ok(never) => match never {},
        Err(ENOENT | ENOTDIR) => {
            diagnostic(b"env", utility, b"not found");
            127
        }
        Err(E2BIG) => {
            diagnostic(b"env", utility, b"arguments and environment are too large");
            125
        }
        Err(_) => {
            diagnostic(b"env", utility, b"cannot execute");
            126
        }
    }
}

fn insert<'a>(bindings: &mut Vec<Binding<'a>>, entry: &'a [u8]) -> Result<(), alloc::collections::TryReserveError> {
    let name = &entry[..entry.iter().position(|&byte| byte == b'=').unwrap_or(entry.len())];
    match bindings.binary_search_by(|(key, _)| key.cmp(&name)) {
        Ok(index) => bindings[index].1 = entry,
        Err(index) => {
            bindings.try_reserve(1)?;
            bindings.insert(index, (name, entry));
        }
    }
    Ok(())
}
