//! Run shell escapes through the guest process and descriptor APIs.
use alloc::vec::Vec;
use dcpu32_programs::io::{diagnostic, read_byte};
use dcpu32_user::{
    EINTR, O_CLOEXEC, close, dup2, execve, exit, fork, pipe, pipe2, waitpid, write,
    signal::{SIGCHLD, SIGHUP, SIGINT, SIGPIPE, SigAction, kill, sigaction},
};

use super::{
    editor::{Result, ShellIo},
    check_signal, hung_up, interrupted, read_contents, write_interruptible,
};

pub(super) fn run(command: &[u8], mode: ShellIo<'_>, environment: &[&[u8]]) -> Result<Vec<u8>> {
    let previous = sigaction(SIGCHLD, Some(SigAction::DEFAULT))
        .map_err(|_| "cannot prepare shell status")?;
    let result = run_child(command, mode, environment, previous);
    let restored = sigaction(SIGCHLD, Some(previous)).map_err(|_| "cannot restore SIGCHLD");
    result.and_then(|output| restored.map(|_| output))
}

fn run_child(
    command: &[u8],
    mode: ShellIo<'_>,
    environment: &[&[u8]],
    sigchld: SigAction,
) -> Result<Vec<u8>> {
    let descriptors = match mode {
        ShellIo::Inherit => None,
        ShellIo::Capture | ShellIo::Feed(_) => {
            let (reader, writer) = pipe().map_err(|_| "cannot open shell pipe")?;
            Some(match mode {
                ShellIo::Feed(_) => (writer, reader, 0),
                _ => (reader, writer, 1),
            })
        }
    };
    let (status_read, status_write) = match pipe2(O_CLOEXEC) {
        Ok(status) => status,
        Err(_) => {
            if let Some((parent, child, _)) = descriptors {
                let _ = close(parent);
                let _ = close(child);
            }
            return Err("cannot open shell status pipe");
        }
    };
    let child = match fork() {
        Ok(0) => {
            let _ = close(status_read);
            if let Some((parent, child, target)) = descriptors {
                let _ = close(parent);
                if child != target {
                    if dup2(child, target).is_err() {
                        child_failure(status_write, b"cannot redirect shell pipe");
                    }
                    let _ = close(child);
                }
            }
            if sigaction(SIGCHLD, Some(sigchld)).is_err() {
                child_failure(status_write, b"cannot restore shell signals");
            }
            match execve(b"/bin/sh", &[b"sh", b"-c", command], environment) {
                Ok(never) => match never {},
                Err(_) => child_failure(status_write, b"cannot execute /bin/sh"),
            }
        }
        Ok(child) => child,
        Err(_) => {
            if let Some((parent, child, _)) = descriptors {
                let _ = close(parent);
                let _ = close(child);
            }
            let _ = close(status_read);
            let _ = close(status_write);
            return Err("cannot fork shell");
        }
    };
    let _ = close(status_write);
    // Successful exec closes the status pipe before the shell starts I/O.
    let started = loop {
        if let Err(error) = check_signal() {
            break Err(error);
        }
        match read_byte(status_read) {
            Ok(None) => break Ok(()),
            Ok(Some(_)) => break Err("cannot start shell"),
            Err(EINTR) => continue,
            Err(_) => break Err("cannot read shell status"),
        }
    };
    let _ = close(status_read);
    let result = if let Some((parent, child, _)) = descriptors {
        let _ = close(child);
        let result = started.and_then(|()| match mode {
            ShellIo::Capture => read_contents(parent).map_err(|_| "cannot read shell output"),
            ShellIo::Feed(bytes) => feed(parent, bytes).map(|()| Vec::new()),
            ShellIo::Inherit => unreachable!(),
        });
        let _ = close(parent);
        result
    } else {
        started.map(|()| Vec::new())
    };
    // A shell's nonzero exit status is not itself an editor error.
    let mut sent_interrupt = false;
    let waited = loop {
        if hung_up() {
            // The editor must exit even if the command handles SIGHUP.
            let _ = kill(child, SIGHUP);
            break Err("terminal disconnected");
        }
        if interrupted() && !sent_interrupt {
            let _ = kill(child, SIGINT);
            sent_interrupt = true;
        }
        match waitpid(child, 0) {
            Ok(_) => break Ok(()),
            Err(EINTR) => continue,
            Err(_) => break Err("cannot wait for shell"),
        }
    };
    result.and_then(|output| waited.map(|()| output))
}

fn feed(fd: i32, bytes: &[u8]) -> Result<()> {
    // Change only the editor's disposition, after the shell has forked.
    let previous = sigaction(SIGPIPE, Some(SigAction::IGNORE))
        .map_err(|_| "cannot prepare shell input")?;
    let result = write_interruptible(fd, bytes).map_err(|_| "cannot write shell input");
    let restored = sigaction(SIGPIPE, Some(previous)).map_err(|_| "cannot restore SIGPIPE");
    result.and(restored.map(|_| ()))
}

fn child_failure(status: i32, message: &[u8]) -> ! {
    while write(status, &[1]) == Err(EINTR) {}
    diagnostic(b"ed", b"", message);
    exit(126)
}
