//! Shared microkernel. CPU entry points supply context, memory and clock adapters.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

mod ipc;
pub mod memory;
pub mod smp;
pub mod time;
pub mod scheduler;
