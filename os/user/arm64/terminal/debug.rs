//! USB control requests for the local debug console. No arbitrary memory access.
use super::controls::Key;
use super::display;
#[cfg(not(test))]
const LIMIT: usize = dcpu32_programs::tablet::COMMAND_BYTES;
#[cfg(test)]
const LIMIT: usize = 96;
pub const LINE_BYTES: usize = LIMIT + 2;

// Each run packs an 8-bit repetition count and the framebuffer RGB value.
// Capture once so a clock tick during the USB transfer cannot tear the frame.
fn capture(output: &mut [u32]) -> usize {
    let mut used = 0;
    let mut run: u32 = 0;
    for pixel in display::pixels() {
        let rgb = pixel & 0x00ff_ffff;
        if run >> 24 == 255 || run & 0x00ff_ffff != rgb {
            if run != 0 {
                if used == output.len() {
                    return 0;
                }
                output[used] = run;
                used += 1;
            }
            run = rgb;
        }
        run += 1 << 24;
    }
    if used == output.len() {
        return 0;
    }
    output[used] = run;
    used + 1
}

// Lab-only VID/PID. A vendor interface with no non-control endpoints.
const DEVICE: &[u8] = &[
    18, 1, 0, 2, 0, 0, 0, 64, 0x09, 0x12, 0x01, 0, 2, 1, 0, 0, 0, 1,
];
const CONFIG: &[u8] = &[9, 2, 18, 0, 1, 1, 0, 0x80, 50, 9, 4, 0, 0, 0, 0xff, 0, 0, 0];
const QUALIFIER: &[u8] = &[10, 6, 0, 2, 0, 0, 0, 64, 1, 0];

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Action {
    Line([u8; LINE_BYTES], usize),
    Key(Key),
    Bootloader,
    Break,
    Step,
    Continue,
}

#[derive(Debug, PartialEq)]
pub enum Reply {
    Send(usize),
    Receive(usize),
    Address(u8),
    Ack,
    Control(Action),
    Stall,
}

#[cfg(not(test))]
#[used]
#[link_section = ".build_id"]
static BUILD: [u8; 8] = *include_bytes!(concat!(env!("ARM64_PAIR"), "/build.id"));
#[cfg(test)]
const BUILD: [u8; 8] = *b"TESTONLY";

pub struct Console {
    capture: &'static mut [u32],
    runs: usize,
    generation: u16,
    line: [u8; LINE_BYTES],
    typed: usize,
    proof: Option<[u8; 16]>,
    next: u16,
    difference: u16,
    pub upload_enabled: bool,
    uploaded: usize,
    pub authorized: bool,
    pub reset_supported: bool,
    pub stopped: u8,
    fault: Option<[u8; 3]>,
    pub registers: [u64; 36],
    pub trace: [u64; 12],
    pub calls: u64,
    log: [u8; 1024],
    end: u32,
    used: u32,
    pub configured: bool,
}
impl Console {
    pub fn new() -> Self {
        Self {
            capture: &mut [],
            runs: 0,
            generation: 0,
            line: [0; LINE_BYTES],
            typed: 0,
            proof: None,
            next: 0,
            difference: 0,
            upload_enabled: false,
            uploaded: 0,
            authorized: false,
            reset_supported: false,
            stopped: 0,
            fault: None,
            registers: [0; 36],
            trace: [0; 12],
            calls: 0,
            log: [0; 1024],
            end: 0,
            used: 0,
            configured: false,
        }
    }
    pub fn with_capture(mut self, buffer: &'static mut [u32]) -> Self {
        self.capture = buffer;
        self
    }
    pub fn disconnect(&mut self) {
        self.uploaded = 0;
        self.runs = 0;
        self.typed = 0;
        self.configured = false;
        self.authorized = false;
        self.proof = None;
    }
    fn challenge(&mut self, out: &mut [u8; 64]) {
        self.uploaded = 0;
        self.runs = 0;
        self.typed = 0;
        self.authorized = false;
        self.next = 0;
        self.difference = 0;
        let mut nonce = [0u8; 16];
        nonce[..8].copy_from_slice(&BUILD);
        #[cfg(not(test))]
        {
            nonce[8..].copy_from_slice(&super::pm6125::ticks().to_le_bytes());
            self.proof = Some(super::request::proof(
                include_bytes!(concat!(env!("ARM64_PAIR"), "/monitor.key")),
                &nonce,
            ));
        }
        #[cfg(test)]
        {
            self.proof = Some([0xab; 16]);
        }
        out[..4].copy_from_slice(b"DCM2");
        out[4..20].copy_from_slice(&nonce);
    }
    pub fn take_upload(&mut self) -> usize {
        core::mem::take(&mut self.uploaded)
    }
    pub fn received(&mut self, index: usize, bytes: *const u8) {
        #[cfg(not(test))]
        unsafe {
            super::loader::receive(index, bytes)
        }
        #[cfg(test)]
        let _ = bytes;
        self.uploaded = index + 1;
    }
    pub fn put(&mut self, byte: u8) {
        self.log[self.end as usize % self.log.len()] = byte;
        self.end = self.end.wrapping_add(1);
        self.used = (self.used + 1).min(self.log.len() as u32);
    }
    pub fn handoff_fault(&mut self, cpu: u8, stage: u8, affinity: u8) {
        self.fault = Some([cpu, stage, affinity]);
    }

    pub fn setup(&mut self, s: [u8; 8], out: &mut [u8; 64]) -> Reply {
        let value = u16::from_le_bytes([s[2], s[3]]);
        let index = u16::from_le_bytes([s[4], s[5]]);
        let length = u16::from_le_bytes([s[6], s[7]]) as usize;
        // The outstanding log read is the only permitted operation during
        // the terminal reset countdown. No saved user state can be resumed.
        if let Some(report) = self.fault {
            if !self.configured || !self.authorized || s[..2] != [0xc0, 0x51] || length != 64 {
                return Reply::Stall;
            }
            out[..4].copy_from_slice(b"DCHF");
            out[4..7].copy_from_slice(&report);
            out[7] = 0;
            return Reply::Send(8);
        }
        let config = [self.configured as u8];
        let data: &[u8] = match (s[0], s[1], value, index, length) {
            (0, 5, a @ 0..=127, 0, 0) if !self.configured => return Reply::Address(a as u8),
            (0, 9, n @ 0..=1, 0, 0) => {
                self.disconnect();
                self.configured = n == 1;
                return Reply::Ack;
            }
            (0x80, 6, 0x100, 0, _) => DEVICE,
            (0x80, 6, 0x200, 0, _) => CONFIG,
            (0x80, 6, 0x600, 0, _) => QUALIFIER,
            (0x80, 6, 0x700, 0, 1..) => {
                let n = length.min(CONFIG.len());
                out[..n].copy_from_slice(&CONFIG[..n]);
                out[1] = 7;
                return Reply::Send(n);
            }
            (0x80, 8, 0, 0, 1) => &config,
            (0x80..=0x82, 0, 0, 0, 2) => &[0, 0],
            (0x81, 10, 0, 0, 1) if self.configured => &[0],
            (0xc0, 0x53, 0, 0, 20) if self.configured => {
                self.challenge(out);
                return Reply::Send(20);
            }
            (0x40, 0x54, word, part @ 0..=7, 0)
                if self.configured && self.proof.is_some() && self.next == part =>
            {
                let offset = part as usize * 2;
                let proof = self.proof.as_ref().unwrap();
                self.difference |= u16::from_le_bytes([proof[offset], proof[offset + 1]]) ^ word;
                self.next += 1;
                if self.next == 8 {
                    self.proof = None;
                    self.authorized = self.difference == 0;
                }
                return Reply::Ack;
            }
            (0xc0, 0x55, 0, 0, 24) if self.configured => {
                out[..4].copy_from_slice(b"DCM2");
                out[4] = self.authorized as u8;
                out[5] = self.stopped;
                out[6] = self.reset_supported as u8;
                out[7] = 0;
                out[8..16].copy_from_slice(&BUILD);
                out[16..24].copy_from_slice(&self.calls.to_le_bytes());
                return Reply::Send(24);
            }
            (0x40 | 0xc0, _, _, _, _) if !self.configured || !self.authorized => {
                return Reply::Stall
            }
            (0x40, 0x5c, n, 0, 2048)
                if self.upload_enabled
                    && self.stopped == 0
                    && n < 1024
                    && (n == 0 || n as usize == self.uploaded) =>
            {
                if n == 0 {
                    self.uploaded = 0;
                }
                return Reply::Receive(n as usize);
            }
            (0xc0, 0x5a, 0, 0, 16) => {
                self.generation = self.generation.wrapping_add(1);
                self.runs = capture(self.capture);
                out[..4].copy_from_slice(b"DCS1");
                out[4..6].copy_from_slice(&(display::WIDTH as u16).to_le_bytes());
                out[6..8].copy_from_slice(&(display::HEIGHT as u16).to_le_bytes());
                out[8..10].copy_from_slice(&self.generation.to_le_bytes());
                out[10..12].fill(0);
                out[12..16].copy_from_slice(&(self.runs as u32).to_le_bytes());
                return Reply::Send(16);
            }
            (0xc0, 0x5b, page, 0, 60) => {
                let start = page as usize * 14;
                if start >= self.runs {
                    return Reply::Stall;
                }
                out[..2].copy_from_slice(&self.generation.to_le_bytes());
                out[2..4].copy_from_slice(&page.to_le_bytes());
                out[4..60].fill(0);
                for (bytes, word) in out[4..60]
                    .chunks_exact_mut(4)
                    .zip(&self.capture[start..self.runs])
                {
                    bytes.copy_from_slice(&word.to_le_bytes());
                }
                return Reply::Send(60);
            }
            (0xc0, 0x59, 0, 0, 4) => {
                out[..4].copy_from_slice(&self.end.to_le_bytes());
                return Reply::Send(4);
            }
            (0x40, 0x58, byte, offset, 0) if self.stopped == 0 => {
                if offset as usize != self.typed {
                    self.typed = 0;
                    return Reply::Stall;
                }
                match byte {
                    32..=126 | 128..=255 if self.typed < LIMIT => {
                        self.typed += 1;
                        self.line[self.typed] = byte as u8;
                        return Reply::Ack;
                    }
                    10 if self.typed > 0 => {
                        let len = self.typed + 2;
                        self.typed = 0;
                        if !core::str::from_utf8(&self.line[1..len - 1])
                            .is_ok_and(|s| !s.chars().any(char::is_control))
                        {
                            return Reply::Stall;
                        }
                        // Distinguish typed lines from single-letter button events.
                        self.line[0] = b':';
                        self.line[len - 1] = b'\n';
                        return Reply::Control(Action::Line(self.line, len));
                    }
                    _ => {
                        self.typed = 0;
                        return Reply::Stall;
                    }
                }
            }
            (0xc0, 0x56, page @ 0..=7, 0, 48) => {
                let (data, index): (&[u64], usize) = if page < 6 {
                    (&self.registers, page as usize)
                } else {
                    (&self.trace, page as usize - 6)
                };
                for (bytes, word) in out[..48].chunks_exact_mut(8).zip(&data[index * 6..]) {
                    bytes.copy_from_slice(&word.to_le_bytes());
                }
                return Reply::Send(48);
            }
            (0x40, 0x57, 1, 0, 0) if self.reset_supported => {
                return Reply::Control(Action::Bootloader)
            }
            (0x40, 0x57, 2, 0, 0) if self.stopped == 0 => return Reply::Control(Action::Break),
            (0x40, 0x57, 3, 0, 0) if self.stopped == 1 => return Reply::Control(Action::Step),
            (0x40, 0x57, 4, 0, 0) if self.stopped == 1 => return Reply::Control(Action::Continue),
            (0x40, 0x52, 1..=3, 0, 0) if self.stopped == 0 => {
                return Reply::Control(Action::Key(match value {
                    1 => Key::Up,
                    2 => Key::Down,
                    _ => Key::Power,
                }))
            }
            (0xc0, 0x51, _, _, 64) if self.configured => {
                let cursor = u32::from(value) | (u32::from(index) << 16);
                let pending = self.end.wrapping_sub(cursor).min(self.used);
                let start = self.end.wrapping_sub(pending);
                out[..4].copy_from_slice(b"DC32");
                out[4..8].copy_from_slice(&start.to_le_bytes());
                let n = pending.min(52) as usize;
                for i in 0..n {
                    out[8 + i] = self.log[(start as usize + i) % self.log.len()];
                }
                return Reply::Send(8 + n);
            }
            _ => return Reply::Stall,
        };
        let n = length.min(data.len());
        if n == 0 {
            return Reply::Stall;
        }
        out[..n].copy_from_slice(&data[..n]);
        Reply::Send(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn screenshot_is_scoped_to_one_authenticated_capture() {
        let mut dev = Console::new().with_capture(Box::leak(Box::new([0; 3])));
        dev.configured = true;
        let mut out = [0; 64];
        let header = [192, 0x5a, 0, 0, 0, 0, 16, 0];
        let page = [192, 0x5b, 0, 0, 0, 0, 60, 0];
        assert_eq!(dev.setup(header, &mut out), Reply::Stall);
        dev.authorized = true;
        assert_eq!(dev.setup(page, &mut out), Reply::Stall);
        assert_eq!(dev.setup(header, &mut out), Reply::Send(16));
        assert_eq!(&out[12..16], &3u32.to_le_bytes());
        assert_eq!(dev.setup(page, &mut out), Reply::Send(60));
        assert_eq!(
            &out[..16],
            &[1, 0, 0, 0, 0x56, 0x34, 0x12, 255, 0x56, 0x34, 0x12, 44, 0x33, 0x22, 0x11, 1]
        );
        assert_eq!(&out[16..60], &[0; 44]);
        assert_eq!(
            dev.setup([192, 0x5b, 1, 0, 0, 0, 60, 0], &mut out),
            Reply::Stall
        );
        dev.disconnect();
        assert_eq!(dev.setup(page, &mut out), Reply::Stall);
        assert_eq!(capture(&mut [0; 2]), 0);
    }
    #[test]
    fn line_requires_pairing_order_and_explicit_submit() {
        let mut dev = Console::new();
        dev.configured = true;
        let send =
            |dev: &mut Console, ch, pos| dev.setup([64, 0x58, ch, 0, pos, 0, 0, 0], &mut [0; 64]);
        assert_eq!(send(&mut dev, b'p', 0), Reply::Stall);
        dev.authorized = true;
        assert_eq!(send(&mut dev, b'p', 0), Reply::Ack);
        assert_eq!(send(&mut dev, 10, 2), Reply::Stall);
        assert_eq!(send(&mut dev, 10, 1), Reply::Stall);
        assert_eq!(send(&mut dev, 27, 0), Reply::Stall);
        for i in 0..LIMIT as u8 {
            assert_eq!(send(&mut dev, b'x', i), Reply::Ack);
        }
        assert_eq!(send(&mut dev, b'x', LIMIT as u8), Reply::Stall);
        assert_eq!(send(&mut dev, b'p', 0), Reply::Ack);
        dev.disconnect();
        dev.configured = true;
        dev.authorized = true;
        assert_eq!(send(&mut dev, 10, 1), Reply::Stall);
        assert_eq!(send(&mut dev, b'p', 0), Reply::Ack);
        let Reply::Control(Action::Line(line, len)) = send(&mut dev, 10, 1) else {
            panic!()
        };
        assert_eq!(&line[..len], b":p\n");
        assert_eq!(send(&mut dev, 0xd1, 0), Reply::Ack);
        assert_eq!(send(&mut dev, 10, 1), Reply::Stall);
        for (i, &byte) in "Ёж".as_bytes().iter().enumerate() {
            assert_eq!(send(&mut dev, byte, i as u8), Reply::Ack);
        }
        let Reply::Control(Action::Line(line, len)) = send(&mut dev, 10, 4) else {
            panic!()
        };
        assert_eq!(&line[..len], ":Ёж\n".as_bytes());
    }
    #[test]
    fn upload_requires_an_authenticated_ordered_transfer() {
        let mut dev = Console::new();
        dev.configured = true;
        dev.upload_enabled = true;
        let send = |d: &mut Console, i| d.setup([0x40, 0x5c, i, 0, 0, 0, 0, 8], &mut [0; 64]);
        assert_eq!(send(&mut dev, 0), Reply::Stall);
        dev.authorized = true;
        assert_eq!(send(&mut dev, 1), Reply::Stall);
        assert_eq!(send(&mut dev, 0), Reply::Receive(0));
        assert_eq!(send(&mut dev, 1), Reply::Stall);
        dev.received(0, core::ptr::null());
        assert_eq!(send(&mut dev, 1), Reply::Receive(1));
        dev.disconnect();
        assert_eq!(dev.take_upload(), 0);
    }
    #[test]
    fn reset_report_allows_only_authenticated_log_reads() {
        let mut dev = Console::new();
        let mut out = [0; 64];
        dev.configured = true;
        dev.handoff_fault(5, 2, 1);
        let read = [0xc0, 0x51, 123, 0, 0, 0, 64, 0];
        assert_eq!(dev.setup(read, &mut out), Reply::Stall);
        dev.authorized = true;
        assert_eq!(dev.setup(read, &mut out), Reply::Send(8));
        assert_eq!(&out[..8], b"DCHF\x05\x02\x01\0");
        for request in [0x52, 0x57, 0x58] {
            assert_eq!(dev.setup([0x40, request, 1, 0, 0, 0, 0, 0], &mut out), Reply::Stall);
        }
    }

    #[test]
    fn enumeration_and_controls() {
        let mut dev = Console::new();
        let mut buf = [0; 64];
        let key = [0x40, 0x52, 3, 0, 0, 0, 0, 0];
        assert_eq!(dev.setup(key, &mut buf), Reply::Stall);
        assert_eq!(
            dev.setup([128, 6, 0, 1, 0, 0, 8, 0], &mut buf),
            Reply::Send(8)
        );
        assert_eq!(&buf[..8], &DEVICE[..8]);
        assert_eq!(
            dev.setup([0, 5, 128, 0, 0, 0, 0, 0], &mut buf),
            Reply::Stall
        );
        assert_eq!(
            dev.setup([0, 5, 12, 0, 0, 0, 0, 0], &mut buf),
            Reply::Address(12)
        );
        assert_eq!(
            dev.setup([128, 6, 0, 2, 0, 0, 255, 255], &mut buf),
            Reply::Send(18)
        );
        assert_eq!(&buf[..18], CONFIG);
        assert_eq!(dev.setup([0, 9, 1, 0, 0, 0, 0, 0], &mut buf), Reply::Ack);
        assert_eq!(dev.setup(key, &mut buf), Reply::Stall);
        dev.authorized = true;
        assert_eq!(
            dev.setup(key, &mut buf),
            Reply::Control(Action::Key(Key::Power))
        );
        assert_eq!(
            dev.setup([64, 0x52, 4, 0, 0, 0, 0, 0], &mut buf),
            Reply::Stall
        );
        assert_eq!(dev.setup([0, 9, 0, 0, 0, 0, 0, 0], &mut buf), Reply::Ack);
        assert_eq!(dev.setup(key, &mut buf), Reply::Stall);
    }
    #[test]
    fn log_overrun_and_replay() {
        let mut dev = Console::new();
        dev.configured = true;
        dev.authorized = true;
        for i in 0..1050 {
            dev.put(i as u8);
        }
        let mut buf = [0; 64];
        for cursor in [0, 26, 26] {
            assert_eq!(
                dev.setup([192, 81, cursor, 0, 0, 0, 64, 0], &mut buf),
                Reply::Send(60)
            );
            assert_eq!(&buf[..8], b"DC32\x1a\0\0\0");
            assert_eq!(&buf[8..60], &(26..78).collect::<Vec<_>>());
        }
        assert_eq!(
            dev.setup([192, 81, 26, 4, 0, 0, 64, 0], &mut buf),
            Reply::Send(8)
        );
    }
}

#[test]
fn pairing_and_permissions() {
    let mut dev = Console::new();
    dev.configured = true;
    dev.reset_supported = true;
    let mut buf = [0; 64];
    let reset = [64, 0x57, 1, 0, 0, 0, 0, 0];
    for wrong in [1, 0] {
        assert_eq!(
            dev.setup([192, 0x53, 0, 0, 0, 0, 20, 0], &mut buf),
            Reply::Send(20)
        );
        assert_eq!(dev.setup(reset, &mut buf), Reply::Stall);
        for part in 0..8 {
            assert_eq!(
                dev.setup(
                    [
                        64,
                        0x54,
                        0xab ^ if part == 3 { wrong } else { 0 },
                        0xab,
                        part,
                        0,
                        0,
                        0
                    ],
                    &mut buf
                ),
                Reply::Ack
            );
        }
        assert_eq!(dev.authorized, wrong == 0);
    }
    assert_eq!(
        dev.setup(reset, &mut buf),
        Reply::Control(Action::Bootloader)
    );
    assert_eq!(
        dev.setup([64, 0x57, 3, 0, 0, 0, 0, 0], &mut buf),
        Reply::Stall
    );
    dev.disconnect();
    assert_eq!(dev.setup(reset, &mut buf), Reply::Stall);
}

// Keep the command echo out of the USB response, as for the FDT probe.
pub fn smmu_reply(out: &mut [u8; LINE_BYTES], bank: bool, words: Option<[u32; 7]>) -> usize {
    if let Some(words) = words {
        if bank {
            return hex_reply(out, b"NF=00000000 CB=00000000 VA=00000000 S=00000000 A=00000000 T=00000000 FS=00000000\n", words);
        }
        return hex_reply(out, b"UI0=00000000 I1=00000000 I2=00000000 CR=00000000 FS=00000000 S0=00000000 S1=00000000\n", words);
    }
    let msg: &[u8] = if bank { b"NGPU bank unavailable\n" } else { b"USMMU clocks unavailable\n" };
    out[..msg.len()].copy_from_slice(msg);
    msg.len()
}

pub fn clock_reply(out: &mut [u8; LINE_BYTES], start: bool, words: [u32; 7]) -> usize {
    let n = hex_reply(out, b"JRC=00000000 BUS=00000000 GXO=00000000 XO=00000000 SRC=00000000 M=00000000 G=00000000\n", words);
    if start { out[0] = b'K'; }
    n
}

pub fn gpu_sample(out: &mut [u8; LINE_BYTES], words: Option<[u32; 3]>) -> usize {
    if let Some(words) = words {
        return hex_reply(out, b"BRBBM=00000000 T0=00000000 T1=00000000\n", words);
    }
    let msg = b"BGPU clocks required\n";
    out[..msg.len()].copy_from_slice(msg);
    msg.len()
}

pub fn gpucc_reply(out: &mut [u8; LINE_BYTES], words: Option<[u32; 7]>) -> usize {
    let Some(words) = words else {
        let msg = b"CGPUCC unavailable\n";
        out[..msg.len()].copy_from_slice(msg);
        return msg.len();
    };
    let template = b"CCX=00000000 HW=00000000 GX=00000000 AHB=00000000 GFX=00000000 CFG=00000000 GMU=00000000\n";
    hex_reply(out, template, words)
}

pub fn rpm_reply(out: &mut [u8; LINE_BYTES], words: Option<[u32; 4]>) -> usize {
    let Some(words) = words else {
        let msg = b"RRPM unavailable\n";
        out[..msg.len()].copy_from_slice(msg);
        return msg.len();
    };
    hex_reply(out, b"RTX=00000000 LEN=00000000 RX=00000000 LEN=00000000\n", words)
}

pub fn rpm_headers(out: &mut [u8; LINE_BYTES], words: [u32; 8]) -> usize {
    hex_reply(out, b"HA=00000000 B=00000000 C=00000000 D=00000000 E=00000000 F=00000000 G=00000000 H=00000000\n", words)
}

pub fn hex_reply<const N: usize>(out: &mut [u8; LINE_BYTES], template: &[u8], words: [u32; N]) -> usize {
    out[..template.len()].copy_from_slice(template);
    for (field, word) in out[..template.len()].split_mut(|b| *b == b'=').skip(1).zip(words) {
        for (i, digit) in field[..8].iter_mut().enumerate() {
            *digit = b"0123456789ABCDEF"[((word >> (28 - i * 4)) & 15) as usize];
        }
    }
    template.len()
}

#[test]
fn gpucc_console_response() {
    let mut out = [0; LINE_BYTES];
    let len = gpucc_reply(&mut out, Some([0x80000001, 2, 3, 4, 5, 6, 0xabcdef01]));
    assert_eq!(&out[..len], b"CCX=80000001 HW=00000002 GX=00000003 AHB=00000004 GFX=00000005 CFG=00000006 GMU=ABCDEF01\n");
    let len = gpucc_reply(&mut out, None);
    assert_eq!(&out[..len], b"CGPUCC unavailable\n");
}

struct Buffer<'a>(&'a mut [u8], usize);
impl core::fmt::Write for Buffer<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.1 + s.len();
        self.0.get_mut(self.1..end).ok_or(core::fmt::Error)?.copy_from_slice(s.as_bytes());
        self.1 = end;
        Ok(())
    }
}

pub fn core_reply(out: &mut [u8; LINE_BYTES], words: [u32; 8]) -> usize {
    hex_reply(out, b"0=00000000 1=00000000\n2=00000000 3=00000000\n4=00000000 5=00000000\n6=00000000 7=00000000", words)
}

pub fn charger_reply(out: &mut [u8; LINE_BYTES], words: [u32; 8]) -> usize {
    use core::fmt::Write;
    let mut buf = Buffer(out, 0);
    for (addr, fields) in ["6A", "\n6B"].into_iter().zip(words.chunks_exact(3)) {
        buf.write_str(addr).unwrap();
        for (label, &value) in ["=", " ID=", " ST="].into_iter().zip(fields) {
            buf.write_str(label).unwrap();
            if value <= 255 { write!(buf, "{value:02X}").unwrap(); }
            else { buf.write_str("--").unwrap(); }
        }
    }
    buf.1
}

#[test]
fn diagnostics_fit_tablet_history() {
    let mut out = [0; LINE_BYTES];
    let n = core_reply(&mut out, [0x51af8014; 8]);
    assert_eq!(out[..n].split(|&c| c == b'\n').map(|l| l.len()).collect::<Vec<_>>(), [21; 4]);
    assert!(out[..n].ends_with(b"7=51AF8014"));
    let n = charger_reply(&mut out, [0, 0x4c, 0x1e, u32::MAX, u32::MAX, u32::MAX, 0, 0]);
    assert_eq!(&out[..n], b"6A=00 ID=4C ST=1E\n6B=-- ID=-- ST=--");
    let mut out = [0; 72];
    let n = health_reply(&mut out, 376, [1516800, 2208000], [0; 2]);
    assert!(out[..n].split(|&c| c == b'\n').all(|line| line.len() <= 23));
}

pub fn battery_reply(out: &mut [u8; 72], soc: u32, mv: u32, ma: i32, phase: u32) -> usize {
    use core::fmt::Write;
    let mut buf = Buffer(out, 0);
    if soc <= 100 {
        write!(buf, "{soc}% {mv} mV {ma} mA").unwrap();
    } else {
        buf.write_str("Battery n/a").unwrap();
    }
    buf.write_str(match phase {
        0 => "\nIdle", 1 => "\nPrecharge", 2 => "\nCharging", 3 => "\nDone", _ => "\nCharger n/a",
    }).unwrap();
    buf.1
}

#[test]
fn battery_states_are_independent() {
    let mut out = [0; 72];
    let n = battery_reply(&mut out, 65, 3900, -31, u32::MAX);
    assert_eq!(&out[..n], b"65% 3900 mV -31 mA\nCharger n/a");
    let n = battery_reply(&mut out, u32::MAX, 0, 0, 2);
    assert_eq!(&out[..n], b"Battery n/a\nCharging");
}

pub fn health_reply(out: &mut [u8; 72], temp: i32, khz: [u32; 2], modes: [u32; 2]) -> usize {
    use core::fmt::Write;
    let mut buf = Buffer(out, 0);
    if temp == i32::MIN {
        buf.write_str("TSENS n/a").unwrap();
    } else {
        let abs = temp.unsigned_abs();
        let sign = if temp < 0 { "-" } else { "" };
        write!(buf, "TSENS {sign}{}.{} C", abs / 10, abs % 10).unwrap();
    }
    buf.write_str("\nreq kHz").unwrap();
    for (rate, mode) in khz.into_iter().zip(modes) {
        if rate == 0 {
            buf.write_str(match mode { 1 => " off", 2 => " alt", _ => " n/a" }).unwrap();
        }
        else { write!(buf, " {rate}").unwrap(); }
    }
    buf.1
}

#[test]
fn health_units_and_missing_values() {
    let mut out = [0; 72];
    let n = health_reply(&mut out, -1, [0, 1920000], [0; 2]);
    assert_eq!(&out[..n], b"TSENS -0.1 C\nreq kHz n/a 1920000");
    let n = health_reply(&mut out, i32::MIN, [0; 2], [1, 2]);
    assert_eq!(&out[..n], b"TSENS n/a\nreq kHz off alt");
    let n = health_reply(&mut out, i32::MIN, [0; 2], [0; 2]);
    assert_eq!(&out[..n], b"TSENS n/a\nreq kHz n/a n/a");
}
