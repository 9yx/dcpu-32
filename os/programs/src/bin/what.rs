#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;

#[path = "common/what.rs"]
mod what;

use dcpu32_programs::startup::Startup;

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    what::run(start.operands())
}
