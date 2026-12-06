#![no_std]
#![no_main]

use dcpu32_programs::{ownership, startup::Startup};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    ownership::run(start, false)
}
