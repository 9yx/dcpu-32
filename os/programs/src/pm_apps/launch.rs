//! Program launch for the tablet console. Preserve argv and child status.
use alloc::vec::Vec;
use dcpu32_programs::startup::Startup;
use dcpu32_user::{spawn::posix_spawnp, waitpid, EINTR, EINVAL};

pub fn spawn(start: &Startup<'_>, argv: &[&[u8]]) -> Result<i32, u32> {
    let file = *argv.first().filter(|s| !s.is_empty()).ok_or(EINVAL)?;
    let env: Vec<_> = start.environment().collect();
    let path = env.iter().find_map(|s| s.strip_prefix(b"PATH="));
    posix_spawnp(file, path, None, None, argv, &env)
}

pub fn run(start: &Startup<'_>, argv: &[&[u8]]) -> Result<i32, u32> {
    let child = spawn(start, argv)?;
    loop {
        match waitpid(child, 0) {
            Err(EINTR) => continue,
            Err(error) => return Err(error),
            Ok((_, status)) => {
                let signal = status & 0x7f;
                return Ok(if signal == 0 {
                    (status >> 8) & 255
                } else {
                    128 + signal
                });
            }
        }
    }
}
