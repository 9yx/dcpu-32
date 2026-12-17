#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/c_escape.rs"]
mod c_escape;
#[path = "common/gettext_command.rs"]
mod command;

dcpu32_programs::entry!(run; allocator);

fn run(start: &dcpu32_programs::startup::Startup<'_>) -> i32 {
    command::run(start, command::Mode::Singular)
}
