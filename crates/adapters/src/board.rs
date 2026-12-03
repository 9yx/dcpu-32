//! DCPU-32 v1 physical board. All guest-visible time comes from explicit ticks.
use std::collections::VecDeque;
use std::io;

pub use crate::disk::{FileDisk, MemoryDisk};
pub use crate::ethernet::{FRAME_MAX as ETHERNET_FRAME_MAX, FRAME_MIN as ETHERNET_FRAME_MIN};
use crate::ethernet::Ethernet;
use dcpu32_application::boot::BootMemory;

use dcpu32_domain::ports::{Bus, BusError, Mode, Width};
use dcpu32_hgc::{Hgc, FIRST_PORT, VRAM_SIZE};

pub const DEFAULT_RAM: usize = 64 << 20;
pub const SECTOR_SIZE: usize = 512;
pub type Sector = [u8; SECTOR_SIZE];
const BOARD: u32 = 0xffff_0000;
const TIMER: u32 = 0xffff_1000;
pub const UART: u32 = 0xffff_2000;
pub const DISK: u32 = 0xffff_3000;
pub const HGC_REGS: u32 = 0xffff_4000;
pub const ENTROPY: u32 = 0xffff_6000;
pub const ETHERNET: u32 = 0xffff_7000;
pub const HGC_VRAM: u32 = 0xfffe_0000;
const HGC_VRAM_END: u32 = HGC_VRAM + VRAM_SIZE as u32;
const HGC_PRINTER_IRQ: u32 = 1 << 3;
pub const ETHERNET_IRQ: u32 = 1 << 5;

/// Geometry is fixed at attachment. A failed write leaves the old sector intact.
pub trait SectorStore {
    fn sectors(&self) -> u64;
    fn read_only(&self) -> bool;
    fn read_sector(&mut self, lba: u64) -> io::Result<Sector>;
    fn write_sector(&mut self, lba: u64, data: &Sector) -> io::Result<()>;
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct Timer {
    now: u64,
    realtime_epoch: u64,
    snapshot_high: u32,
    delay: u64,
    remaining: u64, // zero when disarmed
    pending: bool,
}

impl Timer {
    fn tick(&mut self, delta: u64) {
        self.now = self.now.wrapping_add(delta);
        if self.remaining > 0 {
            self.remaining = self.remaining.saturating_sub(delta);
            if self.remaining == 0 {
                self.pending = true;
            }
        }
    }

    fn read(&mut self, offset: u32) -> Result<u32, BusError> {
        Ok(match offset {
            0 => {
                self.snapshot_high = (self.now >> 32) as u32;
                self.now as u32
            }
            4 => self.snapshot_high,
            8 => self.delay as u32,
            12 => (self.delay >> 32) as u32,
            20 => u32::from(self.remaining != 0) | (u32::from(self.pending) << 1),
            24 => self.realtime_epoch as u32,
            28 => (self.realtime_epoch >> 32) as u32,
            _ => return Err(BusError),
        })
    }

    fn write(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        match (offset, value) {
            (8, _) => self.delay = (self.delay & 0xffff_ffff_0000_0000) | u64::from(value),
            (12, _) => self.delay = (self.delay & 0xffff_ffff) | (u64::from(value) << 32),
            (16, 1) => {
                self.remaining = self.delay;
                self.pending = self.delay == 0;
            }
            (16, 2) => {
                self.remaining = 0;
                self.pending = false;
            }
            (16, 3) => self.pending = false,
            _ => return Err(BusError),
        }
        Ok(())
    }
}

#[derive(Default)]
struct Uart {
    rx: VecDeque<u8>,
    tx: Vec<u8>,
    enabled: bool,
    overrun: bool,
}

impl Uart {
    fn read(&mut self, offset: u32) -> Result<u32, BusError> {
        Ok(match offset {
            0 => self.rx.pop_front().map(u32::from).unwrap_or(u32::MAX),
            8 => u32::from(!self.rx.is_empty()) | 2 | (u32::from(self.overrun) << 2),
            12 => u32::from(self.enabled),
            _ => return Err(BusError),
        })
    }

    fn write(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        match offset {
            4 => self.tx.push(u8::try_from(value).map_err(|_| BusError)?),
            12 if value <= 1 => self.enabled = value == 1,
            16 if value <= 1 => {
                if value == 1 {
                    self.overrun = false;
                }
            }
            _ => return Err(BusError),
        }
        Ok(())
    }
}

struct Disk {
    media: Option<Box<dyn SectorStore>>,
    buffer: Sector,
    lba: u64,
    result: u32,
    done: bool,
    enabled: bool,
}

impl Default for Disk {
    fn default() -> Self {
        Self {
            media: None,
            buffer: [0; SECTOR_SIZE],
            lba: 0,
            result: 0,
            done: false,
            enabled: false,
        }
    }
}

impl Disk {
    fn transfer(&mut self, command: u32) -> u32 {
        let Some(media) = &mut self.media else {
            return 1;
        };
        if command != 3 && self.lba >= media.sectors() {
            return 2;
        }
        if command == 2 && media.read_only() {
            return 3;
        }
        let transfer = match command {
            1 => media
                .read_sector(self.lba)
                .map(|sector| self.buffer = sector),
            2 => media.write_sector(self.lba, &self.buffer),
            3 => media.flush(),
            _ => unreachable!(),
        };
        if transfer.is_err() {
            4
        } else {
            0
        }
    }

    fn read(&self, offset: u32) -> Result<u32, BusError> {
        let media = self.media.as_ref();
        Ok(match offset {
            0 => media.map_or(0, |disk| disk.sectors() as u32),
            4 => self.lba as u32,
            12 => {
                u32::from(media.is_some())
                    | (u32::from(media.is_some_and(|disk| disk.read_only())) << 1)
                    | (u32::from(self.done) << 2)
            }
            16 => self.result,
            20 => u32::from(self.enabled),
            28 => media.map_or(0, |disk| (disk.sectors() >> 32) as u32),
            32 => (self.lba >> 32) as u32,
            0x200..=0x3fc => {
                let start = (offset - 0x200) as usize;
                u32::from_le_bytes(self.buffer[start..start + 4].try_into().unwrap())
            }
            _ => return Err(BusError),
        })
    }

    fn write(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        match offset {
            4 => self.lba = (self.lba & !u64::from(u32::MAX)) | u64::from(value),
            32 => self.lba = u64::from(self.lba as u32) | (u64::from(value) << 32),
            8 if !self.done && matches!(value, 1..=3) => {
                self.result = self.transfer(value);
                self.done = true;
            }
            20 if value <= 1 => self.enabled = value == 1,
            24 if value <= 1 => {
                if value == 1 {
                    self.done = false;
                }
            }
            0x200..=0x3fc => {
                let start = (offset - 0x200) as usize;
                self.buffer[start..start + 4].copy_from_slice(&value.to_le_bytes());
            }
            _ => return Err(BusError),
        }
        Ok(())
    }
}

pub struct Board {
    ram: Vec<u8>,
    mask: u32,
    timer: Timer,
    uart: Uart,
    disk: Disk,
    ethernet: Option<Ethernet>,
    hgc: Option<Hgc>,
    entropy: crate::entropy::Entropy,
}

impl BootMemory for Board {
    fn load_ram(&mut self, address: u32, bytes: &[u8]) -> Result<(), String> {
        let start = address as usize;
        let end = start
            .checked_add(bytes.len())
            .ok_or("RAM address overflow")?;
        self.ram
            .get_mut(start..end)
            .ok_or("load outside guest RAM")?
            .copy_from_slice(bytes);
        Ok(())
    }
}

impl Board {
    pub fn new(ram_bytes: usize, kernel: &[u8]) -> Result<Self, String> {
        if !(16 << 20..=1 << 30).contains(&ram_bytes) || ram_bytes % 4096 != 0 {
            return Err("RAM must be 16..=1024 MiB and a multiple of 4096 bytes".into());
        }
        if kernel.len() > ram_bytes {
            return Err("kernel image exceeds RAM".into());
        }
        let mut ram = Vec::new();
        ram.try_reserve_exact(ram_bytes)
            .map_err(|e| format!("cannot allocate RAM: {e}"))?;
        ram.resize(ram_bytes, 0);
        ram[..kernel.len()].copy_from_slice(kernel);
        Ok(Self {
            ram,
            mask: 0,
            timer: Timer::default(),
            uart: Uart::default(),
            disk: Disk::default(),
            ethernet: None,
            hgc: None,
            entropy: crate::entropy::Entropy::default(),
        })
    }

    /// Consume a cold board to serialize the RAM prepared by a boot loader.
    pub fn into_ram(self) -> Vec<u8> {
        self.ram
    }

    /// Install the medium during cold-start configuration, before running the CPU.
    /// Set the Unix microseconds present on the timer's reset registers before execution.
    pub fn with_realtime_epoch(mut self, unix_micros: u64) -> Self {
        self.timer.realtime_epoch = unix_micros;
        self
    }

    pub fn attach_disk(&mut self, disk: Box<dyn SectorStore>) -> Result<(), String> {
        if self.disk.media.is_some() {
            return Err("disk slot already occupied".into());
        }
        if disk.sectors() == 0 {
            return Err("disk contains no sectors".into());
        }
        self.disk.media = Some(disk);
        Ok(())
    }

    pub fn flush_disk(&mut self) -> io::Result<()> {
        if let Some(media) = &mut self.disk.media {
            media.flush()?;
        }
        Ok(())
    }

    pub fn tick(&mut self, delta: u64) {
        self.timer.tick(delta);
        if let Some(hgc) = &mut self.hgc {
            hgc.tick(delta);
        }
    }

    /// Install the Ethernet device during cold-start configuration.
    pub fn attach_ethernet(&mut self) {
        self.ethernet.get_or_insert_with(Ethernet::default);
    }

    pub fn ethernet_can_receive(&self) -> bool {
        self.ethernet.as_ref().is_some_and(Ethernet::can_receive)
    }

    /// Offer a complete frame at an instruction boundary.
    pub fn receive_ethernet(&mut self, frame: &[u8]) -> bool {
        self.ethernet.as_mut().is_some_and(|port| port.receive(frame))
    }

    /// Leave the frame in its slot until the host transport accepts it.
    pub fn ethernet_transmit(&self) -> Option<&[u8]> {
        self.ethernet.as_ref()?.transmit()
    }

    pub fn complete_ethernet_transmit(&mut self) {
        if let Some(port) = &mut self.ethernet {
            port.complete_transmit();
        }
    }

    /// Install the Hercules expansion card during cold-start configuration.
    pub fn attach_hgc(&mut self) -> &mut Hgc {
        self.hgc.get_or_insert_with(Hgc::default)
    }

    pub fn hgc(&self) -> Option<&Hgc> {
        self.hgc.as_ref()
    }

    pub fn hgc_mut(&mut self) -> Option<&mut Hgc> {
        self.hgc.as_mut()
    }

    /// Accept a byte when the UART has room. A sender that can wait may
    /// retry later without setting the overrun flag.
    pub fn try_receive(&mut self, byte: u8) -> bool {
        if self.uart.rx.len() == 256 {
            return false;
        }
        self.uart.rx.push_back(byte);
        true
    }

    pub fn receive(&mut self, byte: u8) {
        if !self.try_receive(byte) {
            self.uart.overrun = true;
        }
    }

    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.uart.tx)
    }

    fn raw(&self) -> u32 {
        let uart = self.uart.enabled && (self.uart.overrun || !self.uart.rx.is_empty());
        let disk = self.disk.enabled && self.disk.done;
        let printer = self.hgc.as_ref().is_some_and(Hgc::printer_irq);
        u32::from(self.timer.pending)
            | (u32::from(uart) << 1)
            | (u32::from(disk) << 2)
            | (u32::from(printer) * HGC_PRINTER_IRQ)
            | (u32::from(self.ethernet.as_ref().is_some_and(Ethernet::irq)) * ETHERNET_IRQ)
    }

    fn allowed_irq_mask(&self) -> u32 {
        7 | (u32::from(self.hgc.is_some()) * HGC_PRINTER_IRQ)
            | (u32::from(self.ethernet.is_some()) * ETHERNET_IRQ)
    }

    fn acknowledge(&mut self, mask: u32) {
        if mask & 1 != 0 {
            self.timer.pending = false;
        }
        if mask & 2 != 0 {
            self.uart.overrun = false;
        }
        if mask & 4 != 0 {
            self.disk.done = false;
        }
        if mask & ETHERNET_IRQ != 0 {
            if let Some(port) = &mut self.ethernet {
                port.acknowledge();
            }
        }
        if mask & HGC_PRINTER_IRQ != 0 {
            if let Some(hgc) = &mut self.hgc {
                hgc.acknowledge_printer();
            }
        }
    }

    fn device(pa: u32, width: Width, mode: Mode) -> Result<(u32, u32), BusError> {
        if width.bytes() != 4 || pa & 3 != 0 {
            return Err(BusError);
        }
        let page = pa & !0xfff;
        if (page == BOARD || page == TIMER) && mode == Mode::User {
            return Err(BusError);
        }
        Ok((page, pa & 0xfff))
    }

    fn hgc_port(offset: u32) -> Result<u16, BusError> {
        (offset < 0x40)
            .then_some(FIRST_PORT + (offset / 4) as u16)
            .ok_or(BusError)
    }
}

impl Bus for Board {
    fn ram_size(&self) -> usize {
        self.ram.len()
    }

    fn ram_word(&self, addr: u32) -> Option<u32> {
        let start = addr as usize;
        if addr & 3 != 0 || start > self.ram.len() - 4 {
            return None;
        }
        Some(u32::from_le_bytes(
            self.ram[start..start + 4].try_into().unwrap(),
        ))
    }

    fn read(&mut self, pa: u32, width: Width, mode: Mode) -> Result<u32, BusError> {
        let start = pa as usize;
        if start < self.ram.len() {
            let bytes = self.ram.get(start..start + width.bytes()).ok_or(BusError)?;
            return Ok(match width {
                Width::Byte => u32::from(bytes[0]),
                Width::Half => u32::from(u16::from_le_bytes(bytes.try_into().unwrap())),
                Width::Word => u32::from_le_bytes(bytes.try_into().unwrap()),
            });
        }
        if (HGC_VRAM..HGC_VRAM_END).contains(&pa) {
            let hgc = self.hgc.as_ref().ok_or(BusError)?;
            let mut bytes = [0; 4];
            if (pa as usize) % width.bytes() != 0
                || !hgc.read_vram((pa - HGC_VRAM) as usize, &mut bytes[..width.bytes()])
            {
                return Err(BusError);
            }
            return Ok(u32::from_le_bytes(bytes));
        }
        match Self::device(pa, width, mode)? {
            (BOARD, offset) => Ok(match offset {
                0 => 1,
                4 => self.ram.len() as u32,
                8 => self.raw(),
                12 => self.mask,
                16 => self.pending(),
                _ => return Err(BusError),
            }),
            (TIMER, offset) => self.timer.read(offset),
            (UART, offset) => self.uart.read(offset),
            (DISK, offset) => self.disk.read(offset),
            (ENTROPY, 0) => Ok(self.entropy.read()),
            (ETHERNET, offset) => self.ethernet.as_ref().ok_or(BusError)?.read(offset),
            (HGC_REGS, offset) => self
                .hgc
                .as_ref()
                .ok_or(BusError)?
                .read_port(Self::hgc_port(offset)?)
                .map(u32::from)
                .ok_or(BusError),
            _ => Err(BusError),
        }
    }

    fn write(&mut self, pa: u32, width: Width, value: u32, mode: Mode) -> Result<(), BusError> {
        let start = pa as usize;
        if start < self.ram.len() {
            let bytes = self
                .ram
                .get_mut(start..start + width.bytes())
                .ok_or(BusError)?;
            bytes.copy_from_slice(&value.to_le_bytes()[..width.bytes()]);
            return Ok(());
        }
        if (HGC_VRAM..HGC_VRAM_END).contains(&pa) {
            let hgc = self.hgc.as_mut().ok_or(BusError)?;
            if (pa as usize) % width.bytes() != 0
                || !hgc.write_vram(
                    (pa - HGC_VRAM) as usize,
                    &value.to_le_bytes()[..width.bytes()],
                )
            {
                return Err(BusError);
            }
            return Ok(());
        }
        match Self::device(pa, width, mode)? {
            (BOARD, 12) if value & !self.allowed_irq_mask() == 0 => {
                self.mask = value;
                Ok(())
            }
            (BOARD, 20) if value & !self.allowed_irq_mask() == 0 => {
                self.acknowledge(value);
                Ok(())
            }
            (TIMER, offset) => self.timer.write(offset, value),
            (UART, offset) => self.uart.write(offset, value),
            (DISK, offset) => self.disk.write(offset, value),
            (ETHERNET, offset) => self.ethernet.as_mut().ok_or(BusError)?.write(offset, value),
            (HGC_REGS, offset) => {
                let byte = u8::try_from(value).map_err(|_| BusError)?;
                let hgc = self.hgc.as_mut().ok_or(BusError)?;
                hgc.write_port(Self::hgc_port(offset)?, byte)
                    .then_some(())
                    .ok_or(BusError)
            }
            _ => Err(BusError),
        }
    }

    fn pending(&self) -> u32 {
        self.raw() & self.mask
    }
}
