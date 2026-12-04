//! Ethernet frame adapter for the guest's mapped PIO page.

use core::ptr;
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::time::Instant;

mod igmp;
mod mld;
#[cfg(target_arch = "dcpu32")]
pub mod virtio;

const BASE: usize = 0xffff_7000;
const RX_LENGTH: usize = 4;
const RX_RELEASE: usize = 8;
const TX_LENGTH: usize = 12;
const TX_SUBMIT: usize = 16;
const RX_DATA: usize = 0x100;
const TX_DATA: usize = 0x800;
const MIN_FRAME: usize = 14;
const MAX_FRAME: usize = 1514;

pub struct PioEthernet {
    rx: [u8; MAX_FRAME],
    tx: [u8; MAX_FRAME],
}

impl PioEthernet {
    /// # Safety
    ///
    /// The caller must own the Ethernet MMIO page for the lifetime of the adapter.
    /// A single adapter must have exclusive access to that page.
    pub unsafe fn new() -> Self {
        Self { rx: [0; MAX_FRAME], tx: [0; MAX_FRAME] }
    }
}

impl Device for PioEthernet {
    type RxToken<'a> = Receive<'a>;
    type TxToken<'a> = Transmit<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Receive<'_>, Transmit<'_>)> {
        if read(TX_LENGTH) != 0 {
            return None;
        }
        let length = read(RX_LENGTH) as usize;
        if !(MIN_FRAME..=MAX_FRAME).contains(&length) {
            return None;
        }
        Some((Receive(&mut self.rx[..length]), Transmit(&mut self.tx)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Transmit<'_>> {
        (read(TX_LENGTH) == 0).then_some(Transmit(&mut self.tx))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = MAX_FRAME;
        caps.max_burst_size = Some(1);
        caps
    }
}

pub struct Receive<'a>(&'a mut [u8]);

impl RxToken for Receive<'_> {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, receive: F) -> R {
        for (index, chunk) in self.0.chunks_mut(4).enumerate() {
            let word = read(RX_DATA + index * 4).to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
        write(RX_RELEASE, 1);
        receive(self.0)
    }
}

pub struct Transmit<'a>(&'a mut [u8; MAX_FRAME]);

impl TxToken for Transmit<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, transmit: F) -> R {
        assert!((MIN_FRAME..=MAX_FRAME).contains(&length));
        let frame = &mut self.0[..length];
        let result = transmit(frame);
        mld::correct_filter_transition(frame);
        let length = igmp::add_router_alert(self.0, length);
        for (index, chunk) in self.0[..length].chunks(4).enumerate() {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            write(TX_DATA + index * 4, u32::from_le_bytes(word));
        }
        write(TX_SUBMIT, length as u32);
        result
    }
}

fn read(offset: usize) -> u32 {
    // PioEthernet requires an exclusive, mapped, aligned device page.
    unsafe { ptr::without_provenance::<u32>(BASE + offset).read_volatile() }
}

fn write(offset: usize, value: u32) {
    unsafe { ptr::without_provenance_mut::<u32>(BASE + offset).write_volatile(value) }
}
