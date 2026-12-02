//! Dynamically allocated backing for byte and wide memory streams.
use core::{ffi::c_char, mem::size_of, ptr};

use super::{free_slot, report, slot, Backing, Buffering, File, Orientation, WRITE};
use crate::{
    allocator::{allocate, release, resize, ALIGN},
    ffi::Wchar, EINVAL, ENOMEM, EOVERFLOW, SEEK_CUR, SEEK_END, SEEK_SET,
};

pub(super) struct Memstream<T> {
    address: *mut T,
    capacity: usize,
    position: usize,
    length: usize,
    output_buffer: *mut *mut T,
    output_length: *mut usize,
}

impl<T: Copy + Default> Memstream<T> {
    const CAPACITY_LIMIT: usize = isize::MAX as usize / size_of::<T>();

    pub(super) fn write(&mut self, data: &[T]) -> Result<usize, u32> {
        if data.is_empty() {
            return Ok(0);
        }
        let end = self.position.checked_add(data.len()).ok_or(EOVERFLOW)?;
        let needed = end.checked_add(1).filter(|&size| size <= Self::CAPACITY_LIMIT).ok_or(EOVERFLOW)?;
        if needed > self.capacity {
            let capacity = (self.capacity * 2).min(Self::CAPACITY_LIMIT).max(needed);
            let bytes = capacity * size_of::<T>();
            let address = unsafe { resize(self.address.cast(), bytes, ALIGN) }.cast::<T>();
            if address.is_null() {
                return Err(ENOMEM);
            }
            self.address = address;
            self.capacity = capacity;
        }
        unsafe {
            for index in self.length..self.position {
                self.address.add(index).write(T::default());
            }
            ptr::copy_nonoverlapping(data.as_ptr(), self.address.add(self.position), data.len());
            if end > self.length {
                self.address.add(end).write(T::default());
                self.length = end;
            }
        }
        self.position = end;
        Ok(data.len())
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
        if position >= Self::CAPACITY_LIMIT as i64 {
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
            self.output_buffer.write(self.address);
            self.output_length.write(self.length.min(self.position));
        }
    }

    pub(super) fn discard(self) {
        unsafe {
            release(self.address.cast());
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
    report(open_memory_stream(buffer.cast(), length, Orientation::Byte, Backing::Memstream), ptr::null_mut())
}

/// # Safety
/// Both output pointers must refer to writable locations that remain valid
/// until the stream closes. The caller frees the buffer after successful close.
#[no_mangle]
pub unsafe extern "C" fn open_wmemstream(buffer: *mut *mut Wchar, length: *mut usize) -> *mut File {
    report(open_memory_stream(buffer, length, Orientation::Wide, Backing::WideMemstream), ptr::null_mut())
}

fn open_memory_stream<T: Copy + Default>(
    buffer: *mut *mut T, length: *mut usize, orientation: Orientation,
    backing: impl FnOnce(Memstream<T>) -> Backing,
) -> Result<*mut File, u32> {
    if buffer.is_null() || length.is_null() {
        return Err(EINVAL);
    }
    let index = free_slot()?;
    let address = allocate(size_of::<T>(), ALIGN).cast::<T>();
    if address.is_null() {
        return Err(ENOMEM);
    }
    let memory = Memstream {
        address, capacity: 1, position: 0, length: 0,
        output_buffer: buffer, output_length: length,
    };
    let mut stream = File::with_backing(backing(memory), WRITE, Buffering::None);
    stream.orientation = orientation;
    let file = slot(index);
    unsafe {
        address.write(T::default());
        file.write(stream);
    }
    Ok(file)
}
