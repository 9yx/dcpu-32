//! Start one independently linked ARM64 executable with the common guest ABI.
use crate::startup::Startup;
use core::ptr;
use dcpu32_guest::StartBlock;

pub use dcpu32_user::ffi::Environment;
pub const COMMAND_BYTES: usize = 96;

type Command = fn(&Startup<'_>) -> i32;

pub fn run(line: &[u8], env: &Environment, command: Command) -> Option<i32> {
    env.with(|envp| invoke(line, envp, command))
        .unwrap_or(Some(126))
}

fn invoke(line: &[u8], envp: *const *const core::ffi::c_char, command: Command) -> Option<i32> {
    let mut storage = [0u8; COMMAND_BYTES + 1];
    if line.len() >= storage.len() || line.contains(&0) {
        return None;
    }
    let mut argv = [ptr::null(); COMMAND_BYTES.div_ceil(2) + 1];
    let mut argc = 0;
    for (i, &byte) in line.iter().enumerate() {
        if !byte.is_ascii_whitespace() {
            if i == 0 || storage[i - 1] == 0 {
                argv[argc] = storage.as_ptr().wrapping_add(i).cast();
                argc += 1;
            }
            storage[i] = byte;
        }
    }
    let block = StartBlock {
        version: 1,
        argc: argc as u32,
        argv: argv.as_ptr(),
        envp,
    };
    // All strings and both vectors are NUL-terminated and live through dispatch.
    let start = unsafe { Startup::new(&block) }?;
    // Keep the console's short "cat name" form as a /tmp shortcut.
    if start.name()? == b"cat"
        && start
            .operands()
            .next()
            .is_some_and(|s| !s.starts_with(b"/") && !s.starts_with(b"-"))
    {
        return None;
    }
    if matches!(start.name()?, b"mkdir" | b"mkfifo" | b"ln") {
        let mask = dcpu32_user::current_umask().ok()?;
        let status = Some(command(&start));
        dcpu32_user::umask(mask).ok()?;
        return status;
    }
    Some(command(&start))
}
