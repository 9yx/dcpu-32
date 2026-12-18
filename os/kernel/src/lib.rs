//! Shared microkernel. CPU entry points supply context, memory and clock adapters.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

pub mod paired;
pub mod scheduler;
