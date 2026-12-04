//! Run the editor in the current foreground job while the pager waits.
use alloc::{format, vec::Vec};
use dcpu32_user::{
    EINTR, EIO, execvp_iter, exit, fork, waitpid,
    signal::{SIGCHLD, SIGINT, SIGQUIT, SigAction, sigaction},
};

struct Disposition {
    signal: i32,
    previous: SigAction,
}

impl Disposition {
    fn install(signal: i32, action: SigAction) -> Result<Self, u32> {
        Ok(Self { signal, previous: sigaction(signal, Some(action))? })
    }

    fn restore(&self) -> Result<(), u32> {
        sigaction(self.signal, Some(self.previous)).map(|_| ())
    }
}

impl Drop for Disposition {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

pub(super) fn run(file: &[u8], line: usize, environment: &[&[u8]]) -> Result<(), u32> {
    let value = |name| environment.iter().find_map(|entry| entry.strip_prefix(name));
    let editor = value(b"EDITOR=".as_slice()).filter(|name| !name.is_empty()).unwrap_or(b"vi");
    let path = value(b"PATH=");
    let line = format!("{line}");
    let escaped;
    let file = if file.starts_with(b"-") {
        escaped = Vec::from_iter(b"./".iter().chain(file).copied());
        &escaped
    } else {
        file
    };
    let mut args = [editor, file, b"", b""];
    let argc = if matches!(editor.rsplit(|&byte| byte == b'/').next(), Some(b"vi" | b"ex")) {
        args[1..].copy_from_slice(&[b"-c", line.as_bytes(), file]);
        4
    } else {
        2
    };

    let interrupt = Disposition::install(SIGINT, SigAction::IGNORE)?;
    let quit = Disposition::install(SIGQUIT, SigAction::IGNORE)?;
    let child_status = Disposition::install(SIGCHLD, SigAction::DEFAULT)?;
    let child = fork()?;
    if child == 0 {
        if interrupt.restore().and_then(|_| quit.restore()).and_then(|_| child_status.restore()).is_err() {
            exit(126);
        }
        let _ = execvp_iter(editor, path, args[..argc].iter().copied(), environment.iter().copied());
        exit(127);
    }
    loop {
        match waitpid(child, 0) {
            Err(EINTR) => continue,
            Ok((_, status)) if status == (126 << 8) || status == (127 << 8) => return Err(EIO),
            Ok(_) => return Ok(()),
            Err(error) => return Err(error),
        }
    }
}
