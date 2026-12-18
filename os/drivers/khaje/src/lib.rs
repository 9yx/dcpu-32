//! Khaje power, clock, address translation and command processor protocols.
//! Hardware access belongs to the board that implements the register ports.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod adreno_cp;
pub mod gpu_memory;
pub mod gpucc;
pub mod pm4;
pub mod rpm;
pub mod health;
pub mod battery;
pub mod i2c;
