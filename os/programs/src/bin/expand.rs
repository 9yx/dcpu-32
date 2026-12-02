#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
mod lines;
#[path = "common/tabs.rs"]
mod tabs;

use dcpu32_programs::startup::Startup;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

fn run(start: &Startup<'_>) -> i32 {
    tabs::run(start, false)
}
