//! Execution and process boot over caller-provided physical memory.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
pub mod boot;
pub mod runtime;
