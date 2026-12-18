//! Single-master, open-drain register reads. Never drive either wire high.
use crate::battery::{Error, RegisterRead};

pub trait Lines {
    fn sda_low(&mut self, low: bool);
    fn scl_low(&mut self, low: bool);
    fn sda(&mut self) -> bool;
    fn scl(&mut self) -> bool;
    fn delay_us(&mut self, us: u32);
}

pub struct Bus<T>(pub T);

impl<T: Lines> Bus<T> {
    fn high(&mut self) -> Result<(), Error> {
        self.0.scl_low(false);
        for _ in 0..1000 {
            if self.0.scl() {
                self.0.delay_us(6);
                return Ok(());
            }
            self.0.delay_us(1);
        }
        Err(Error::Timeout)
    }

    fn start(&mut self) -> Result<(), Error> {
        self.0.sda_low(false);
        self.0.delay_us(6);
        self.high()?;
        if !self.0.sda() { return Err(Error::Busy); }
        self.0.sda_low(true);
        self.0.delay_us(6);
        self.0.scl_low(true);
        self.0.delay_us(2);
        Ok(())
    }

    fn bit(&mut self, low: bool) -> Result<bool, Error> {
        self.0.sda_low(low);
        self.0.delay_us(5);
        self.high()?;
        let high = self.0.sda();
        self.0.scl_low(true);
        self.0.delay_us(2);
        Ok(high)
    }

    fn send(&mut self, byte: u8) -> Result<(), Error> {
        for shift in (0..8).rev() {
            let one = byte & (1 << shift) != 0;
            if self.bit(!one)? != one { return Err(Error::Busy); }
        }
        if self.bit(false)? { return Err(Error::Transfer); }
        Ok(())
    }

    fn transfer(&mut self, addr: u8, reg: u8, len: u32) -> Result<u16, Error> {
        self.send(addr << 1).map_err(|error| match error {
            Error::Transfer => Error::AddressNack,
            other => other,
        })?;
        self.send(reg)?;
        self.start()?;
        self.send((addr << 1) | 1)?;
        let mut value = 0u16;
        for i in 0..len {
            let mut byte = 0u8;
            for _ in 0..8 {
                byte = (byte << 1) | self.bit(false)? as u8;
            }
            self.bit(i + 1 < len)?;
            value |= u16::from(byte) << (8 * i);
        }
        Ok(value)
    }
}

impl<T: Lines> RegisterRead for Bus<T> {
    fn register(&mut self, addr: u8, reg: u8, len: u32) -> Result<u16, Error> {
        if addr > 127 || !matches!(len, 1 | 2) { return Err(Error::Invalid); }
        self.start()?;
        let result = self.transfer(addr, reg, len);
        if matches!(result, Err(Error::Busy | Error::Timeout)) {
            self.0.sda_low(false);
            self.0.scl_low(false);
            return result;
        }
        self.0.sda_low(true);
        self.0.delay_us(6);
        let stop = self.high();
        self.0.sda_low(false);
        self.0.delay_us(6);
        stop?;
        if !self.0.sda() { return Err(Error::Busy); }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Pins {
        low: bool,
        clock: bool,
        reads: std::collections::VecDeque<bool>,
        stuck: bool,
        sent: Vec<bool>,
    }
    impl Lines for Pins {
        fn sda_low(&mut self, low: bool) { self.low = low; }
        fn scl_low(&mut self, low: bool) { self.clock = low; }
        fn scl(&mut self) -> bool { !self.stuck && !self.clock }
        fn sda(&mut self) -> bool {
            assert!(!self.clock);
            self.sent.push(!self.low);
            self.reads.pop_front().unwrap_or(true) && !self.low
        }
        fn delay_us(&mut self, _: u32) {}
    }
    #[test]
    fn register_read_restarts_and_nacks_final_byte() {
        let mut pins = Pins::default();
        for (byte, ack) in [(0xaa, false), (8, false), (0xab, false), (0x78, true), (0x0f, true)] {
            if matches!(byte, 0xaa | 0xab) { pins.reads.push_back(true); }
            pins.reads.extend((0..8).rev().map(|i| byte & (1 << i) != 0));
            pins.reads.push_back(ack);
        }
        let mut bus = Bus(pins);
        assert_eq!(bus.register(0x55, 8, 2), Ok(3960));
        assert!(!bus.0.sent[37]);
        assert!(bus.0.sent[46]);
        assert!(bus.0.reads.is_empty());
    }
    #[test]
    fn releases_lines_after_nack_and_bounds_stretch() {
        let mut bus = Bus(Pins::default());
        assert_eq!(bus.register(0x55, 8, 2), Err(Error::AddressNack));
        assert!(!bus.0.low && !bus.0.clock);
        bus.0.stuck = true;
        assert_eq!(bus.register(0x55, 8, 2), Err(Error::Timeout));
    }
}
