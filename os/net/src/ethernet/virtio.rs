//! VirtIO-NET link for the network service. The service owns the MMIO page and
//! its DMA aperture; this adapter moves frames through two queues.
use dcpu32_os_abi::vm::{NET_DMA_END, NET_DMA_START, NET_MMIO};
use dcpu32_user::virtio;
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::time::Instant;

use super::{igmp, mld};

const DEVICE: u32 = 1;
const RECEIVE: usize = 0;
const TRANSMIT: usize = 1;
const HEADER: usize = 12;
const MIN_FRAME: usize = 14;
const MAX_FRAME: usize = 1514;
/// Header plus the largest legal Ethernet frame.
const FRAME_BYTES: usize = HEADER + MAX_FRAME;

pub struct VirtioEthernet {
    driver: virtio::Driver,
    rx: [u8; FRAME_BYTES],
    tx: [u8; FRAME_BYTES],
    sending: bool,
}

impl VirtioEthernet {
    /// # Safety
    ///
    /// The caller must own the network MMIO page and DMA aperture for the
    /// lifetime of the adapter. A single adapter must have exclusive access.
    pub unsafe fn new() -> Result<(Self, [u8; 6]), u32> {
        let mut driver = virtio::Driver::new(
            NET_MMIO,
            NET_DMA_START,
            NET_DMA_END - NET_DMA_START,
            DEVICE,
            2,
            1 << 5,
        )?;
        if driver.features() & (1 << 5) == 0 {
            return Err(dcpu32_user::EIO);
        }
        let mac = core::array::from_fn(|i| unsafe {
            ((NET_MMIO + 0x100) as *const u8).add(i).read_volatile()
        });
        driver.post(RECEIVE, &[], FRAME_BYTES)?;
        Ok((
            Self {
                driver,
                rx: [0; FRAME_BYTES],
                tx: [0; FRAME_BYTES],
                sending: false,
            },
            mac,
        ))
    }

    fn can_transmit(&mut self) -> bool {
        if self.sending && self.driver.complete(TRANSMIT, &mut []) == Ok(Some(0)) {
            self.sending = false;
        }
        !self.sending
    }
}

impl Device for VirtioEthernet {
    type RxToken<'a> = Receive<'a>;
    type TxToken<'a> = Transmit<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Receive<'_>, Transmit<'_>)> {
        if !self.can_transmit() {
            return None;
        }
        let length = self.driver.complete(RECEIVE, &mut self.rx).ok()??;
        self.driver.post(RECEIVE, &[], FRAME_BYTES).ok()?;
        if !(HEADER + MIN_FRAME..=FRAME_BYTES).contains(&length) {
            return None;
        }
        Some((
            Receive(&self.rx[HEADER..length]),
            Transmit {
                driver: &mut self.driver,
                buffer: &mut self.tx,
                sending: &mut self.sending,
            },
        ))
    }

    fn transmit(&mut self, _: Instant) -> Option<Transmit<'_>> {
        self.can_transmit().then_some(Transmit {
            driver: &mut self.driver,
            buffer: &mut self.tx,
            sending: &mut self.sending,
        })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = MAX_FRAME;
        caps.max_burst_size = Some(1);
        caps
    }
}

pub struct Receive<'a>(&'a [u8]);

impl RxToken for Receive<'_> {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, receive: F) -> R {
        receive(self.0)
    }
}

pub struct Transmit<'a> {
    driver: &'a mut virtio::Driver,
    buffer: &'a mut [u8; FRAME_BYTES],
    sending: &'a mut bool,
}

impl TxToken for Transmit<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, transmit: F) -> R {
        assert!((MIN_FRAME..=MAX_FRAME).contains(&length));
        let payload = &mut self.buffer[HEADER..];
        let result = transmit(&mut payload[..length]);
        mld::correct_filter_transition(&mut payload[..length]);
        let length = igmp::add_router_alert(payload, length);
        *self.sending = self
            .driver
            .post(TRANSMIT, &self.buffer[..HEADER + length], 0)
            .is_ok();
        result
    }
}
