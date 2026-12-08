//! Modern VirtIO MMIO transport with split virtqueues over physical guest RAM.
mod queue;
use dcpu32_domain::ports::{BusError, Mode, Width};
use queue::{Queue, MAX_QUEUE_SIZE};
use std::ops::Range;

const CONFIG: u32 = 0x100;

fn validate_width(offset: u32, width: Width) -> Result<(), BusError> {
    if offset >= 0x1000
        || (offset as usize) % width.bytes() != 0
        || (offset < CONFIG && width != Width::Word)
    {
        return Err(BusError);
    }
    Ok(())
}

pub(crate) trait Device {
    const ID: u32;
    const QUEUES: usize;
    fn features(&self) -> u64 {
        0
    }
    fn valid_features(&self, _accepted: u64) -> bool {
        true
    }
    fn reset(&mut self);
    fn read_config(&self, _offset: u32, _width: Width) -> Result<u32, BusError> {
        Err(BusError)
    }
    fn write_config(&mut self, _offset: u32, _width: Width, _value: u32) -> Result<(), BusError> {
        Err(BusError)
    }

    /// Consume one request after checking response capacity. Return None while
    /// waiting for host input. Auxiliary DMA addresses must lie in dma_start..ram.len().
    fn command(
        &mut self,
        queue: usize,
        request: &[u8],
        writable: usize,
        ram: &[u8],
        dma_start: usize,
        features: u64,
    ) -> Result<Option<Vec<u8>>, ()>;
}

const ACKNOWLEDGE: u32 = 1;
const DRIVER: u32 = 2;
const DRIVER_OK: u32 = 4;
const FEATURES_OK: u32 = 8;
pub(super) const NEEDS_RESET: u32 = 64;
const FAILED: u32 = 128;

pub(crate) struct Mmio<D> {
    pub(crate) device: D,
    aperture: Range<usize>,
    generation: u32,
    owner: Option<Mode>,
    queues: Vec<Queue>,
    selected_queue: u32,
    device_features_sel: u32,
    driver_features_sel: u32,
    driver_features: [u32; 2],
    status: u32,
    interrupts: u32,
}

impl<D: Device> Mmio<D> {
    pub(crate) fn new(device: D, aperture: Range<usize>) -> Self {
        Self {
            device,
            aperture,
            generation: 0,
            owner: None,
            queues: (0..D::QUEUES).map(|_| Queue::default()).collect(),
            selected_queue: 0,
            device_features_sel: 0,
            driver_features_sel: 0,
            driver_features: [0; 2],
            status: 0,
            interrupts: 0,
        }
    }

    fn offered(&self) -> u64 {
        self.device.features() | (1 << 32)
    }

    fn accepted(&self) -> u64 {
        u64::from(self.driver_features[0]) | (u64::from(self.driver_features[1]) << 32)
    }

    pub(crate) fn config_changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if self.status & DRIVER_OK != 0 {
            self.interrupts |= 2;
        }
    }

    /// Retry a posted receive after the host supplies input. Completion uses the
    /// queue owner's DMA authority, including when called outside a guest trap.
    pub(crate) fn poll(&mut self, index: usize, ram: &mut [u8]) {
        if self.status & (DRIVER_OK | NEEDS_RESET | FAILED) != DRIVER_OK {
            return;
        }
        let features = self.accepted();
        let Some(queue) = self.queues.get_mut(index).filter(|q| q.ready) else {
            return;
        };
        let (start, end) = match self.owner {
            Some(Mode::User) => (self.aperture.start, self.aperture.end.min(ram.len())),
            Some(Mode::Kernel) => (0, ram.len()),
            None => return,
        };
        match queue.process(index, &mut self.device, &mut ram[..end], start, features) {
            Ok(notify) => self.interrupts |= u32::from(notify),
            Err(notify) => {
                self.status |= NEEDS_RESET;
                self.interrupts |= 2 | u32::from(notify);
            }
        }
    }

    pub(crate) fn irq(&self) -> bool {
        self.interrupts != 0
    }

    pub(crate) fn read(&self, offset: u32, mode: Mode) -> Result<u32, BusError> {
        self.read_width(offset, Width::Word, mode)
    }

    pub(crate) fn read_width(
        &self,
        offset: u32,
        width: Width,
        mode: Mode,
    ) -> Result<u32, BusError> {
        validate_width(offset, width)?;
        if self.owner == Some(Mode::Kernel) && mode == Mode::User {
            return Err(BusError);
        }
        if offset >= CONFIG {
            return self.device.read_config(offset - CONFIG, width);
        }
        let q = self.queues.get(self.selected_queue as usize);
        Ok(match offset {
            0x000 => 0x7472_6976, // "virt"
            0x004 => 2,
            0x008 => D::ID,
            0x00c => u32::from_le_bytes(*b"DCPU"),
            0x010 => match self.device_features_sel {
                0 => self.offered() as u32,
                1 => (self.offered() >> 32) as u32,
                _ => 0,
            },
            0x034 => q.map_or(0, |_| u32::from(MAX_QUEUE_SIZE)),
            0x044 => u32::from(q.is_some_and(|q| q.ready)),
            0x060 => self.interrupts,
            0x070 => self.status,
            0x0b0 | 0x0b4 => u32::MAX, // no shared memory region
            0x0b8 | 0x0bc => 0,
            0x0fc => self.generation,
            _ => return Err(BusError),
        })
    }

    pub(crate) fn write(
        &mut self,
        offset: u32,
        value: u32,
        ram: &mut [u8],
        mode: Mode,
    ) -> Result<(), BusError> {
        self.write_width(offset, Width::Word, value, ram, mode)
    }

    pub(crate) fn write_width(
        &mut self,
        offset: u32,
        width: Width,
        value: u32,
        ram: &mut [u8],
        mode: Mode,
    ) -> Result<(), BusError> {
        validate_width(offset, width)?;
        if offset == 0x070 && value == 0 {
            if mode == Mode::User && self.owner == Some(Mode::Kernel) {
                return Err(BusError);
            }
            self.device.reset();
            for q in &mut self.queues {
                *q = Queue::default();
            }
            self.owner = None;
            self.selected_queue = 0;
            self.device_features_sel = 0;
            self.driver_features_sel = 0;
            self.driver_features = [0; 2];
            self.generation = 0;
            self.status = 0;
            self.interrupts = 0;
            return Ok(());
        }
        if self.owner.is_some_and(|owner| owner != mode) {
            return Err(BusError);
        }
        // Retain physical addresses in wire structures, including backing entries. The
        // shortened RAM slice and explicit lower bound confine every DMA operation.
        let dma_start = if mode == Mode::User {
            self.aperture.start
        } else {
            0
        };
        let dma_end = if mode == Mode::User {
            ram.len().min(self.aperture.end)
        } else {
            ram.len()
        };
        match offset {
            0x014 => self.device_features_sel = value,
            0x020 if self.status & FEATURES_OK == 0 => {
                if let Some(page) = self
                    .driver_features
                    .get_mut(self.driver_features_sel as usize)
                {
                    *page = value;
                } else if value != 0 {
                    return Err(BusError);
                }
            }
            0x024 => self.driver_features_sel = value,
            0x030 => self.selected_queue = value,
            0x038 | 0x044 | 0x080 | 0x084 | 0x090 | 0x094 | 0x0a0 | 0x0a4 => {
                self.queues
                    .get_mut(self.selected_queue as usize)
                    .ok_or(BusError)?
                    .configure(offset, value, dma_start, dma_end)?;
            }
            0x050 => {
                if self.status & (DRIVER_OK | NEEDS_RESET | FAILED) == DRIVER_OK {
                    self.queues.get(value as usize).ok_or(BusError)?;
                    self.poll(value as usize, ram);
                }
            }
            0x064 => self.interrupts &= !value,
            0x070 => self.update_status(value)?,
            0x0ac => {} // shared memory selector
            CONFIG.. => self.device.write_config(offset - CONFIG, width, value)?,
            _ => return Err(BusError),
        }
        self.owner = Some(mode);
        Ok(())
    }

    fn update_status(&mut self, value: u32) -> Result<(), BusError> {
        let writable = ACKNOWLEDGE | DRIVER | DRIVER_OK | FEATURES_OK | FAILED;
        if value & !(writable | NEEDS_RESET) != 0 || self.status & writable & !value != 0 {
            return Err(BusError);
        }
        let mut next = (value & writable) | (self.status & NEEDS_RESET);
        if next & DRIVER != 0 && next & ACKNOWLEDGE == 0 {
            return Err(BusError);
        }
        if next & FEATURES_OK != 0
            && (next & DRIVER == 0
                || self.accepted() & !self.offered() != 0
                || !self.device.valid_features(self.accepted())
                || self.accepted() & (1 << 32) == 0)
        {
            next &= !(FEATURES_OK | DRIVER_OK);
        }
        if next & DRIVER_OK != 0 && self.status & FEATURES_OK == 0 {
            return Err(BusError);
        }
        self.status = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
