#![no_std]
#![no_main]

use dcpu32_programs::startup::Startup;

dcpu32_programs::entry!(run; allocator);

fn run(_: &Startup<'_>) -> i32 {
    1
}
