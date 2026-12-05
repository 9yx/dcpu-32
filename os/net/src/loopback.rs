//! Private IP loopback device used by a network namespace.
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::time::Instant;

const MTU: usize = 1500;
const SLOTS: usize = 3;

#[derive(Clone, Copy)]
struct Packet {
    bytes: [u8; MTU],
    len: usize,
}

pub struct Loopback {
    packets: [Packet; SLOTS],
    head: usize,
    tail: usize,
}

impl Loopback {
    pub const fn new() -> Self {
        Self { packets: [Packet { bytes: [0; MTU], len: 0 }; SLOTS], head: 0, tail: 0 }
    }
}

impl Default for Loopback {
    fn default() -> Self { Self::new() }
}

pub struct Receive<'a>(&'a [u8]);
pub struct Transmit<'a> {
    packet: &'a mut Packet,
    tail: &'a mut usize,
}

impl RxToken for Receive<'_> {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, receive: F) -> R { receive(self.0) }
}

impl TxToken for Transmit<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, transmit: F) -> R {
        let result = transmit(&mut self.packet.bytes[..length]);
        self.packet.len = length;
        *self.tail = (*self.tail + 1) % SLOTS;
        result
    }
}

impl Device for Loopback {
    type RxToken<'a> = Receive<'a>;
    type TxToken<'a> = Transmit<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Receive<'_>, Transmit<'_>)> {
        if self.head == self.tail { return None; }
        let [packet, reply] = self.packets.get_disjoint_mut([self.head, self.tail]).ok()?;
        self.head = (self.head + 1) % SLOTS;
        Some((Receive(&packet.bytes[..packet.len]), Transmit { packet: reply, tail: &mut self.tail }))
    }

    fn transmit(&mut self, _: Instant) -> Option<Transmit<'_>> {
        if (self.tail + 1) % SLOTS == self.head { return None; }
        Some(Transmit { packet: &mut self.packets[self.tail], tail: &mut self.tail })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = MTU;
        caps.max_burst_size = Some(SLOTS - 1);
        caps
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loopback_returns_packets_in_order_and_reuses_space_for_replies() {
        let mut device = Loopback::new();
        let now = Instant::from_micros(0);
        for id in [1, 2] { device.transmit(now).unwrap().consume(1, |b| b[0] = id); }
        assert!(device.transmit(now).is_none());
        let (rx, tx) = device.receive(now).unwrap();
        rx.consume(|b| assert_eq!(b, &[1]));
        tx.consume(1, |b| b[0] = 3);
        for id in [2, 3] {
            device.receive(now).unwrap().0.consume(|b| assert_eq!(b, &[id]));
        }
        assert!(device.receive(now).is_none());
    }
}
