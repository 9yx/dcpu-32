//! SPMI v5. The only write is the PM6125 reboot reason on explicit reset.
use super::controls;
use core::{arch::asm, ptr};

const CORE: usize = 0x01c40000;
const OBSERVER: usize = 0x03e00000;

pub fn ticks() -> u64 {
    let value;
    unsafe { asm!("isb", "mrs {}, cntvct_el0", out(reg) value, options(nostack)) }
    value
}

pub fn frequency() -> u64 {
    let value;
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) value, options(nostack)) }
    value
}

fn read(addr: usize) -> u32 {
    unsafe { ptr::read_volatile(addr as *const u32) }
}

pub struct Pmic {
    pon: usize,
    gpio: usize,
    rtc: Option<usize>,
    timeout: u64,
}

impl Pmic {
    pub fn probe(hz: u64) -> Option<Self> {
        if !(0x50000000..0x70000000).contains(&read(CORE)) {
            return None;
        }
        let count = (read(CORE + 4) & 0x7ff) as usize;
        if !(1..=512).contains(&count) {
            return None;
        }
        // The low ten bits of the captured Linux hwirqs identify the
        // actual observer channels. Check their mapping again on every boot.
        let mapped = |apid: usize, peripheral: u32| {
            apid < count && (read(CORE + 0x900 + 4 * apid) >> 8) & 0xfff == peripheral
        };
        if !mapped(141, 0x08) || !mapped(151, 0xc4) {
            return None;
        }
        let rtc = (0..count).find(|&i| mapped(i, 0x60));
        Some(Self {
            pon: 141,
            gpio: 151,
            rtc,
            timeout: hz / 1000,
        })
    }

    fn observe(&self, apid: usize, reg: u8, bytes: u32) -> Option<u32> {
        let base = OBSERVER + 0x80 * apid;
        // EXT_READL, register low byte, byte count minus one.
        let cmd = (1 << 27) | (u32::from(reg) << 4) | (bytes - 1);
        unsafe {
            ptr::write_volatile(base as *mut u32, cmd);
            asm!("dsb sy");
        }
        self.complete(base)?;
        Some(read(base + 0x18))
    }

    fn complete(&self, base: usize) -> Option<()> {
        let start = ticks();
        while ticks().wrapping_sub(start) < self.timeout {
            let status = read(base + 8);
            if status & 1 != 0 {
                if status & 14 != 0 {
                    return None;
                }
                return Some(());
            }
        }
        None
    }

    // PON_SOFT_RB_SPARE on Gen2. Preserve bit 0 and never touch reset
    // timings, PS_HOLD or regulators. Restore the byte if PSCI returns.
    pub fn request_bootloader(&self, reset: impl FnOnce()) {
        let owner = read(0x01c0a000 + 0x700 + 4 * self.pon) & 7;
        if owner != 0 {
            return;
        }
        let Some(old) = self.observe(self.pon, 0x8f, 1) else {
            return;
        };
        let old = old & 255;
        let base = 0x01e00000 + 0x10000 * self.pon;
        let write_reason = |byte: u32| {
            unsafe {
                ptr::write_volatile((base + 0x10) as *mut u32, byte);
                asm!("dsb sy");
                ptr::write_volatile(base as *mut u32, 0x8f << 4);
                asm!("dsb sy");
            }
            self.complete(base)?;
            Some(self.observe(self.pon, 0x8f, 1)? & 255)
        };
        let reason = (old & 1) | (2 << 1);
        if write_reason(reason) == Some(reason) {
            reset();
        }
        let _ = write_reason(old);
    }

    pub fn keys(&self) -> Option<u8> {
        Some(controls::decode(
            self.observe(self.pon, 0x10, 1)? as u8,
            self.observe(self.gpio, 0x10, 1)? as u8,
        ))
    }

    pub fn rtc(&self) -> Option<u32> {
        let apid = self.rtc?;
        if self.observe(apid, 0x46, 1)? & 0x80 == 0 {
            return None;
        }
        let a = self.observe(apid, 0x48, 4)?;
        let b = self.observe(apid, 0x48, 4)?;
        (b.wrapping_sub(a) <= 1).then_some(b)
    }
}
