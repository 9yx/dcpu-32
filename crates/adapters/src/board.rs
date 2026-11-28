//! DCPU-32 v1 physical board. All guest-visible time comes from explicit ticks.
use std::collections::VecDeque;
use std::io;

pub use crate::disk::{FileDisk, MemoryDisk};
use dcpu32_application::boot::BootMemory;

use dcpu32_domain::ports::{Bus, BusError, Mode, Width};

pub const DEFAULT_RAM: usize = 64 << 20;
pub const SECTOR_SIZE: usize = 512;
pub type Sector = [u8; SECTOR_SIZE];
const BOARD: u32 = 0xffff_0000;
const TIMER: u32 = 0xffff_1000;
pub const UART: u32 = 0xffff_2000;
pub const DISK: u32 = 0xffff_3000;

/// Geometry is fixed at attachment. A failed write leaves the old sector intact.
pub trait SectorStore {
    fn sectors(&self) -> u32;
    fn read_only(&self) -> bool;
    fn read_sector(&mut self, lba: u32) -> io::Result<Sector>;
    fn write_sector(&mut self, lba: u32, data: &Sector) -> io::Result<()>;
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
    lba: u32,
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
        if self.lba >= media.sectors() {
            return 2;
        }
        if command == 2 && media.read_only() {
            return 3;
        }
        let transfer = if command == 1 {
            media
                .read_sector(self.lba)
                .map(|sector| self.buffer = sector)
        } else {
            media.write_sector(self.lba, &self.buffer)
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
            0 => media.map_or(0, |disk| disk.sectors()),
            4 => self.lba,
            12 => {
                u32::from(media.is_some())
                    | (u32::from(media.is_some_and(|disk| disk.read_only())) << 1)
                    | (u32::from(self.done) << 2)
            }
            16 => self.result,
            20 => u32::from(self.enabled),
            0x200..=0x3fc => {
                let start = (offset - 0x200) as usize;
                u32::from_le_bytes(self.buffer[start..start + 4].try_into().unwrap())
            }
            _ => return Err(BusError),
        })
    }

    fn write(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        match offset {
            4 => self.lba = value,
            8 if !self.done && matches!(value, 1 | 2) => {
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
    }

    pub fn receive(&mut self, byte: u8) {
        if self.uart.rx.len() == 256 {
            self.uart.overrun = true;
        } else {
            self.uart.rx.push_back(byte);
        }
    }

    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.uart.tx)
    }

    fn raw(&self) -> u32 {
        let uart = self.uart.enabled && (self.uart.overrun || !self.uart.rx.is_empty());
        let disk = self.disk.enabled && self.disk.done;
        u32::from(self.timer.pending) | (u32::from(uart) << 1) | (u32::from(disk) << 2)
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
        match Self::device(pa, width, mode)? {
            (BOARD, 12) if value <= 7 => {
                self.mask = value;
                Ok(())
            }
            (BOARD, 20) if value <= 7 => {
                self.acknowledge(value);
                Ok(())
            }
            (TIMER, offset) => self.timer.write(offset, value),
            (UART, offset) => self.uart.write(offset, value),
            (DISK, offset) => self.disk.write(offset, value),
            _ => Err(BusError),
        }
    }

    fn pending(&self) -> u32 {
        self.raw() & self.mask
    }
}
