//! The wait builtin joins known children without changing terminal ownership.
use super::{
    foreground::{self, WAIT_CHANGES},
    jobs::{Jobs, WaitStatus, WaitTarget},
};
use crate::io::diagnostic;
use dcpu32_user::{signal::SIGINT, waitpid, EINTR};

pub(super) fn run<'a>(jobs: &mut Jobs, mut args: impl Iterator<Item = &'a [u8]>) -> u8 {
    foreground::refresh(jobs);
    let first = match args.next() {
        Some(b"--") => args.next(),
        first => first,
    };
    let Some(first) = first else {
        while jobs.has_unfinished_known_jobs() {
            if let Err(status) = receive(jobs, -1, WAIT_CHANGES) {
                return status;
            }
        }
        jobs.discard_known_completions();
        return 0;
    };

    let mut status = 0;
    for operand in core::iter::once(first).chain(args) {
        let target = if operand.starts_with(b"%") {
            jobs.select(operand).map(WaitTarget::Job)
        } else if !operand.is_empty() && operand.iter().all(u8::is_ascii_digit) {
            core::str::from_utf8(operand).ok()
                .and_then(|digits| digits.parse::<i32>().ok())
                .filter(|&pid| pid > 0)
                .map(WaitTarget::Process)
        } else {
            diagnostic(b"sh", operand, b"wait expects a PID or job ID");
            return 2;
        };
        status = 127;
        let Some(target) = target else { continue; };
        loop {
            match jobs.collect(target) {
                WaitStatus::Complete(code) => {
                    status = code;
                    break;
                }
                WaitStatus::Unknown => break,
                WaitStatus::Pending => {
                    let (pid, options) = match target {
                        WaitTarget::Process(pid) => (pid, 0),
                        // Use direct children even if a stage changed groups.
                        WaitTarget::Job(_) => (-1, WAIT_CHANGES),
                    };
                    if let Err(code) = receive(jobs, pid, options) {
                        return code;
                    }
                }
            }
        }
    }
    status
}

fn receive(jobs: &mut Jobs, pid: i32, options: u32) -> Result<(), u8> {
    match waitpid(pid, options) {
        Ok((pid, status)) => {
            jobs.record(pid, status);
            Ok(())
        }
        Err(EINTR) => Err(128 + SIGINT as u8),
        Err(_) => {
            diagnostic(b"sh", b"wait", b"cannot wait for child");
            Err(1)
        }
    }
}
