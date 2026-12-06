#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, write_all},
    startup::Startup,
};

use dcpu32_user::path_component::last_component;

dcpu32_programs::entry!(run; allocator);

fn basename<'a>(path: &'a [u8], suffix: &[u8]) -> &'a [u8] {
    let Some(name) = last_component(path) else {
        return if path.is_empty() { b"" } else { b"/" };
    };
    if name == suffix {
        name
    } else {
        name.strip_suffix(suffix).unwrap_or(name)
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let path = match args.next() {
        Some(b"--") => args.next(),
        Some(path) if path == b"-" || !path.starts_with(b"-") => Some(path),
        _ => None,
    };
    let suffix = args.next().unwrap_or_default();
    let Some(path) = path.filter(|_| args.next().is_none()) else {
        diagnostic(b"basename", b"", b"usage: basename string [suffix]");
        return 2;
    };
    if write_all(1, basename(path, suffix)).and_then(|_| write_all(1, b"\n")).is_err() {
        diagnostic(b"basename", b"", b"write failed");
        return 1;
    }
    0
}
