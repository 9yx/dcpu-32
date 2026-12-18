//! Dedicated EL1 adapter for the two GENI engines named by the board DTB.
use dcpu32_khaje::{battery::{self, Engine, RegisterRead}, i2c::Bus};
use super::wires::{Pins, Routing, SDA};

const GAUGE: usize = 0x4a84000;
const CHARGER: usize = 0x4a88000;

#[derive(Default, Copy, Clone)]
pub struct Buses([u8; 2], u8);

impl Buses {
    pub fn property(&mut self, path: &[&[u8]], name: &[u8], val: &[u8]) {
        let (index, base, child, compatible, address) = match path.first().copied() {
            Some(b"i2c@4a84000") => (0, GAUGE, b"bq27541@55".as_slice(), b"ti,bq27541\0".as_slice(), 0x55u32),
            Some(b"i2c@4a88000") => (1, CHARGER, b"bq25890@6A".as_slice(), b"ti,bq2589x-1\0".as_slice(), 0x6a),
            _ => return,
        };
        if path == [b"i2c@4a88000".as_slice(), b"sgm4151x@6B"] {
            self.1 |= match name {
                b"compatible" if val == b"sgmicro,sgm4151x-1\0southchip,sc89601a-1\0" => 1,
                b"reg" if val == 0x6bu32.to_be_bytes() => 2,
                b"status" if matches!(val, b"ok\0" | b"okay\0") => 0,
                b"reg" | b"compatible" | b"status" => 128,
                _ => 0,
            };
            return;
        }
        if path.len() == 2 && path[1] != child { return; }
        let bit = match (path.len(), name) {
            (1, b"compatible") if val == b"qcom,i2c-geni\0" => 1,
            (1, b"reg") if val.len() == 8 && val[..4] == (base as u32).to_be_bytes()
                && val[4..] == 0x4000u32.to_be_bytes() => 2,
            (1, b"status") if matches!(val, b"ok\0" | b"okay\0") => 4,
            (2, b"compatible") if val == compatible => 8,
            (2, b"reg") if val == address.to_be_bytes() => 16,
            (2, b"status") if matches!(val, b"ok\0" | b"okay\0") => 32,
            (_, b"compatible" | b"reg" | b"status") => 128,
            _ => return,
        };
        let flags = &mut self.0[index];
        if *flags & bit != 0 { *flags |= 128; }
        *flags |= bit;
    }

    pub fn pages(self, mut map: impl FnMut(usize)) {
        for (flags, base) in self.0.into_iter().zip([GAUGE, CHARGER]) {
            if flags & !32 == 31 { map(base); }
        }
    }

    pub fn pin_pages(self, routing: Routing, mut map: impl FnMut(usize)) {
        self.pages(|base| {
            let i = usize::from(base == CHARGER);
            if routing.admitted(i) {
                map(SDA[i]);
                map(SDA[i] + 4096);
            }
        });
    }

    pub unsafe fn diagnostic(self, routing: Routing) -> [u32; 8] {
        let mut out = [u32::MAX; 8];
        self.pages(|base| {
            let i = usize::from(base == CHARGER);
            let mut io = Registers(base);
            out[4*i] = io.read(0x68);
            out[4*i+1] = io.read(0x48);
            out[4*i+2] = io.read(0x40);
            if routing.admitted(i) { out[4*i+3] = Pins::state(i); }
        });
        out
    }

    pub unsafe fn charger_diagnostic(self, route: Routing) -> [u32; 8] {
        let mut out = [u32::MAX; 8];
        if self.0[1] & !32 != 31 || !route.admitted(1) { return out; }
        if Registers(CHARGER).read(0x40) & 0x1001 != 0 {
            out[0] = battery::Error::Busy as u32;
        } else if let Some(pins) = Pins::acquire(1) {
            out[..6].copy_from_slice(&battery::charger(&mut Bus(pins), self.1 == 3));
        } else {
            out[0] = battery::Error::PinsUnavailable as u32;
        }
        out
    }

    /// Requires exclusive access and the exact mappings selected at boot.
    pub unsafe fn sample(self, routing: Option<Routing>) -> [u32; 4] {
        let mut result = [u32::MAX; 4];
        self.pages(|base| {
            let mut io = Registers(base);
            if let Some(route) = routing {
                let i = usize::from(base == CHARGER);
                if !route.admitted(i) || io.read(0x40) & 0x1001 != 0 { return; }
                if let Some(pins) = Pins::acquire(i) {
                    collect(&mut Bus(pins), base, self.1 == 3, &mut result);
                }
            } else {
                collect(&mut io, base, false, &mut result);
            }
        });
        result
    }
}

fn collect(io: &mut impl RegisterRead, base: usize, alternate: bool, result: &mut [u32; 4]) {
    if base == GAUGE {
        if let Ok(g) = battery::gauge(io) {
            result[0] = g.percent.into();
            result[1] = g.millivolts.into();
            result[2] = g.milliamps as u32;
        }
    } else {
        if let Some(value) = battery::phase(battery::charger(io, alternate)) {
            result[3] = value;
        }
    }
}

struct Registers(usize);
impl Engine for Registers {
    fn read(&mut self, offset: usize) -> u32 {
        assert!(offset < 4096 && offset % 4 == 0);
        unsafe { core::ptr::read_volatile((self.0 + offset) as *const u32) }
    }
    fn write(&mut self, offset: usize, value: u32) {
        assert!(matches!(offset, 0x26c | 0x270 | 0x600 | 0x604 | 0x618 | 0x700));
        unsafe { core::ptr::write_volatile((self.0 + offset) as *mut u32, value) }
    }
    fn micros(&self) -> u64 { crate::micros() }
}
