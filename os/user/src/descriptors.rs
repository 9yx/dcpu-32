use crate::{archive::File, pipe::{End, Pipes}, EBADF, EMFILE};
use dcpu32_os_abi::MAX_TASKS;

const OPEN_MAX: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenFile {
    ConsoleInput,
    ConsoleOutput,
    Regular(usize),
    Pipe(usize, End),
}

#[derive(Clone, Copy)]
pub(crate) struct RegularFile {
    pub(crate) file: File,
    pub(crate) offset: u64,
    refs: usize,
}

/// One open file description per open, shared by dup and fork. At most one
/// distinct description can be referenced per descriptor across all tasks.
pub(crate) struct OpenFiles {
    regular: [Option<RegularFile>; OPEN_MAX * MAX_TASKS],
    pub(crate) pipes: Pipes,
}

impl OpenFiles {
    pub(crate) const fn new() -> Self {
        Self { regular: [None; OPEN_MAX * MAX_TASKS], pipes: Pipes::new() }
    }

    pub(crate) fn regular(&mut self, index: usize) -> &mut RegularFile {
        self.regular[index].as_mut().expect("open regular description")
    }

    fn retain(&mut self, file: OpenFile) {
        match file {
            OpenFile::Regular(index) => self.regular(index).refs += 1,
            OpenFile::Pipe(index, end) => self.pipes.retain(index, end),
            _ => (),
        }
    }

    fn release(&mut self, file: OpenFile) {
        match file {
            OpenFile::Regular(index) => {
                let regular = self.regular(index);
                regular.refs -= 1;
                if regular.refs == 0 {
                    self.regular[index] = None;
                }
            }
            OpenFile::Pipe(index, end) => self.pipes.release(index, end),
            _ => (),
        }
    }
}

/// Per-process descriptor numbers. Copying a reference requires retaining its
/// open description, so the table deliberately has no Clone or Copy impl.
pub(crate) struct Descriptors {
    slots: [Option<OpenFile>; OPEN_MAX],
    cloexec: [bool; OPEN_MAX],
}

impl Descriptors {
    pub(crate) const fn new() -> Self {
        let mut slots = [None; OPEN_MAX];
        slots[0] = Some(OpenFile::ConsoleInput);
        slots[1] = Some(OpenFile::ConsoleOutput);
        slots[2] = Some(OpenFile::ConsoleOutput);
        Self { slots, cloexec: [false; OPEN_MAX] }
    }

    pub(crate) fn inherited(&self, files: &mut OpenFiles) -> Self {
        for file in self.slots.iter().flatten() {
            files.retain(*file);
        }
        Self { slots: self.slots, cloexec: self.cloexec }
    }

    pub(crate) fn close_all(&mut self, files: &mut OpenFiles) {
        for slot in &mut self.slots {
            if let Some(file) = slot.take() {
                files.release(file);
            }
        }
    }

    pub(crate) fn get(&self, fd: u32) -> Result<OpenFile, u32> {
        self.slots.get(fd as usize).copied().flatten().ok_or(EBADF)
    }

    pub(crate) fn close(&mut self, fd: u32, files: &mut OpenFiles) -> Result<u32, u32> {
        let file = self.get(fd)?;
        self.slots[fd as usize] = None;
        self.cloexec[fd as usize] = false;
        files.release(file);
        Ok(0)
    }

    pub(crate) fn dup(&mut self, fd: u32, files: &mut OpenFiles) -> Result<u32, u32> {
        self.get(fd)?;
        let target = self.free_slot()? as u32;
        self.dup2(fd, target, files)
    }

    pub(crate) fn dup2(&mut self, fd: u32, target: u32, files: &mut OpenFiles) -> Result<u32, u32> {
        let file = self.get(fd)?;
        let slot = self.slots.get_mut(target as usize).ok_or(EBADF)?;
        if target == fd {
            return Ok(target);
        }
        self.cloexec[target as usize] = false;
        files.retain(file);
        if let Some(previous) = slot.replace(file) {
            files.release(previous);
        }
        Ok(target)
    }

    pub(crate) fn open(&mut self, file: File, cloexec: bool, files: &mut OpenFiles) -> Result<u32, u32> {
        let fd = self.free_slot()?;
        let index = files.regular.iter().position(Option::is_none).ok_or(EMFILE)?;
        files.regular[index] = Some(RegularFile { file, offset: 0, refs: 1 });
        self.slots[fd] = Some(OpenFile::Regular(index));
        self.cloexec[fd] = cloexec;
        Ok(fd as u32)
    }

    pub(crate) fn pipe(&mut self, files: &mut OpenFiles) -> Result<(u32, u32), u32> {
        let read = self.free_slot()?;
        let write = read + 1 + self.slots[read + 1..].iter().position(Option::is_none).ok_or(EMFILE)?;
        let index = files.pipes.create()?;
        self.slots[read] = Some(OpenFile::Pipe(index, End::Read));
        self.slots[write] = Some(OpenFile::Pipe(index, End::Write));
        self.cloexec[read] = false;
        self.cloexec[write] = false;
        Ok((read as u32, write as u32))
    }

    pub(crate) fn close_on_exec(&mut self, files: &mut OpenFiles) {
        for fd in 0..OPEN_MAX {
            if self.cloexec[fd] {
                self.close(fd as u32, files).expect("marked descriptor is open");
            }
        }
    }

    fn free_slot(&self) -> Result<usize, u32> {
        self.slots.iter().position(Option::is_none).ok_or(EMFILE)
    }
}
