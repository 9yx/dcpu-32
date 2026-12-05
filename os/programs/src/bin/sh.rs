#![no_std]
#![no_main]
extern crate alloc;

use alloc::vec::Vec;
use dcpu32_programs::{io::diagnostic, shell, startup::Startup};
use dcpu32_user::allocator::Allocator;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

fn run(start: &Startup<'_>) -> i32 {
    let _ = unsafe { dcpu32_user::ffi::select_environment_ctype() };
    let entries = start.environment();
    let mut environment = Vec::new();
    if environment.try_reserve_exact(entries.len() + 1).is_err() {
        diagnostic(b"sh", b"", b"cannot allocate environment");
        return 126;
    }
    environment.extend(entries);
    if !environment.iter().any(|entry| entry.starts_with(b"PATH=")) {
        environment.push(shell::DEFAULT_PATH);
    }
    shell::run(start, &environment)
}
