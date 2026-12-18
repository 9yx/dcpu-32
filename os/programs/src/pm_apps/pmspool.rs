#![no_std]
#![no_main]
extern crate alloc;
mod files;
mod launch;
mod queue;

use dcpu32_programs::{
    io::{diagnostic, number, write_all},
    startup::Startup,
};
use dcpu32_user::{
    close,
    dirent::DT_REG,
    link, lstat,
    stat::{S_IFMT, S_IFREG},
    temporary::mkstemp,
    unlink, EACCES, EINVAL,
};

dcpu32_programs::entry!(run; allocator);

fn publish(name: &[u8], data: &[u8]) -> Result<(), u32> {
    let mut tmp = *b".submit-XXXXXX";
    let fd = mkstemp(&mut tmp)?;
    let result = write_all(fd, data)
        .and(close(fd))
        .and_then(|()| link(&tmp, name));
    let _ = unlink(&tmp);
    result
}

fn manage(start: &Startup<'_>, dir: &[u8], action: &[u8], arg: Option<&[u8]>) -> Result<i32, u32> {
    queue::enter(Some(dir))?;
    match (action, arg) {
        (b"list", None) => {
            for entry in files::entries()? {
                if entry.d_type != DT_REG {
                    continue;
                }
                let name = entry.name();
                let Some(state) = queue::job_state(name) else {
                    continue;
                };
                write_all(1, state)?;
                write_all(1, name)?;
                write_all(1, b"\n")?;
            }
        }
        (b"print", None) => return launch::run(start, &[b"/bin/gpi-spooler", b"--desktop-once", b"."]),
        (b"submit", Some(path)) => queue::submit(path, publish)?,
        (b"cancel" | b"retry", Some(name)) => {
            if name.contains(&b'/') || name.contains(&0) || lstat(name)?.st_mode & S_IFMT != S_IFREG
            {
                return Err(EACCES);
            }
            match (action, queue::job_state(name)) {
                (b"cancel", Some(b"Queued   " | b"Failed   ")) => unlink(name)?,
                (b"retry", Some(b"Failed   ")) => {
                    queue::queue_job(|new| link(name, new))?;
                    unlink(name)?;
                }
                _ => return Err(EINVAL),
            }
        }
        _ => return Err(EINVAL),
    }
    Ok(0)
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let dir = args.next();
    let action = args.next().unwrap_or(b"list");
    let arg = args.next();
    if dir.is_none()
        || args.next().is_some()
        || !matches!(
            (action, arg),
            (b"list" | b"print", None) | (b"submit" | b"cancel" | b"retry", Some(_))
        )
    {
        diagnostic(
            b"pmspool",
            b"",
            b"usage: pmspool dir [list|print|submit file|cancel job|retry job]",
        );
        return 2;
    }
    manage(start, dir.unwrap(), action, arg).unwrap_or_else(|error| {
        diagnostic(b"pmspool", action, number(error.into(), &mut [0; 20]));
        1
    })
}
