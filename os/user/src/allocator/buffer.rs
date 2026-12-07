//! Fallible storage for guest operations that cannot abort on allocation failure.
use core::{alloc::Layout, ops::{Deref, DerefMut}, ptr::{self, NonNull}, slice};

use crate::{allocator::{release, resize}, ENOMEM};

/// Growable storage for copyable values in guest applications. Growth can return ENOMEM.
pub struct Buffer<T: Copy> {
    data: NonNull<T>,
    len: usize,
    capacity: usize,
}

impl<T: Copy> Buffer<T> {
    pub const fn new() -> Self {
        Self { data: NonNull::dangling(), len: 0, capacity: 0 }
    }

    fn reserve_len(&mut self, end: usize) -> Result<(), u32> {
        if end > self.capacity {
            let capacity = end.max(8).checked_next_power_of_two().unwrap_or(end);
            let layout = Layout::array::<T>(capacity).map_err(|_| ENOMEM)?;
            let old = if self.capacity == 0 { ptr::null_mut() } else { self.data.as_ptr().cast() };
            let grown = unsafe { resize(old, layout.size(), layout.align()) };
            self.data = NonNull::new(grown.cast()).ok_or(ENOMEM)?;
            self.capacity = capacity;
        }
        Ok(())
    }

    pub fn resize(&mut self, len: usize, value: T) -> Result<(), u32> {
        self.reserve_len(len)?;
        for i in self.len..len {
            unsafe { self.data.as_ptr().add(i).write(value) };
        }
        self.len = len;
        Ok(())
    }

    pub fn extend(&mut self, items: &[T]) -> Result<(), u32> {
        let end = self.len.checked_add(items.len()).ok_or(ENOMEM)?;
        self.reserve_len(end)?;
        // Only the new tail is written before becoming visible as a slice.
        unsafe { self.data.as_ptr().add(self.len).copy_from_nonoverlapping(items.as_ptr(), items.len()) };
        self.len = end;
        Ok(())
    }

    /// Keep at most `len` elements and retain the storage for reuse.
    pub fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }
}

impl<T: Copy> Deref for Buffer<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        unsafe { slice::from_raw_parts(self.data.as_ptr(), self.len) }
    }
}

impl<T: Copy> DerefMut for Buffer<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        unsafe { slice::from_raw_parts_mut(self.data.as_ptr(), self.len) }
    }
}

impl<T: Copy> Drop for Buffer<T> {
    fn drop(&mut self) {
        if self.capacity != 0 {
            unsafe { release(self.data.as_ptr().cast()) };
        }
    }
}
