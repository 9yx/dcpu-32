//! Fallible host storage with the guest buffer interface.
extern crate alloc;

use core::ops::{Deref, DerefMut};
use alloc::vec::Vec;

pub struct Buffer<T>(Vec<T>);

impl<T: Copy> Buffer<T> {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn extend(&mut self, items: &[T]) -> Result<(), u32> {
        self.0.try_reserve(items.len()).map_err(|_| crate::ENOMEM)?;
        self.0.extend_from_slice(items);
        Ok(())
    }

    pub fn resize(&mut self, len: usize, value: T) -> Result<(), u32> {
        self.0.try_reserve(len.saturating_sub(self.0.len())).map_err(|_| crate::ENOMEM)?;
        self.0.resize(len, value);
        Ok(())
    }

    pub fn truncate(&mut self, length: usize) {
        self.0.truncate(length);
    }
}

impl<T> Deref for Buffer<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> DerefMut for Buffer<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}
