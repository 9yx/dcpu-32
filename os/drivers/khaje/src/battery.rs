//! Register reads over an idle, firmware-configured GENI I2C FIFO.
//! No commands for changing charge limits, OTG, flash, or gauge configuration.
pub trait Engine {
    fn read(&mut self, offset: usize) -> u32;
    fn write(&mut self, offset: usize, value: u32);
    fn micros(&self) -> u64;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    Unavailable = 1, Busy, Transfer, Timeout, Invalid, AddressNack, PinsUnavailable,
}

pub trait RegisterRead {
    fn register(&mut self, addr: u8, reg: u8, len: u32) -> Result<u16, Error>;
}

impl<T: Engine> RegisterRead for T {
    fn register(&mut self, addr: u8, reg: u8, len: u32) -> Result<u16, Error> {
        if addr > 127 || !matches!(len, 1 | 2) { return Err(Error::Invalid); }
        fifo_read(self, u32::from(addr), reg, len)
    }
}

fn fifo_read(io: &mut impl Engine, address: u32, reg: u8, bytes: u32) -> Result<u16, Error> {
    if (io.read(0x68) >> 8) & 255 != 3 || io.read(0x48) & 1 == 0
        || io.read(0x64) & 1 != 0 || io.read(0x258) & 1 != 0 {
        return Err(Error::Unavailable);
    }
    if io.read(0x40) & 0x1001 != 0 || io.read(0x610) != 0
        || io.read(0x800) & 0xffffff != 0 || io.read(0x804) & 0xffffff != 0 {
        return Err(Error::Busy);
    }
    // One selector byte, repeated START, then one or two data bytes.
    io.write(0x26c, 1);
    io.write(0x270, bytes);
    io.write(0x600, (3 << 27) | (address << 9));
    io.write(0x700, reg.into());
    let start = io.micros();
    loop {
        let irq = io.read(0x610);
        if irq & 0x1c3e != 0 {
            io.write(0x618, irq);
            return Err(Error::Transfer);
        }
        if irq & 1 != 0 {
            let count = io.read(0x804) & 0xffffff;
            let value = if count == 1 { Some(io.read(0x780)) } else { None };
            io.write(0x618, irq);
            let word = value.ok_or(Error::Transfer)?;
            return Ok(if bytes == 1 { (word & 255) as u16 } else { word as u16 });
        }
        if io.micros().wrapping_sub(start) >= 5000 {
            io.write(0x604, 2); // Abort only the command we submitted.
            return Err(Error::Timeout);
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Gauge {
    pub percent: u16,
    pub millivolts: u16,
    pub milliamps: i16,
}

pub fn gauge(io: &mut impl RegisterRead) -> Result<Gauge, Error> {
    let percent = io.register(0x55, 0x2c, 2)?;
    if percent > 100 { return Err(Error::Invalid); }
    let millivolts = io.register(0x55, 8, 2)?;
    if matches!(millivolts, 0 | 65535) { return Err(Error::Invalid); }
    let milliamps = io.register(0x55, 0x14, 2)? as i16;
    Ok(Gauge { percent, millivolts, milliamps })
}

/// Preserve both the last successful read and the exact failure stage.
/// Status fields are interpreted only for a recognized part.
#[derive(Clone, Copy)]
pub enum Charger { Bq, Sgm }

impl Charger {
    pub fn probe(self, io: &mut impl RegisterRead) -> [u32; 3] {
        let (addr, id_reg, status_reg) = match self {
            Self::Bq => (0x6a, 0x14, 0x0b),
            Self::Sgm => (0x6b, 0x0b, 8),
        };
        let id = match io.register(addr, id_reg, 1) {
            Ok(id) => u32::from(id),
            Err(e) => return [e as u32, u32::MAX, u32::MAX],
        };
        let known = match self {
            // TI BQ25898C REG14 PN=001 uses the same REG0B CHRG_STAT bits.
            Self::Bq => matches!((id >> 3) & 7, 1 | 3 | 7)
                || ((id >> 3) & 7 == 0 && matches!(id & 3, 1 | 2)),
            Self::Sgm => (id >> 3) & 15 <= 1,
        };
        if !known { return [Error::Invalid as u32, id, u32::MAX]; }
        match io.register(addr, status_reg, 1) {
            Ok(status) => [0, id, u32::from(status)],
            Err(e) => [e as u32, id, u32::MAX],
        }
    }
}

pub fn charger(io: &mut impl RegisterRead, alternate: bool) -> [u32; 6] {
    let a = Charger::Bq.probe(io);
    let b = if alternate && a == [Error::AddressNack as u32, u32::MAX, u32::MAX] {
        Charger::Sgm.probe(io)
    } else { [u32::MAX; 3] };
    [a[0], a[1], a[2], b[0], b[1], b[2]]
}

pub fn phase(report: [u32; 6]) -> Option<u32> {
    report.chunks_exact(3).find(|r| r[0] == 0).map(|r| (r[2] >> 3) & 3)
}

#[test]
fn lenovo_bq_status_uses_reg0b() {
    struct Lenovo;
    impl RegisterRead for Lenovo {
        fn register(&mut self, a: u8, r: u8, n: u32) -> Result<u16, Error> {
            match (a, r, n) {
                (0x6a, 0x14, 1) => Ok(0x0c),
                (0x6a, 0x0b, 1) => Ok(0x1c),
                _ => panic!(),
            }
        }
    }
    let report = charger(&mut Lenovo, true);
    assert_eq!(report, [0, 0x0c, 0x1c, u32::MAX, u32::MAX, u32::MAX]);
    assert_eq!(phase(report), Some(3));
}

#[test]
fn alternate_requires_address_nack_before_id() {
    struct Alternate(bool);
    impl RegisterRead for Alternate {
        fn register(&mut self, a: u8, r: u8, _: u32) -> Result<u16, Error> {
            match (a, r) {
                (0x6a, 0x14) if self.0 => Ok(24),
                (0x6a, _) => Err(Error::AddressNack),
                (0x6b, 0x0b) => Ok(8),
                (0x6b, 8) => Ok(24),
                _ => panic!(),
            }
        }
    }
    assert_eq!(phase(charger(&mut Alternate(false), true)), Some(3));
    assert_eq!(phase(charger(&mut Alternate(false), false)), None);
    assert_eq!(phase(charger(&mut Alternate(true), true)), None);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Bus {
        clock: core::cell::Cell<u64>,
        command: u32,
        reg: u32,
        irq: u32,
        active: bool,
        blocked: bool,
        aborted: bool,
        wrong_chip: bool,
    }

    impl Engine for Bus {
        fn read(&mut self, offset: usize) -> u32 {
            match offset {
                0x68 => 0x300,
                0x48 => 1,
                0x40 => self.blocked as u32,
                0x610 if self.active => self.irq,
                0x804 if self.active => 1,
                0x780 => match ((self.command >> 9) & 127, self.reg) {
                    (0x55, 0x2c) => 87,
                    (0x55, 8) => 4010,
                    (0x55, 0x14) => 0xff9c,
                    (0x6a, 0x14) => if self.wrong_chip { 0 } else { 24 },
                    (0x6a, 0x0b) => 16,
                    (0x6b, 0x0b) => if self.wrong_chip { 0x78 } else { 8 },
                    (0x6b, 8) => 24,
                    _ => panic!(),
                },
                _ => 0,
            }
        }
        fn write(&mut self, offset: usize, v: u32) {
            assert!(!self.blocked);
            match offset {
                0x600 => { assert_eq!(v >> 27, 3); self.command = v; }
                0x700 => { self.active = true; self.reg = v; }
                0x618 => self.active = false,
                0x604 => self.aborted = true,
                0x26c => assert_eq!(v, 1),
                0x270 => assert!(matches!(v, 1 | 2)),
                _ => panic!(),
            }
        }
        fn micros(&self) -> u64 { self.clock.replace(self.clock.get().wrapping_add(5000)) }
    }

    #[test]
    fn rejects_busy_wrong_part_nack_and_timeout() {
        let mut bus = Bus { blocked: true, ..Bus::default() };
        assert_eq!(gauge(&mut bus), Err(Error::Busy));
        bus.blocked = false;
        bus.irq = 1 << 10;
        assert_eq!(gauge(&mut bus), Err(Error::Transfer));
        bus.wrong_chip = true;
        bus.irq = 1;
        assert_eq!(Charger::Bq.probe(&mut bus), [5, 0, u32::MAX]);
        assert_eq!(bus.reg, 0x14);
        bus.irq = 0;
        assert_eq!(gauge(&mut bus), Err(Error::Timeout));
        assert!(bus.aborted);
    }

    #[test]
    fn combined_reads_preserve_signed_current() {
        let mut bus = Bus { irq: 1, ..Bus::default() };
        assert_eq!(gauge(&mut bus), Ok(Gauge { percent: 87, millivolts: 4010, milliamps: -100 }));
        assert_eq!(phase(charger(&mut bus, true)), Some(2));
        assert_eq!(Charger::Sgm.probe(&mut bus), [0, 8, 24]);
        bus.wrong_chip = true;
        assert_eq!(Charger::Sgm.probe(&mut bus), [5, 0x78, u32::MAX]);
    }
}
