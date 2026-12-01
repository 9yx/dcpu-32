//! Fixed-capacity memory backing for C streams.
use core::{ffi::{c_char, c_void}, mem::MaybeUninit, ptr};

use super::{c_string, free_slot, open_mode, report, slot, Backing, Buffering, File, READ, WRITE};
use crate::{
    allocator::{allocate, release, ALIGN},
    stdio::Descriptor,
    EINVAL, ENOMEM, ENOSPC, O_APPEND, O_EXCL, O_TRUNC, SEEK_CUR, SEEK_END, SEEK_SET,
};

pub(super) struct Memory {
    address: *mut u8,
    capacity: usize,
    position: usize,
    end: usize,
    pub(super) append: bool,
    owned: bool,
}

impl Memory {
    pub(super) fn close(self) {
        if self.owned {
            unsafe { release(self.address) };
        }
    }
}

impl Descriptor for Memory {
    fn read(&mut self, output: &mut [MaybeUninit<u8>]) -> Result<usize, u32> {
        let count = output.len().min(self.end.saturating_sub(self.position));
        if count != 0 {
            unsafe { ptr::copy(self.address.add(self.position), output.as_mut_ptr().cast(), count) };
            self.position += count;
        }
        Ok(count)
    }

    fn write(&mut self, input: &[u8]) -> Result<usize, u32> {
        let start = if self.append { self.end } else { self.position };
        let count = input.len().min(self.capacity - start);
        if count == 0 {
            return if input.is_empty() { Ok(0) } else { Err(ENOSPC) };
        }
        unsafe {
            if start > self.end {
                self.address.add(self.end).write_bytes(0, start - self.end);
            }
            ptr::copy(input.as_ptr(), self.address.add(start), count);
        }
        self.position = start + count;
        if self.position > self.end {
            self.end = self.position;
            if self.end < self.capacity {
                unsafe { self.address.add(self.end).write(0) };
            }
        }
        Ok(count)
    }

    fn seek(&mut self, offset: i64, whence: u32) -> Result<i64, u32> {
        let base = match whence {
            SEEK_SET => 0,
            SEEK_CUR => self.position,
            SEEK_END => self.end,
            _ => return Err(EINVAL),
        };
        let position = (base as i64).checked_add(offset)
            .and_then(|position| usize::try_from(position).ok())
            .filter(|&position| position <= self.capacity)
            .ok_or(EINVAL)?;
        self.position = position;
        Ok(position as i64)
    }

    fn size(&mut self) -> Result<i64, u32> {
        Ok(self.end as i64)
    }
}

/// # Safety
/// A non-null buffer must cover `capacity` bytes and remain valid until the
/// stream closes, with initialized bytes wherever the stream reads its original
/// contents. The mode must be a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn fmemopen(buffer: *mut c_void, capacity: usize, mode: *const c_char) -> *mut File {
    report((|| {
        let mode = open_mode(unsafe { c_string(mode) }?)?;
        let owned = buffer.is_null();
        if capacity > isize::MAX as usize || mode.flags & O_EXCL != 0
            || (owned && mode.access != READ | WRITE)
        {
            return Err(EINVAL);
        }
        let index = free_slot()?;
        let address: *mut u8 = if owned {
            let address = allocate(capacity.max(1), ALIGN);
            if address.is_null() {
                return Err(ENOMEM);
            }
            unsafe { address.write_bytes(0, capacity) };
            address
        } else {
            buffer.cast()
        };
        let append = mode.flags & O_APPEND != 0;
        let end = if mode.flags & O_TRUNC != 0 {
            if capacity != 0 {
                unsafe { address.write(0) };
            }
            0
        } else if append {
            (0..capacity).find(|&index| unsafe { address.add(index).read() } == 0).unwrap_or(capacity)
        } else {
            capacity
        };
        let memory = Memory {
            address, capacity, position: if append { end } else { 0 }, end, append, owned,
        };
        let file = slot(index);
        unsafe { file.write(File::with_backing(Backing::Memory(memory), mode.access, Buffering::Full)) };
        Ok(file)
    })(), ptr::null_mut())
}
