//! Cursor state for user-space enumeration of guest account databases.

use crate::{client::open_internal as open, close, pread, EOVERFLOW, O_CLOEXEC, O_RDONLY};

pub(crate) struct Cursor {
    path: &'static [u8],
    fd: Option<i32>,
    offset: i64,
    eof: bool,
}

impl Cursor {
    pub(crate) const fn new(path: &'static [u8]) -> Self {
        Self { path, fd: None, offset: 0, eof: false }
    }

    fn descriptor(&mut self) -> Result<i32, u32> {
        if let Some(fd) = self.fd {
            return Ok(fd);
        }
        let fd = open(self.path, O_RDONLY | O_CLOEXEC)?;
        self.fd = Some(fd);
        Ok(fd)
    }

    pub(crate) fn rewind(&mut self) -> Result<(), u32> {
        self.descriptor()?;
        self.offset = 0;
        self.eof = false;
        Ok(())
    }

    pub(crate) fn end(&mut self) -> Result<(), u32> {
        self.offset = 0;
        self.eof = false;
        self.fd.take().map_or(Ok(()), close)
    }

    pub(crate) fn at_end(&self) -> bool {
        self.eof
    }

    pub(crate) fn next<T>(
        &mut self, scan: impl FnOnce(i32, i64) -> Result<Option<(T, i64)>, u32>,
    ) -> Result<Option<T>, u32> {
        let fd = self.descriptor()?;
        match scan(fd, self.offset)? {
            Some((record, consumed)) => {
                self.offset = self.offset.checked_add(consumed).ok_or(EOVERFLOW)?;
                Ok(Some(record))
            }
            None => {
                self.eof = true;
                Ok(None)
            }
        }
    }
}

pub(super) fn read_at(fd: i32, mut offset: i64) -> impl FnMut(&mut [u8]) -> Result<usize, u32> {
    move |buffer| {
        let count = pread(fd, buffer, offset)?;
        offset = offset.checked_add(count as i64).ok_or(EOVERFLOW)?;
        Ok(count)
    }
}
