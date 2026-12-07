//! Guest Curses. Terminal access is confined to the POSIX TTY adapter.
#![allow(non_upper_case_globals)]

#[cfg(target_arch = "dcpu32")]
mod tty;
mod screen;
#[cfg(any(test, target_arch = "dcpu32"))]
mod snapshot;
mod input;
pub mod terminfo;

#[cfg(target_arch = "dcpu32")]
pub use tty::*;
