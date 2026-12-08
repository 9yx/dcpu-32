//! A reference to an open file description for delayed I/O.
use core::ffi::c_void;

use dcpu32_os_abi::{CALL_READ_VECTOR, CALL_WRITE_VECTOR};

use crate::{
    protocol::{IO_DESCRIPTION, IO_PIN, IO_PIN_FOR_MAPPING, IO_PIN_FOR_SYNC, IO_PIN_READ, IO_PIN_SYNC, IO_PIN_WRITE, IO_UNPIN},
    transport::call_words,
    uio::{call_vector_at, IoVec},
    EINVAL,
};

/// An open description held by the POSIX service. The reference stays valid
/// after the original descriptor is closed and is scoped to the current process.
pub struct FileIoPin {
    key: u32,
}

impl FileIoPin {
    pub fn from_fd(fd: i32) -> Result<Self, u32> {
        Self::from_fd_with_description(fd).map(|(pin, _)| pin)
    }

    pub(crate) fn from_fd_with_description(fd: i32) -> Result<(Self, u32), u32> {
        Self::pin(fd, 0)
    }

    pub(crate) fn for_sync(fd: i32) -> Result<(Self, u32), u32> {
        Self::pin(fd, IO_PIN_FOR_SYNC)
    }

    fn pin(fd: i32, mode: u32) -> Result<(Self, u32), u32> {
        call_words([IO_PIN, fd as u32, mode, 0])
            .map(|words| (Self { key: words[1] }, words[2]))
    }

    pub(crate) fn for_mapping(fd: i32) -> Result<(Self, u64), u32> {
        let [_, key, low, high] = call_words([IO_PIN, fd as u32, IO_PIN_FOR_MAPPING, 0])?;
        Ok((Self { key }, u64::from(low) | u64::from(high) << 32))
    }

    pub(crate) fn key(&self) -> u32 {
        self.key
    }

    pub(crate) fn description_of(fd: i32) -> Result<u32, u32> {
        call_words([IO_DESCRIPTION, fd as u32, 0, 0]).map(|words| words[1])
    }

    pub fn read_at(&self, output: &mut [u8], offset: i64) -> Result<usize, u32> {
        unsafe {
            self.transfer(output.as_mut_ptr().cast(), output.len(), offset, CALL_WRITE_VECTOR, IO_PIN_READ)
        }
    }

    /// Write at an explicit offset, or append if the open description uses O_APPEND.
    pub fn write_at(&self, input: &[u8], offset: i64) -> Result<usize, u32> {
        unsafe {
            self.transfer(input.as_ptr().cast_mut().cast(), input.len(), offset, CALL_READ_VECTOR, IO_PIN_WRITE)
        }
    }

    pub fn sync(&self, data_only: bool) -> Result<(), u32> {
        call_words([IO_PIN_SYNC, self.key, u32::from(data_only), 0]).map(|_| ())
    }

    /// The nonempty buffer must be valid through the call and writable for a read request.
    pub(crate) unsafe fn transfer(
        &self, buffer: *mut c_void, len: usize, offset: i64, grant: u32, operation: u32,
    ) -> Result<usize, u32> {
        let offset = u64::try_from(offset).map_err(|_| EINVAL)?;
        let vector = IoVec { iov_base: buffer, iov_len: len };
        call_vector_at(grant, operation, self.key as i32, (&raw const vector) as u32, 1, offset)
            .map(|words| words[1] as usize)
    }
}

impl Drop for FileIoPin {
    fn drop(&mut self) {
        let _ = call_words([IO_UNPIN, self.key, 0, 0]);
    }
}
