use crate::{EBADF, EMFILE};

const OPEN_MAX: usize = 32;

/// Each slot refers to an open console description with its access mode.
#[derive(Clone, Copy)]
pub(crate) enum OpenFile {
    ConsoleInput,
    ConsoleOutput,
}

/// The boot client's descriptor slots. A duplicate keeps the same open file.
pub(crate) struct Descriptors([Option<OpenFile>; OPEN_MAX]);

impl Descriptors {
    pub(crate) const fn new() -> Self {
        let mut slots = [None; OPEN_MAX];
        slots[0] = Some(OpenFile::ConsoleInput);
        slots[1] = Some(OpenFile::ConsoleOutput);
        slots[2] = Some(OpenFile::ConsoleOutput);
        Self(slots)
    }

    pub(crate) fn get(&self, fd: u32) -> Result<OpenFile, u32> {
        self.0.get(fd as usize).copied().flatten().ok_or(EBADF)
    }

    pub(crate) fn close(&mut self, fd: u32) -> Result<u32, u32> {
        self.get(fd)?;
        self.0[fd as usize] = None;
        Ok(0)
    }

    pub(crate) fn dup(&mut self, fd: u32) -> Result<u32, u32> {
        let file = self.get(fd)?;
        let first_free = self.0.iter().position(Option::is_none).ok_or(EMFILE)?;
        self.0[first_free] = Some(file);
        Ok(first_free as u32)
    }

    pub(crate) fn dup2(&mut self, fd: u32, target: u32) -> Result<u32, u32> {
        let file = self.get(fd)?;
        *self.0.get_mut(target as usize).ok_or(EBADF)? = Some(file);
        Ok(target)
    }
}
