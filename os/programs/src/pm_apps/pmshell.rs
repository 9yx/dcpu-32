#![no_std]
#![no_main]
extern crate alloc;
mod launch;

use alloc::vec::Vec;
use dcpu32_programs::{
    io::{diagnostic, number, write_all},
    startup::Startup,
};
use dcpu32_user::{
    getpid,
    process::{snapshot_long, ProcessStatus, FLAG_ADOPTED, MAX_TASKS},
    signal::{kill, SIGCONT, SIGSTOP, SIGTERM},
    EINVAL, ESRCH,
};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let args: Vec<_> = start.operands().collect();
    match execute(start, &args) {
        Ok(status) => status,
        Err(EINVAL) => {
            diagnostic(b"pmshell", b"", b"usage: pmshell [list | start PROGRAM ... | run PROGRAM ... | stop PID | resume PID | close PID]");
            2
        }
        Err(error) => {
            diagnostic(
                b"pmshell",
                number(error as u64, &mut [0; 20]),
                if error == ESRCH {
                    b"no such background job"
                } else {
                    b"operation failed"
                },
            );
            1
        }
    }
}

fn execute(start: &Startup<'_>, args: &[&[u8]]) -> Result<i32, u32> {
    let action = match args {
        [b"run", argv @ ..] => return launch::run(start, argv),
        [b"start", argv @ ..] => {
            let pid = launch::spawn(start, argv)?;
            write_all(1, number(pid as u64, &mut [0; 20]))?;
            write_all(1, b"\n")?;
            return Ok(0);
        }
        [] | [b"list"] => None,
        [op @ (b"stop" | b"resume" | b"close"), raw] if raw.iter().all(u8::is_ascii_digit) => {
            let pid = core::str::from_utf8(raw)
                .ok()
                .and_then(|s| s.parse::<i32>().ok())
                .filter(|&p| p > 0)
                .ok_or(EINVAL)?;
            Some((
                pid,
                match *op {
                    b"stop" => SIGSTOP,
                    b"resume" => SIGCONT,
                    _ => SIGTERM,
                },
            ))
        }
        _ => return Err(EINVAL),
    };
    let mut rows = [ProcessStatus::EMPTY; MAX_TASKS];
    let count = snapshot_long(&mut rows)?;
    let pid = getpid()?;
    let rows = &rows[..count];
    let me = rows.iter().find(|row| row.pid == pid).ok_or(ESRCH)?;
    for row in rows.iter().filter(|row| background_job(row, me)) {
        if let Some((target, signal)) = action {
            if row.pid != target as u32 {
                continue;
            }
            kill(target, signal)?;
            if signal == SIGTERM && row.state == b'T' {
                match kill(target, SIGCONT) {
                    Ok(()) | Err(ESRCH) => (),
                    Err(error) => return Err(error),
                }
            }
            return Ok(0);
        }
        write_all(1, number(row.pid as u64, &mut [0; 20]))?;
        write_all(1, &[b' ', row.state, b' '])?;
        write_all(1, row.command.split(|&b| b == 0).next().unwrap_or_default())?;
        write_all(1, b"\n")?;
    }
    if action.is_some() {
        Err(ESRCH)
    } else {
        Ok(0)
    }
}

fn background_job(row: &ProcessStatus, me: &ProcessStatus) -> bool {
    row.parent == 1
        && row.pid > 2
        && row.pid != me.pid
        && row.pid != me.parent
        && row.euid == me.euid
        && row.sid == me.sid
        && row.state != b'Z'
        && row.detail.is_some_and(|d| d.flags & FLAG_ADOPTED != 0)
}
