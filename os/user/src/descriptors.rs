use crate::{archive::File, EBADF, EMFILE};

const OPEN_MAX: usize = 32;

/// Each descriptor refers to an open file description.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenFile {
    ConsoleInput,
    ConsoleOutput,
    Regular(usize),
}

#[derive(Clone, Copy)]
pub(crate) struct RegularFile {
    pub(crate) file: File,
    pub(crate) offset: u64,
}

/// The boot client's descriptor slots. A duplicate keeps the same open file.
pub(crate) struct Descriptors {
    slots: [Option<OpenFile>; OPEN_MAX],
    regular: [Option<RegularFile>; OPEN_MAX],
}

impl Descriptors {
    pub(crate) const fn new() -> Self {
        let mut slots = [None; OPEN_MAX];
        slots[0] = Some(OpenFile::ConsoleInput);
        slots[1] = Some(OpenFile::ConsoleOutput);
        slots[2] = Some(OpenFile::ConsoleOutput);
        Self { slots, regular: [None; OPEN_MAX] }
    }

    pub(crate) fn get(&self, fd: u32) -> Result<OpenFile, u32> {
        self.slots.get(fd as usize).copied().flatten().ok_or(EBADF)
    }

    pub(crate) fn close(&mut self, fd: u32) -> Result<u32, u32> {
        let file = self.get(fd)?;
        self.slots[fd as usize] = None;
        self.release(file);
        Ok(0)
    }

    pub(crate) fn dup(&mut self, fd: u32) -> Result<u32, u32> {
        let file = self.get(fd)?;
        let first_free = self.free_slot()?;
        self.slots[first_free] = Some(file);
        Ok(first_free as u32)
    }

    pub(crate) fn dup2(&mut self, fd: u32, target: u32) -> Result<u32, u32> {
        let file = self.get(fd)?;
        let slot = self.slots.get_mut(target as usize).ok_or(EBADF)?;
        if let Some(previous) = slot.replace(file) {
            self.release(previous);
        }
        Ok(target)
    }

    pub(crate) fn open(&mut self, file: File) -> Result<u32, u32> {
        let fd = self.free_slot()?;
        let index = self.regular.iter().position(Option::is_none).ok_or(EMFILE)?;
        self.regular[index] = Some(RegularFile { file, offset: 0 });
        self.slots[fd] = Some(OpenFile::Regular(index));
        Ok(fd as u32)
    }

    pub(crate) fn regular(&mut self, index: usize) -> &mut RegularFile {
        self.regular[index].as_mut().expect("open regular description")
    }

    fn free_slot(&self) -> Result<usize, u32> {
        self.slots.iter().position(Option::is_none).ok_or(EMFILE)
    }

    fn release(&mut self, file: OpenFile) {
        if let OpenFile::Regular(index) = file {
            if !self.slots.contains(&Some(file)) {
                self.regular[index] = None;
            }
        }
    }
}
