//! Coordinate foreground ownership with pipeline start in the shell adapter.
use super::syntax::MAX_STAGES;
use crate::io::write_all;
use dcpu32_user::signal::{
    sigpending, sigprocmask, signal_bit, SigSet, SIGINT, SIG_BLOCK, SIG_SETMASK,
};
use dcpu32_user::{close, getpgrp, pipe2, read, setpgid, tcgetpgrp, tcsetpgrp, EINTR, O_CLOEXEC};

#[derive(Clone, Copy)]
pub(super) struct Terminal {
    fd: i32,
    shell_group: i32,
}

impl Terminal {
    pub(super) fn owned_by_shell(fd: i32) -> Option<Self> {
        let shell_group = getpgrp().ok()?;
        (tcgetpgrp(fd).ok()? == shell_group).then_some(Self { fd, shell_group })
    }
}

pub(super) struct Launch {
    terminal: Terminal,
    reader: i32,
    writer: i32,
    previous_mask: SigSet,
    group: i32,
    handed_off: bool,
}

impl Launch {
    pub(super) fn new(terminal: Terminal) -> Result<Self, u32> {
        let previous_mask = sigprocmask(SIG_BLOCK, signal_bit(SIGINT))?;
        let (reader, writer) = match pipe2(O_CLOEXEC) {
            Ok(pipe) => pipe,
            Err(errno) => {
                let _ = sigprocmask(SIG_SETMASK, Some(previous_mask));
                return Err(errno);
            }
        };
        Ok(Self { terminal, reader, writer, previous_mask, group: 0, handed_off: false })
    }

    pub(super) fn join(&mut self, pid: i32) -> Result<(), u32> {
        if self.group == 0 {
            self.group = pid;
        }
        setpgid(pid, self.group)
    }

    /// The child keeps SIGINT blocked until it has the default disposition
    /// and the parent has released the complete foreground group.
    pub(super) fn wait_in_child(&self) -> bool {
        let _ = close(self.writer);
        let mut token = [0];
        let released = loop {
            match read(self.reader, &mut token) {
                Ok(1) => break token == [1],
                Err(EINTR) => continue,
                _ => break false,
            }
        };
        let _ = close(self.reader);
        released && sigprocmask(SIG_SETMASK, Some(self.previous_mask)).is_ok()
    }

    pub(super) fn release(&mut self, stages: usize) -> Result<(), u32> {
        tcsetpgrp(self.terminal.fd, self.group)?;
        self.handed_off = true;
        // A Ctrl+C delivered to the old group during setup aborts the launch.
        // A later one is already pending in the children of the new group.
        let interrupt = signal_bit(SIGINT).unwrap();
        if self.previous_mask & interrupt == 0 && sigpending()? & interrupt != 0 {
            return Err(EINTR);
        }
        // One atomic write releases every child. Keep our reader until then
        // so loss of all children cannot raise SIGPIPE in the shell.
        write_all(self.writer, &[1; MAX_STAGES][..stages])
    }

    pub(super) fn close_gate(&self) {
        // On failure EOF makes already-forked children exit before redirection.
        let _ = close(self.writer);
        let _ = close(self.reader);
        let _ = sigprocmask(SIG_SETMASK, Some(self.previous_mask));
    }

    pub(super) fn reclaim_terminal(&self) -> Result<(), u32> {
        if self.handed_off {
            tcsetpgrp(self.terminal.fd, self.terminal.shell_group)?;
        }
        Ok(())
    }
}
