//! TB128FU Khaje WEST TLMM. SPI mode 3, software clock, no reset or flash.
use super::{pm6125::ticks, touch::{Contacts, Event}};
use core::ptr;

const MISO: usize = 0;
const MOSI: usize = 1;
const CLK: usize = 2;
const CS: usize = 3;
const IRQ: usize = 80;
const RESET: usize = 86;
fn cfg(pin: usize) -> *mut u32 {
    (0x500000 + pin * 0x1000) as *mut u32
}
fn input(pin: usize) -> u8 {
    unsafe { (ptr::read_volatile(cfg(pin).add(1)) & 1) as u8 }
}
fn output(pin: usize, high: bool) {
    unsafe { ptr::write_volatile(cfg(pin).add(1), (high as u32) << 1) }
}

#[derive(Default)]
pub struct Sensor {
    id: u32,
    stage: u8,
    variant: u8,
    contacts: Contacts,
    frames: u16,
    irq_frames: u16,
    raw: u32,
    info: u32,
    delay: u64,
}

impl Sensor {
    fn wait(&self) {
        let t = ticks();
        while ticks().wrapping_sub(t) < self.delay {
            core::hint::spin_loop();
        }
    }
    fn byte(&self, b: u8) -> u8 {
        let mut r = 0;
        for bit in (0..8).rev() {
            output(CLK, false);
            output(MOSI, b & (1 << bit) != 0);
            self.wait();
            // Sample at the end of the low phase. With software GPIO the
            // slave has already advanced by the time a high-level read returns.
            r = (r << 1) | input(MISO);
            output(CLK, true);
            self.wait();
        }
        r
    }
    fn exchange(&self, command: &[u8], data: &mut [u8]) {
        output(CS, false);
        self.wait();
        for b in command {
            self.byte(*b);
        }
        for b in data {
            *b = self.byte(0);
        }
        output(CS, true);
        self.wait();
    }
    fn probe(&mut self, hz: u64) {
        self.delay = (hz / 2_000_000).max(1);
        // Keep the bootloader's reset level. Only borrow the four SPI pins
        // and IRQ while the controller is responding.
        let pins = [CS, MISO, MOSI, CLK, IRQ];
        let saved =
            pins.map(|p| unsafe { (cfg(p).read_volatile(), cfg(p).add(1).read_volatile() & 2) });
        if saved.iter().any(|(c, _)| c & 0x3c > 4) {
            return;
        }
        for pin in pins {
            let mode = match pin {
                IRQ => 0xc3,
                MISO => 0x80,
                _ => {
                    output(pin, pin != MOSI);
                    0x280
                }
            };
            unsafe {
                cfg(pin).write_volatile(mode);
            }
        }
        self.wait();
        // Set the AHB read pointer to ICID. No writes to the AHB data port.
        self.exchange(&[0xf2, 0, 0xd0, 0, 0, 0x90], &mut []);
        self.exchange(&[0xf2, 0x0c, 0], &mut []);
        let mut id = [0; 4];
        self.exchange(&[0xf3, 8, 0], &mut id);
        self.id = u32::from_le_bytes(id);
        if !self.ready() {
            for (p, (mode, latch)) in pins.into_iter().zip(saved).rev() {
                unsafe {
                    cfg(p).write_volatile(mode);
                }
                output(p, latch != 0);
            }
        }
    }
    fn pause(&self, ms: u64) {
        let start = ticks();
        while ticks().wrapping_sub(start) < super::pm6125::frequency() / 1000 * ms {
            core::hint::spin_loop();
        }
    }
    fn read_at(&self, addr: u32, data: &mut [u8]) {
        let [a, b, c, d] = addr.to_le_bytes();
        self.exchange(&[0xf2, 0, a, b, c, d], &mut []);
        self.exchange(&[0xf2, 0x0c, 0], &mut []);
        self.exchange(&[0xf3, 8, 0], data);
    }
    fn register(&self, addr: u32) -> u32 {
        let mut bytes = [0; 4];
        self.read_at(addr, &mut bytes);
        u32::from_le_bytes(bytes)
    }
    fn set(&self, addr: u32, value: u32) {
        let [a, b, c, d] = addr.to_le_bytes();
        let [w, x, y, z] = value.to_le_bytes();
        self.exchange(&[0xf2, 0, a, b, c, d, w, x, y, z], &mut []);
    }
    fn upload(&self, base: u32, data: &[u8]) -> bool {
        let mut packet = [0; 134];
        packet[0] = 0xf2;
        let mut check = [0; 128];
        for (i, chunk) in data.chunks(128).enumerate() {
            let addr = base + (i * 128) as u32;
            packet[2..6].copy_from_slice(&addr.to_le_bytes());
            packet[6..6 + chunk.len()].copy_from_slice(chunk);
            self.exchange(&packet[..6 + chunk.len()], &mut []);
            self.read_at(addr, &mut check[..chunk.len()]);
            if &check[..chunk.len()] != chunk {
                return false;
            }
        }
        true
    }
    // HX83102E zero-flash startup. Stages are exposed to the USB console.
    // The local build verifies both complete firmware hashes before inclusion.
    fn start(&self, variant: u8) -> u8 {
        let images: &[u8] = include_bytes!(concat!(env!("ARM64_PAIR"), "/himax.bin"));
        if !matches!(variant, 1 | 2) {
            return 1;
        }
        let offset = usize::from(variant - 1) * 0x20000;
        let Some(fw) = images.get(offset..offset + 0x20000) else {
            return 2;
        };
        let state = 0x900000a8;
        self.exchange(&[0xf2, 0x13, 0x31], &mut []);
        self.exchange(&[0xf2, 0x0d, 0x10], &mut []);
        self.set(0x9000005c, 0xa5);
        self.pause(10);
        for _ in 0..5 {
            self.exchange(&[0xf2, 0x31, 0x27], &mut []);
            self.exchange(&[0xf2, 0x32, 0x95], &mut []);
            self.pause(5);
            if self.register(state) & 255 == 12 {
                break;
            }
        }
        if self.register(state) & 255 != 12 {
            return 3;
        }
        self.set(0x80020020, 0);
        self.pause(1);
        self.exchange(&[0xf2, 0x0d, 0x11], &mut []);
        // Twelve fixed ROM table entries. Allow only the code and config
        // SRAM windows, reserving the last overlay for the MCU handshake.
        for (i, part) in fw[0x10400..0x104b0].chunks_exact(16).enumerate() {
            let word = |at| u32::from_le_bytes(part[at..at + 4].try_into().unwrap());
            let (addr, size, source) = (word(0), word(4), word(8));
            if !(i == 0 && addr == 0x20000000 && size == 65536
                || i > 0
                    && addr >= 0x1000472c
                    && addr.checked_add(size).is_some_and(|end| end <= 0x10008c04))
            {
                return 4;
            }
            let Some(data) = fw.get(source as usize..source as usize + size as usize) else {
                return 4;
            };
            if !self.upload(addr, data) {
                return 0x10 + i as u8;
            }
        }
        const HANDSHAKE: u32 = 0x10007ffc;
        const RELOAD: u32 = 0x100072c0;
        self.exchange(&[0xf2, 0x0d, 0x10], &mut []);
        self.set(HANDSHAKE, 0xa55a5aa5);
        if self.register(HANDSHAKE) != 0xa55a5aa5 {
            return 5;
        }
        self.set(0x10007f00, 0x9aa9);
        // HX83102E RawOut selection and sorting mode, both disabled.
        self.set(0x100072ec, 0);
        self.set(0x10007f04, 0);
        self.set(RELOAD, 0);
        self.set(0x9000005c, 0);
        self.pause(10);
        self.exchange(&[0xf2, 0x31, 0], &mut []);
        self.exchange(&[0xf2, 0x32, 0], &mut []);
        for _ in 0..5 {
            self.set(0x90000048, 0xec);
            self.pause(1);
            if self.register(0x90000048) & 0xffff == 0x1ec {
                break;
            }
        }
        for _ in 0..60 {
            self.pause(3);
            if self.register(HANDSHAKE) == 0x11111111 {
                break;
            }
        }
        if self.register(HANDSHAKE) != 0x11111111 {
            return 6;
        }
        self.exchange(&[0xf2, 0x0d, 0x11], &mut []);
        if !self.upload(0x2000b780, &fw[0x1a000..0x1d000]) {
            return 7;
        }
        self.exchange(&[0xf2, 0x0d, 0x10], &mut []);
        self.set(HANDSHAKE, 0x22222222);
        for _ in 0..30 {
            self.pause(10);
            if self.register(RELOAD) & 65535 == 0x72c0 {
                // Notify firmware of AP resume after the zero-flash reload.
                for _ in 0..5 {
                    self.set(0x10007fd0, 0);
                    self.pause(1);
                    if self.register(0x10007fd0) == 0 {
                        return 0;
                    }
                }
                return 9;
            }
        }
        8
    }
    fn ready(&self) -> bool {
        self.id == 0x83102e00
    }
    pub fn poll(&mut self) -> Option<Event> {
        if self.stage != 0 || !self.ready() {
            return None;
        }
        // The stock driver uses an edge IRQ. A level sampled once per
        // terminal tick missed taps, so poll the event stack at 100 Hz.
        if input(IRQ) == 0 {
            self.irq_frames = self.irq_frames.wrapping_add(1);
        }
        let mut data = [0; 68];
        self.exchange(&[0xf3, 0x30, 0], &mut data);
        self.frames = self.frames.wrapping_add(1);

        let sum = |len| data[..len].iter().fold(0u8, |s, v| s.wrapping_add(*v));
        let raw = u32::from_be_bytes(data[..4].try_into().unwrap());
        // Retain a possible contact across subsequent idle frames.
        if self.raw == 0 || self.raw == u32::MAX || (raw != 0 && raw != u32::MAX) {
            self.raw = raw;
            self.info = u32::from_be_bytes([data[52], sum(56), sum(68), data[55]]);
        }
        self.contacts.sample(&data)
    }
    pub fn initialize(&mut self, hz: u64, variant: u8) {
        if !self.ready() {
            self.variant = variant;
            self.probe(hz);
            if self.ready() {
                self.stage = self.start(variant);
            }
        }
    }

    pub fn status(&self, query: u8) -> [u8; 20] {
        let mut s = *b"00000000 00 00000000";
        s[9] += input(RESET);
        s[10] += input(IRQ);
        let last = self
            .contacts
            .last
            .map(|(x, y)| (u32::from(x) << 16) | u32::from(y))
            .unwrap_or(self.raw);
        let values = if self.ready() && self.stage != 0 {
            (
                self.id,
                (u32::from(self.variant) << 24)
                    | (u32::from(self.stage) << 16)
                    | (self.register(0x900000a8) & 0xffff),
            )
        } else if self.ready() && query == b'I' {
            (self.register(0x10007004), self.register(0x100070f8))
        } else if self.ready() && query == b'M' {
            (self.register(0x900000a8), self.register(0x10007fd0))
        } else if self.ready() && query == b'F' {
            (self.register(0x100072c0), self.register(0x900000f8))
        } else if self.ready() && query == b'D' {
            (self.register(0x10007f40), self.register(0x10007ffc))
        } else if query == b'S' {
            (
                (u32::from(self.irq_frames) << 16) | u32::from(self.frames),
                self.info,
            )
        } else {
            (self.id, last)
        };
        for (start, v) in [(0, values.0), (12, values.1)] {
            for i in 0..8 {
                s[start + i] = b"0123456789ABCDEF"[((v >> (28 - 4 * i)) & 15) as usize];
            }
        }
        s
    }
}
