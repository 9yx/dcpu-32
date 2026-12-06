#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, write_all},
    path::parent_component,
    startup::Startup,
};

dcpu32_programs::entry!(run; allocator);

fn dirname(path: &[u8]) -> &[u8] {
    parent_component(path).unwrap_or(if path.starts_with(b"/") { b"/" } else { b"." })
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let path = match args.next() {
        Some(b"--") => args.next(),
        Some(path) if path == b"-" || !path.starts_with(b"-") => Some(path),
        _ => None,
    };
    let Some(path) = path.filter(|_| args.next().is_none()) else {
        diagnostic(b"dirname", b"", b"usage: dirname string");
        return 2;
    };
    if write_all(1, dirname(path)).and_then(|_| write_all(1, b"\n")).is_err() {
        diagnostic(b"dirname", b"", b"write failed");
        return 1;
    }
    0
}
