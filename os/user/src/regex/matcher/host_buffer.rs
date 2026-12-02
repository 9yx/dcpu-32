//! Use a fallible host heap when exercising the same matcher in unit tests.
extern crate std;

use core::ops::{Deref, DerefMut};
use std::vec::Vec;

pub(super) struct Buffer<T>(Vec<T>);

impl<T: Copy> Buffer<T> {
    pub(super) const fn new() -> Self {
        Self(Vec::new())
    }

    pub(super) fn extend(&mut self, items: &[T]) -> Result<(), u32> {
        self.0.try_reserve(items.len()).map_err(|_| crate::ENOMEM)?;
        self.0.extend_from_slice(items);
        Ok(())
    }

    pub(super) fn truncate(&mut self, length: usize) {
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
