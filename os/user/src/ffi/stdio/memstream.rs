//! Dynamically allocated write-only backing for open_memstream.
use core::{ffi::c_char, ptr};

use super::{free_slot, report, slot, Backing, Buffering, File, WRITE};
use crate::{
    allocator::{allocate, release, resize, ALIGN},
    EINVAL, ENOMEM, EOVERFLOW, SEEK_CUR, SEEK_END, SEEK_SET,
};

pub(super) struct Memstream {
    address: *mut u8,
    capacity: usize,
    position: usize,
    length: usize,
    output_buffer: *mut *mut c_char,
    output_length: *mut usize,
}

impl Memstream {
    pub(super) fn write(&mut self, bytes: &[u8]) -> Result<usize, u32> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let end = self.position.checked_add(bytes.len()).ok_or(EOVERFLOW)?;
        let needed = end.checked_add(1).filter(|&size| size <= isize::MAX as usize).ok_or(EOVERFLOW)?;
        if needed > self.capacity {
            let capacity = (self.capacity * 2).min(isize::MAX as usize).max(needed);
            let address = unsafe { resize(self.address, capacity, ALIGN) };
            if address.is_null() {
                return Err(ENOMEM);
            }
            self.address = address;
            self.capacity = capacity;
        }
        unsafe {
            if self.position > self.length {
                self.address.add(self.length).write_bytes(0, self.position - self.length);
            }
            ptr::copy_nonoverlapping(bytes.as_ptr(), self.address.add(self.position), bytes.len());
            if end > self.length {
                self.address.add(end).write(0);
                self.length = end;
            }
        }
        self.position = end;
        Ok(bytes.len())
    }

    pub(super) fn seek(&mut self, offset: i64, whence: u32) -> Result<i64, u32> {
        let base = match whence {
            SEEK_SET => 0,
            SEEK_CUR => self.position,
            SEEK_END => self.length,
            _ => return Err(EINVAL),
        };
        let position = (base as i64).checked_add(offset).ok_or(EOVERFLOW)?;
        if position < 0 {
            return Err(EINVAL);
        }
        if position >= isize::MAX as i64 {
            return Err(EOVERFLOW);
        }
        // Seeking past the end is allocation-free. The next write fills the gap.
        self.position = position as usize;
        Ok(position)
    }

    pub(super) fn length(&self) -> usize {
        self.length
    }

    pub(super) fn publish(&self) {
        unsafe {
            self.output_buffer.write(self.address.cast());
            self.output_length.write(self.length.min(self.position));
        }
    }

    pub(super) fn discard(self) {
        unsafe {
            release(self.address);
            self.output_buffer.write(ptr::null_mut());
            self.output_length.write(0);
        }
    }
}

/// # Safety
/// Both output pointers must refer to writable locations that remain valid
/// until the stream closes. The caller frees the buffer after successful close.
#[no_mangle]
pub unsafe extern "C" fn open_memstream(buffer: *mut *mut c_char, length: *mut usize) -> *mut File {
    report((|| {
        if buffer.is_null() || length.is_null() {
            return Err(EINVAL);
        }
        let index = free_slot()?;
        let address = allocate(1, ALIGN);
        if address.is_null() {
            return Err(ENOMEM);
        }
        let memory = Memstream {
            address, capacity: 1, position: 0, length: 0,
            output_buffer: buffer, output_length: length,
        };
        let file = slot(index);
        unsafe {
            address.write(0);
            let mut stream = File::with_backing(Backing::Memstream(memory), WRITE, Buffering::None);
            stream.orientation = super::Orientation::Byte;
            file.write(stream);
        }
        Ok(file)
    })(), ptr::null_mut())
}
