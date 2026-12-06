#![no_std]
#![no_main]

use dcpu32_programs::{kill_command, startup::Startup};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    i32::from(kill_command::run(start.operands(), |_| None))
}
