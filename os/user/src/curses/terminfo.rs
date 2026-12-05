//! Compiled terminfo descriptions. The guest adapter reads them through POSIX.
mod entry;
#[cfg(target_arch = "dcpu32")]
mod ffi;
#[cfg(target_arch = "dcpu32")]
mod names;

#[cfg(target_arch = "dcpu32")]
pub use ffi::*;
