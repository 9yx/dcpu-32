//! Put host input into byte mode while the guest owns the line discipline.
use std::io::{self, IsTerminal};
use std::process::{Command, Stdio};

pub(crate) struct ConsoleMode(String);

impl ConsoleMode {
    pub(crate) fn enter() -> io::Result<Option<Self>> {
        if !io::stdin().is_terminal() {
            return Ok(None);
        }
        let saved = Command::new("stty").arg("-g").stdin(Stdio::inherit()).output()?;
        if !saved.status.success() {
            return Err(io::Error::other("cannot read host terminal settings"));
        }
        let saved = String::from_utf8(saved.stdout).map_err(io::Error::other)?;
        let guard = Self(saved.trim_end().into());
        // Keep output processing so guest LF still displays as a new line.
        let status = Command::new("stty")
            .args([
                "-icanon", "-echo", "-isig", "-iexten", "-icrnl", "-inlcr", "-igncr",
                "-ixon", "-ixoff", "-istrip", "min", "1", "time", "0",
            ])
            .status()?;
        if !status.success() {
            return Err(io::Error::other("cannot enable host terminal byte input"));
        }
        Ok(Some(guard))
    }
}

impl Drop for ConsoleMode {
    fn drop(&mut self) {
        let _ = Command::new("stty").arg(&self.0).status();
    }
}
