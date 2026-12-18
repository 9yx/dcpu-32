//! Fixed Khaje MMIO pages. Admit each controller only after matching all resources.
use dcpu32_khaje::health::{hottest, requested_khz, MissingRate};

const TSENS: usize = 0x4410000;
const CPU: [usize; 2] = [0xf521000, 0xf523000];

#[derive(Default, Clone, Copy)]
pub struct Resources {
    pub buses: super::battery::Buses,
    pub routing: super::wires::Routing,
    thermal: u8,
    frequency: u8,
}

impl Resources {
    pub unsafe fn diagnostic(self) -> [u32; 8] {
        let mut out = [u32::MAX; 8];
        let read = |addr| core::ptr::read_volatile(addr as *const u32);
        if self.thermal & !8 == 3 {
            out[0] = read(TSENS + 4);
            out[1] = read(TSENS + 0x10e4);
        }
        if self.frequency & !8 == 7 {
            for (i, base) in CPU.into_iter().enumerate() {
                let n = 2 + i * 3;
                out[n] = read(base);
                out[n + 1] = read(base + 0x920);
                if out[n + 1] < 12 { out[n + 2] = read(base + 0x110 + out[n + 1] as usize * 32); }
            }
        }
        out
    }

    pub fn property(&mut self, node: &[u8], key: &[u8], val: &[u8]) {
        let (flags, compatible, reg) = match node {
            b"tsens@c222000" => (&mut self.thermal, b"qcom,tsens24xx\0".as_slice(),
                [TSENS, 8, TSENS + 4096, 0x1ff]),
            b"qcom,cpufreq-hw" => (&mut self.frequency, b"qcom,cpufreq-hw\0".as_slice(),
                [CPU[0], 4096, CPU[1], 4096]),
            _ => return,
        };
        let bit = match key {
            b"compatible" if val == compatible => 1,
            b"reg" if val.len() == 16 && val.chunks_exact(4).zip(reg)
                .all(|(cell, v)| cell == (v as u32).to_be_bytes()) => 2,
            b"qcom,max-lut-entries" if val == 12u32.to_be_bytes() => 4,
            b"status" if matches!(val, b"ok\0" | b"okay\0") => 8,
            b"reg" | b"compatible" | b"status" | b"qcom,max-lut-entries" => 128,
            _ => return,
        };
        if *flags & bit != 0 { *flags |= 128; }
        *flags |= bit;
    }

    pub fn pages(self, mut map: impl FnMut(usize)) {
        if self.thermal & !8 == 3 { map(TSENS); map(TSENS + 4096); }
        if self.frequency & !8 == 7 { CPU.into_iter().for_each(map); }
    }

    /// Requires the pages selected by this exact snapshot to be mapped at EL1.
    pub unsafe fn sample(self) -> [u32; 5] {
        let read = |addr| core::ptr::read_volatile(addr as *const u32);
        let temp = if self.thermal & !8 == 3 {
            hottest(read(TSENS + 4), |offset| read(TSENS + 4096 + offset))
        } else { None };
        let [(a, mode_a), (b, mode_b)] = CPU.map(|base| {
            if self.frequency & !8 != 7 { return (0, 0); }
            match requested_khz(|offset| read(base + offset)) {
                Ok(rate) => (rate, 0),
                Err(MissingRate::Invalid) => (0, 0),
                Err(MissingRate::Disabled) => (0, 1),
                Err(MissingRate::Alternate) => (0, 2),
            }
        });
        [temp.unwrap_or(i32::MIN) as u32, a, b, mode_a, mode_b]
    }
}
