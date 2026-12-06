#![no_std]
#![no_main]

use dcpu32_programs::{startup::Startup, test_command};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let name = match start.name().unwrap_or_default().rsplit(|&byte| byte == b'/').next() {
        Some(b"[") => b"[".as_slice(),
        _ => b"test",
    };
    i32::from(test_command::run(name, start.operands()))
}
