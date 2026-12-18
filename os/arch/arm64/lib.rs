//! ARM64 boot policies and shared layouts, independent of trap and MMIO code.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod batch;
pub mod board_call;
pub mod entry_policy;
pub mod exec_layout;
pub mod paired;
pub mod topology;
