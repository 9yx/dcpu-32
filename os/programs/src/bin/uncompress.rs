#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/compress/mod.rs"]
mod compression;

use dcpu32_programs::startup::Startup;

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    compression::run(start, compression::Command::Uncompress)
}
