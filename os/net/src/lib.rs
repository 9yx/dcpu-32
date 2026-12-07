#![no_std]

//! Adapters connecting the guest network stack to DCPU-32 Ethernet hardware.

#[cfg(target_arch = "dcpu32")]
pub mod ethernet;
pub mod ninep;
pub mod loopback;
mod ephemeral;
mod tcp;
mod udp;
mod address_family;

#[derive(Default)]
pub(crate) struct Readiness {
    pub read: bool,
    pub write: bool,
    pub hangup: bool,
    pub read_hangup: bool,
    pub error: bool,
}
