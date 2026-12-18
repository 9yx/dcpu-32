//! Compiled terminfo descriptions. The guest adapter reads them through POSIX.
#[cfg(any(test, target_arch = "dcpu32"))]
mod entry;
#[cfg(any(test, target_arch = "dcpu32"))]
pub(super) mod padding;
#[cfg(any(test, target_arch = "dcpu32"))]
mod parameter;
#[cfg(target_arch = "dcpu32")]
mod ffi;
#[cfg(target_arch = "dcpu32")]
mod names;

#[cfg(target_arch = "dcpu32")]
pub use ffi::*;

mod builtin;
#[cfg(target_arch = "aarch64")]
pub use builtin::Terminal;
