//! Single EP0 peripheral, polling. Requires loader-provided USB2 PHY,
//! external clocks and identity DMA. Only selects clocks inside the USB block.
use super::debug::{Action, Console, Reply};
#[cfg(not(test))]
use super::pm6125::{frequency, ticks};
#[cfg(not(test))]
use core::arch::asm;
use core::ptr;
#[cfg(test)]
use tests::{barrier, frequency, read, ticks, write};

const BASE: usize = 0x04e00000;
const GCTL: usize = 0xc110;
const DISABLE_GATING: u32 = 1;
const HS_CTRL: usize = 0xf8810;
const SW_SESSVLD_SEL: u32 = 1 << 28;
const UTMI_OTG_VBUS_VALID: u32 = 1 << 20;
const QSCRATCH: usize = 0xf8808;
const PIPE_DISABLE: u32 = 1 << 8;
const UTMI_SELECT: u32 = 1 | (1 << 3); // PIPE_UTMI_CLK_SEL and PIPE3_PHYSTATUS_SW
const CFG: usize = 0xc700;
const CTL: usize = 0xc704;
const STATUS: usize = 0xc70c;
const COUNT: usize = 0xc40c;
const RUN: u32 = 1 << 31;
const RESET: u32 = 1 << 30;
const NOT_READY: u32 = 1 << 29;
const HALTED: u32 = 1 << 22;
const PHY: usize = 0xc200;
const USB2_SLEEP: u32 = (1 << 6) | (1 << 8); // SUSPHY and ENBLSLPM
const LINK_REQUEST: u32 = 0xf << 5;
type Result<T> = core::result::Result<T, [u8; 23]>;

fn message(text: &[u8]) -> [u8; 23] {
    let mut line = [b' '; 23];
    line[..text.len()].copy_from_slice(text);
    line
}

fn diagnostic(stage: &[u8], value: u32) -> [u8; 23] {
    let mut line = message(stage);
    for (i, digit) in line[15..].iter_mut().enumerate() {
        *digit = b"0123456789ABCDEF"[((value >> (28 - 4 * i)) & 15) as usize];
    }
    line
}

#[cfg(not(test))]
fn barrier() {
    unsafe { asm!("dsb sy", options(nostack)) }
}
#[cfg(not(test))]
fn read(addr: usize) -> u32 {
    unsafe { ptr::read_volatile(addr as *const u32) }
}
fn reg(off: usize) -> u32 {
    read(BASE + off)
}
#[cfg(not(test))]
fn write(off: usize, v: u32) {
    unsafe { ptr::write_volatile((BASE + off) as *mut u32, v) }
    barrier()
}
fn update(off: usize, mask: u32, value: u32) {
    write(off, (reg(off) & !mask) | value)
}
fn wait_clear(off: usize, mask: u32, stage: &[u8], ms: u64) -> Result<()> {
    let start = ticks();
    let timeout = frequency() * ms / 1000;
    loop {
        let v = reg(off);
        if v & mask == 0 {
            return Ok(());
        }
        if ticks().wrapping_sub(start) >= timeout {
            return Err(diagnostic(stage, v));
        }
    }
}

// DWC_usb31 1.90a+ synchronizes clocks before clearing CSFTRST.
// Earlier revisions require the settling interval after it clears.
fn reset(usb31: bool) -> Result<()> {
    let early = usb31 && reg(0xc1a0) < 0x3139302a;
    update(PHY, USB2_SLEEP, 0);
    update(CTL, RUN | LINK_REQUEST, RESET);
    wait_clear(CTL, RESET, b"USB reset", if usb31 { 200 } else { 50 })?;
    if early {
        let start = ticks();
        let settle = frequency() / 20;
        while ticks().wrapping_sub(start) < settle {
            core::hint::spin_loop();
        }
    }
    wait_clear(STATUS, NOT_READY, b"USB post-reset", 50)?;
    // Endpoint commands need both sleep bits clear, even after reset.
    update(PHY, USB2_SLEEP, 0);
    Ok(())
}
fn settle_mux() {
    let start = ticks();
    let delay = frequency().div_ceil(10_000);
    while ticks().wrapping_sub(start) < delay {
        core::hint::spin_loop();
    }
}

// Qualcomm HS-only glue. DWC3 is halted here. Never use the missing
// SuperSpeed PIPE clock while loading endpoint configuration.
fn select_utmi() -> Result<()> {
    update(GCTL, 0, DISABLE_GATING);
    if reg(GCTL) & DISABLE_GATING == 0 {
        return Err(diagnostic(b"USB gating", reg(GCTL)));
    }
    let mask = PIPE_DISABLE | UTMI_SELECT;
    if reg(QSCRATCH) & mask != UTMI_SELECT {
        update(QSCRATCH, 0, PIPE_DISABLE);
        settle_mux();
        update(QSCRATCH, 0, UTMI_SELECT);
        settle_mux();
        update(QSCRATCH, PIPE_DISABLE, 0);
    }
    let final_cfg = reg(QSCRATCH);
    if final_cfg & mask != UTMI_SELECT {
        return Err(diagnostic(b"USB mux", final_cfg));
    }
    Ok(())
}

fn cmd(ep: usize, command: u32, p0: u32, p1: u32) -> Result<()> {
    let base = 0xc800 + 16 * ep;
    write(base, 0);
    write(base + 4, p1);
    write(base + 8, p0);
    write(base + 12, command | 1 << 10);
    let stage = if ep == 0 {
        b"USB EP0 OUT"
    } else {
        b"USB EP0 IN "
    };
    wait_clear(base + 12, 1 << 10, stage, 50)?;
    if reg(base + 12) & 0xf000 != 0 {
        return Err(diagnostic(stage, reg(base + 12)));
    }
    Ok(())
}

// The linker and tablet identity map reserve one non-cacheable page for DMA.
#[repr(C, align(4096))]
struct Dma {
    events: [u32; 256],
    trb: [u32; 4],
    setup: [u8; 8],
    data: [u8; 64],
    upload: [u8; 2048],
}
#[link_section = ".dma"]
static mut DMA: Dma = Dma {
    events: [0; 256],
    trb: [0; 4],
    setup: [0; 8],
    data: [0; 64],
    upload: [0; 2048],
};
fn transfer(ep: usize, kind: u32, len: usize) -> Result<()> {
    unsafe {
        let trb = &raw mut DMA.trb;
        let addr = if kind == 2 {
            (&raw mut DMA.setup) as u32
        } else if ep == 0 && kind == 5 {
            (&raw mut DMA.upload) as u32
        } else {
            (&raw mut DMA.data) as u32
        };
        ptr::write_volatile(trb, [addr, 0, len as u32, (kind << 4) | 0xc03]);
        barrier();
        cmd(ep, 6, 0, trb as u32)
    }
}
enum Phase {
    Setup,
    Data,
    Receive(usize),
    WaitStatus(usize),
    OutStatus,
    Status(usize),
}
pub struct Port {
    head: usize,
    events: u32,
    last_event: u32,
    last_setup: u32,
    phase: Phase,
    pending: Option<Action>,
}
impl Port {
    pub fn start(mut report: impl FnMut(usize, &[u8; 23])) -> Result<Self> {
        if read(0x141a004) & (1 << 31) == 0 {
            return Err(message(b"USB power off"));
        }
        for (addr, reason) in [
            (0x141a010, b"USB master off".as_slice()),
            (0x141a018, b"USB UTMI off"),
            (0x141a080, b"USB AXI off"),
            (0x141a084, b"USB CFG off"),
        ] {
            if read(addr) & (1 << 31) != 0 {
                return Err(message(reason));
            }
        }
        let ip = reg(0xc120) >> 16;
        if !matches!(ip, 0x5533 | 0x3331) {
            return Err(message(b"USB unknown core"));
        }
        if reg(GCTL) & 0x3000 != 0x2000 {
            return Err(message(b"USB role mismatch"));
        }
        wait_clear(STATUS, NOT_READY, b"USB pre-reset", 50)?;
        if reg(CTL) & RUN != 0 || reg(STATUS) & HALTED == 0 {
            return Err(message(b"USB busy"));
        }
        let before = reg(QSCRATCH);
        let result = Self::configure(ip);
        for (i, (label, value)) in [
            (b"Core ID".as_slice(), reg(0xc120)),
            (b"Mux before", before),
            (b"Mux after", reg(QSCRATCH)),
            (b"GCTL", reg(GCTL)),
            (b"USB2 PHY", reg(PHY)),
            (b"HS control", reg(HS_CTRL)),
            (b"DSTS", reg(STATUS)),
        ]
        .into_iter()
        .enumerate()
        {
            report(i, &diagnostic(label, value));
        }
        result
    }
    fn configure(ip: u32) -> Result<Self> {
        reset(ip == 0x3331)?;
        select_utmi()?;
        write(0xc400, (&raw mut DMA) as u32);
        write(0xc404, 0);
        write(0xc408, 1024 | (1 << 31));
        write(COUNT, reg(COUNT) & 0xfffc);
        update(CFG, 0x3ff, 0);
        cmd(0, 9, 0, 0)?;
        for ep in 0..2 {
            cmd(ep, 1, 64 << 3, (ep as u32) << 25 | 0x500)?;
            cmd(ep, 2, 1, 0)?;
        }
        write(0xc720, 3);
        transfer(0, 2, 8)?;
        write(0xc708, 0x807);
        // The TB128FU loader selects software session validity. The local
        // usb command signals a connected host, without driving VBUS.
        let hs = reg(HS_CTRL);
        if hs & SW_SESSVLD_SEL != 0 && hs & UTMI_OTG_VBUS_VALID == 0 {
            write(HS_CTRL, hs | UTMI_OTG_VBUS_VALID);
            let actual = reg(HS_CTRL);
            if actual & UTMI_OTG_VBUS_VALID == 0 {
                return Err(diagnostic(b"USB session", actual));
            }
        }
        update(CTL, RUN | LINK_REQUEST, RUN);
        wait_clear(STATUS, HALTED, b"USB run", 50)?;
        Ok(Self {
            head: 0,
            events: 0,
            last_event: 0,
            last_setup: 0,
            phase: Phase::Setup,
            pending: None,
        })
    }
    pub fn status(&self) -> [[u8; 23]; 4] {
        [
            diagnostic(b"Events", self.events),
            diagnostic(b"Last event", self.last_event),
            diagnostic(b"Setup LE", self.last_setup),
            diagnostic(b"DSTS", reg(STATUS)),
        ]
    }
    fn arm(&mut self) -> Result<()> {
        self.phase = Phase::Setup;
        transfer(0, 2, 8)
    }
    fn setup(&mut self, console: &mut Console) -> Result<()> {
        let packet = unsafe { ptr::read_volatile(&raw const DMA.setup) };
        self.last_setup = u32::from_le_bytes(packet[..4].try_into().unwrap());
        let mut out = [0; 64];
        self.pending = None;
        self.phase = Phase::WaitStatus(1);
        match console.setup(packet, &mut out) {
            Reply::Address(addr) => update(CFG, 0x3f8, u32::from(addr) << 3),
            Reply::Send(len) => {
                unsafe { ptr::write_volatile(&raw mut DMA.data, out) }
                self.phase = Phase::Data;
                transfer(1, 5, len)?;
            }
            Reply::Receive(index) => {
                self.phase = Phase::Receive(index);
                transfer(0, 5, 2048)?;
            }
            Reply::Ack => (),
            Reply::Control(key) => self.pending = Some(key),
            Reply::Stall => {
                cmd(0, 4, 0, 0)?;
                self.arm()?;
            }
        }
        Ok(())
    }
    pub fn poll(&mut self, console: &mut Console) -> Result<Option<Action>> {
        let count = reg(COUNT) & 0xfffc;
        if count > 1024 {
            return Err(message(b"USB overflow"));
        }
        for _ in 0..count / 4 {
            barrier();
            let e =
                unsafe { ptr::read_volatile((&raw const DMA.events).cast::<u32>().add(self.head)) };
            self.events = self.events.wrapping_add(1);
            self.last_event = e;
            self.head = (self.head + 1) % 256;
            write(COUNT, 4);
            if e & 1 != 0 {
                match (e >> 8) & 15 {
                    0 | 1 => {
                        console.disconnect();
                        self.pending = None;
                        update(CFG, 0x3f8, 0);
                        if !matches!(self.phase, Phase::Setup) {
                            self.arm()?;
                        }
                    }
                    11 => return Err(message(b"USB overflow")),
                    _ => (),
                }
                continue;
            }
            let ep = ((e >> 1) & 31) as usize;
            match ((e >> 6) & 15, &self.phase) {
                (1, _) if e & (1 << 12) != 0 => return Err(message(b"USB DMA error")),
                (1, Phase::Setup) if ep == 0 => self.setup(console)?,
                (1, Phase::Receive(index)) if ep == 0 => {
                    unsafe {
                        if ptr::read_volatile(&raw const DMA.trb[2]) & 0xffffff == 0 {
                            console.received(*index, (&raw const DMA.upload).cast());
                        }
                    }
                    self.phase = Phase::OutStatus;
                }
                (3, Phase::OutStatus) if ep == 1 && (e >> 12) & 3 == 2 => {
                    self.phase = Phase::Status(1);
                    transfer(1, 4, 0)?;
                }
                (1, Phase::Data) if ep == 1 => self.phase = Phase::WaitStatus(0),
                (3, Phase::WaitStatus(dir)) if ep == *dir && (e >> 12) & 3 == 2 => {
                    self.phase = Phase::Status(ep);
                    transfer(ep, if ep == 0 { 4 } else { 3 }, 0)?;
                }
                (1, Phase::Status(dir)) if ep == *dir => {
                    self.arm()?;
                    if self.pending.is_some() {
                        return Ok(self.pending.take());
                    }
                }
                _ => (),
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    thread_local! {
        static HS:Cell<u32>=Cell::new(0x10000000);
        static GENERAL:Cell<u32>=Cell::new(0x2000);
        static MUX:Cell<u32>=Cell::new(0x40);
        static STEPS:Cell<u32>=Cell::new(0);
        static EP_CMD:Cell<u32>=Cell::new(0);
        static POWER:Cell<bool>=Cell::new(false);
        static RUNNING:Cell<bool>=Cell::new(false);
        static TIME:Cell<u64>=Cell::new(0);
        static PHY_CFG:Cell<u32>=Cell::new(USB2_SLEEP|2);
        static RESET_UNTIL:Cell<u64>=Cell::new(0);
        static VERSION:Cell<u32>=Cell::new(0x3139302a);
    }
    pub fn frequency() -> u64 {
        1000
    }
    pub fn ticks() -> u64 {
        TIME.with(|v| {
            v.set(v.get() + 1);
            v.get()
        })
    }
    pub fn barrier() {}
    pub fn read(addr: usize) -> u32 {
        if addr == 0x141a004 {
            return (POWER.get() as u32) << 31;
        }
        assert!(POWER.get());
        match addr.wrapping_sub(BASE) {
            0xc120 => 0x55333000,
            0xc1a0 => VERSION.get(),
            PHY => PHY_CFG.get(),
            CTL if TIME.get() < RESET_UNTIL.get() => RESET | 8,
            CTL => 8 | LINK_REQUEST,
            0xf8810 => HS.get(),
            GCTL => GENERAL.get(),
            QSCRATCH => MUX.get(),
            0xc80c => EP_CMD.get(),
            STATUS if !RUNNING.get() => 1 << 22,
            COUNT => 4,
            _ => 0,
        }
    }
    pub fn write(off: usize, value: u32) {
        assert!(POWER.get());
        if off == 0xf8810 {
            HS.set(value);
        }
        if off == GCTL {
            GENERAL.set(value);
        }
        if off == QSCRATCH {
            let step = STEPS.get();
            assert_eq!(value, [0x140, 0x149, 0x49][step as usize]);
            STEPS.set(step + 1);
            MUX.set(value);
        }
        if off == 0xc80c {
            EP_CMD.set(if value == 0x401 && MUX.get() != 0x49 {
                value
            } else {
                0
            });
        }
        if off == PHY {
            PHY_CFG.set(value);
        }
        if off == CTL && value & RESET != 0 {
            assert_eq!(PHY_CFG.get(), 2);
            assert_eq!(value, RESET | 8);
            PHY_CFG.set(USB2_SLEEP | 2);
        }
        if off == CTL {
            if value & RUN != 0 {
                assert_eq!(HS.get(), 0x10100000, "session must be valid at RUN");
            }
            RUNNING.set(value & RUN != 0);
        }
    }
    #[test]
    fn slow_reset_and_stuck_registers() {
        POWER.set(true);
        RESET_UNTIL.set(85);
        reset(true).unwrap();
        assert_eq!(PHY_CFG.get(), 2);
        VERSION.set(0x3138302a);
        let before = TIME.get();
        reset(true).unwrap();
        assert!(TIME.get() - before >= 50);
        RESET_UNTIL.set(u64::MAX);
        assert_eq!(reset(true), Err(*b"USB reset      40000008"));
        assert_eq!(
            wait_clear(STATUS, HALTED, b"USB run", 50),
            Err(*b"USB run        00400000")
        );
    }
    #[test]
    fn pending_setepconfig_diagnostic_and_clock_sequence() {
        POWER.set(true);
        cmd(0, 9, 0, 0).unwrap();
        assert_eq!(cmd(0, 1, 512, 0x500), Err(*b"USB EP0 OUT    00000401"));
        EP_CMD.set(0); // model a fresh boot
        select_utmi().unwrap();
        assert_eq!(STEPS.get(), 3);
        select_utmi().unwrap();
        assert_eq!(STEPS.get(), 3);
        cmd(0, 1, 512, 0x500).unwrap();
    }
    #[test]
    fn ep0_only_dispatches_a_key_after_status() {
        assert_eq!(
            Port::start(|_, _| {}).err(),
            Some(message(b"USB power off"))
        );
        POWER.set(true);

        let mut port = Port::start(|_, _| {}).unwrap();
        assert_eq!(STEPS.get(), 3);
        assert_eq!(GENERAL.get(), 0x2001);
        let mut console = Console::new();
        console.put(b'X');
        let mut event = |word, setup| {
            unsafe {
                DMA.events[port.head] = word;
                DMA.setup = setup;
            }
            if console.configured {
                console.authorized = true;
            }
            port.poll(&mut console).unwrap()
        };
        let empty = [0; 8];
        let complete = 1 << 6;
        let status = (3 << 6) | (2 << 12);
        for packet in [[0, 9, 1, 0, 0, 0, 0, 0], [64, 82, 3, 0, 0, 0, 0, 0]] {
            assert_eq!(event(complete, packet), None);
            assert_eq!(event(status | 2, empty), None);
            assert_eq!(
                event(complete | 2, empty),
                if packet[0] == 64 {
                    Some(Action::Key(crate::controls::Key::Power))
                } else {
                    None
                }
            );
        }
        assert_eq!(event(complete, [192, 81, 0, 0, 0, 0, 64, 0]), None);
        let reply = unsafe { DMA.data };
        assert_eq!(&reply[..9], b"DC32\0\0\0\0X");
        for e in [complete | 2, status, complete] {
            assert_eq!(event(e, empty), None);
        }
        assert_eq!(event(0x101, empty), None);
        assert_eq!(port.events, 11);
        assert_eq!(port.status()[0], *b"Events         0000000B");
        assert_eq!(port.last_event, 0x101);
        assert_eq!(port.last_setup, 0x51c0);
        assert!(!console.configured);
        assert!(matches!(port.phase, Phase::Setup));
    }
}
