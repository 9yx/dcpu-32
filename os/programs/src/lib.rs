#![no_std]

pub mod count;
pub mod shell;

#[cfg(target_arch = "dcpu32")]
pub mod io;
#[cfg(target_arch = "dcpu32")]
pub mod startup;
