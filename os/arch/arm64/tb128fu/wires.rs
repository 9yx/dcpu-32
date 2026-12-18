//! TB128FU WEST TLMM. Save the original mux and output latch on both wires.
//! Low is GPIO output zero. High is always input with an external pull-up.
use dcpu32_khaje::i2c::Lines;
use core::ptr::{read_volatile, write_volatile};

pub const SDA: [usize; 2] = [0x504000, 0x506000];

#[derive(Default, Clone, Copy)]
pub struct Routing {
    tlmm: u8,
    mux: [u8; 2],
    groups: [u32; 2],
    selected: [u32; 2],
}

impl Routing {
    pub fn property(&mut self, path: &[&[u8]], name: &[u8], val: &[u8]) {
        let handle = || val.try_into().map(u32::from_be_bytes).unwrap_or(0);
        match path {
            [b"i2c@4a84000"] if name == b"pinctrl-0" => self.selected[0] = handle(),
            [b"i2c@4a88000"] if name == b"pinctrl-0" => self.selected[1] = handle(),
            [b"pinctrl@400000"] => {
                self.tlmm |= match name {
                    b"compatible" if val == b"qcom,khaje-pinctrl\0" => 1,
                    b"reg" if val == 0x00400000_00c00000u64.to_be_bytes() => 2,
                    b"status" if !matches!(val, b"ok\0" | b"okay\0") => 128,
                    _ => 0,
                };
            }
            [b"pinctrl@400000", group, active, rest @ ..] => {
                let (i, pins, function) = match (*group, *active) {
                    (b"qupv3_se1_i2c_pins", b"qupv3_se1_i2c_active") => (0, b"gpio4\0gpio5\0", b"qup1\0"),
                    (b"qupv3_se2_i2c_pins", b"qupv3_se2_i2c_active") => (1, b"gpio6\0gpio7\0", b"qup2\0"),
                    _ => return,
                };
                match (rest, name) {
                    ([], b"phandle") => self.groups[i] = handle(),
                    ([b"mux"], b"pins") if val == pins => self.mux[i] |= 1,
                    ([b"mux"], b"function") if val == function => self.mux[i] |= 2,
                    (_, b"status") if !matches!(val, b"ok\0" | b"okay\0") => self.mux[i] |= 128,
                    _ => {}
                }
            }
            _ => {}
        }
    }

    pub fn admitted(&self, i: usize) -> bool {
        self.tlmm == 3 && self.mux[i] == 3 && self.groups[i] != 0
            && self.selected[i] == self.groups[i]
    }
}

pub struct Pins {
    addresses: [usize; 2],
    cfg: [u32; 2],
    latch: [u32; 2],
}

const OE: u32 = 1 << 9;
impl Pins {
    pub unsafe fn state(i: usize) -> u32 {
        let mut state = 0;
        for addr in [SDA[i], SDA[i] + 4096] {
            state = (state << 16) | (read_volatile(addr as *const u32) & 0x3ff)
                | ((read_volatile((addr + 4) as *const u32) & 1) << 15);
        }
        state
    }

    pub unsafe fn acquire(i: usize) -> Option<Self> {
        let addresses = [SDA[i], SDA[i] + 4096];
        let cfg = addresses.map(|a| read_volatile(a as *const u32));
        // The idle QUP2 mux retains GPIO OE on the Lenovo charger pins.
        // Never take over an active GPIO output or another peripheral.
        if cfg.iter().any(|v| !matches!(v & (OE | 0x3c), 0 | 4 | 0x204))
            || Self::state(i) & 0x80008000 != 0x80008000 {
            return None;
        }
        let latch = addresses.map(|a| read_volatile((a + 4) as *const u32) & 2);
        let mut pins = Self { addresses, cfg, latch };
        for a in addresses {
            write_volatile(a as *mut u32, 0);
            write_volatile((a + 4) as *mut u32, 0);
        }
        pins.delay_us(10);
        if !pins.sda() || !pins.scl() { return None; }
        Some(pins)
    }

    fn set(&self, i: usize, low: bool) {
        unsafe { write_volatile(self.addresses[i] as *mut u32, if low { OE } else { 0 }) }
    }

    fn level(&self, i: usize) -> bool {
        unsafe { read_volatile((self.addresses[i] + 4) as *const u32) & 1 != 0 }
    }
}

impl Drop for Pins {
    fn drop(&mut self) {
        for (i, addr) in self.addresses.into_iter().enumerate() {
            self.set(i, false);
            unsafe {
                write_volatile((addr + 4) as *mut u32, self.latch[i]);
                write_volatile(addr as *mut u32, self.cfg[i]);
            }
        }
    }
}

impl Lines for Pins {
    fn sda_low(&mut self, low: bool) { self.set(0, low); }
    fn scl_low(&mut self, low: bool) { self.set(1, low); }
    fn sda(&mut self) -> bool { self.level(0) }
    fn scl(&mut self) -> bool { self.level(1) }
    fn delay_us(&mut self, us: u32) {
        let start = crate::micros();
        while crate::micros().wrapping_sub(start) < u64::from(us) { core::hint::spin_loop(); }
    }
}
