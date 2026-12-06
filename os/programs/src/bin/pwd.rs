#![no_std]
#![no_main]

use dcpu32_programs::{pwd, startup::Startup};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let logical = start.environment().find_map(|value| value.strip_prefix(b"PWD="));
    i32::from(pwd::run(start.operands(), logical))
}
