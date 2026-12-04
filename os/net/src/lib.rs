#![no_std]

//! Adapters connecting the guest network stack to DCPU-32 Ethernet hardware.

#[cfg(target_arch = "dcpu32")]
pub mod ethernet;
pub mod ninep;
mod ephemeral;
mod tcp;
mod udp;
mod address_family;
