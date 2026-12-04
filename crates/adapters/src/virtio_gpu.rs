//! Modern VirtIO MMIO transport for the board's optional 2D display.
pub use dcpu32_virtio_gpu as gpu;
mod queue;

use dcpu32_domain::ports::{BusError, Mode};
use gpu::Gpu;
use queue::{Queue, MAX_QUEUE_SIZE};

/// The OS reserves this physical aperture for the user-mode display service.
pub const USER_DMA_START: usize = 0x0300_0000;
pub const USER_DMA_END: usize = 0x0400_0000;

const ACKNOWLEDGE: u32 = 1;
const DRIVER: u32 = 2;
const DRIVER_OK: u32 = 4;
const FEATURES_OK: u32 = 8;
const NEEDS_RESET: u32 = 64;
const FAILED: u32 = 128;

#[derive(Default)]
pub(crate) struct VirtioGpu {
    pub(crate) gpu: Gpu,
    owner: Option<Mode>,
    queues: [Queue; 2],
    selected_queue: u32,
    device_features_sel: u32,
    driver_features_sel: u32,
    driver_features: [u32; 2],
    status: u32,
    interrupts: u32,
}

impl VirtioGpu {
    pub(crate) fn irq(&self) -> bool {
        self.interrupts != 0
    }

    pub(crate) fn read(&self, offset: u32, mode: Mode) -> Result<u32, BusError> {
        if self.owner == Some(Mode::Kernel) && mode == Mode::User {
            return Err(BusError);
        }
        let q = self.queues.get(self.selected_queue as usize);
        Ok(match offset {
            0x000 => 0x7472_6976, // "virt"
            0x004 => 2,
            0x008 => 16, // GPU
            0x00c => u32::from_le_bytes(*b"DCPU"),
            0x010 => u32::from(self.device_features_sel == 1), // VIRTIO_F_VERSION_1
            0x034 => q.map_or(0, |_| u32::from(MAX_QUEUE_SIZE)),
            0x044 => u32::from(q.is_some_and(|q| q.ready)),
            0x060 => self.interrupts,
            0x070 => self.status,
            0x0b0 | 0x0b4 => u32::MAX, // no shared memory region
            0x0b8 | 0x0bc | 0x0fc => 0,
            0x100 | 0x10c => 0, // display events and 3D capsets
            0x108 => 1,         // num_scanouts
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
        if offset == 0x070 && value == 0 {
            if mode == Mode::User && self.owner == Some(Mode::Kernel) {
                return Err(BusError);
            }
            *self = Self::default();
            return Ok(());
        }
        if self.owner.is_some_and(|owner| owner != mode) {
            return Err(BusError);
        }
        // Retain physical addresses in wire structures, including backing entries. The
        // shortened RAM slice and explicit lower bound confine every DMA operation.
        let dma_start = if mode == Mode::User {
            USER_DMA_START
        } else {
            0
        };
        let dma_end = if mode == Mode::User {
            ram.len().min(USER_DMA_END)
        } else {
            ram.len()
        };
        let ram = &mut ram[..dma_end];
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
                    .configure(offset, value, dma_start, ram.len())?;
            }
            0x050 => {
                if self.status & (DRIVER_OK | NEEDS_RESET | FAILED) == DRIVER_OK {
                    let queue = self.queues.get_mut(value as usize).ok_or(BusError)?;
                    if queue.ready {
                        match queue.process(value as usize, &mut self.gpu, ram, dma_start) {
                            Ok(notify) => self.interrupts |= u32::from(notify),
                            Err(()) => {
                                // Malformed driver-owned ring; ask the driver for a full reset.
                                self.status |= NEEDS_RESET;
                                self.interrupts |= 2;
                            }
                        }
                    }
                }
            }
            0x064 => self.interrupts &= !value,
            0x070 => self.update_status(value)?,
            0x0ac | 0x104 => {} // shared memory selector / clear display events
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
        if next & FEATURES_OK != 0 && (next & DRIVER == 0 || self.driver_features != [0, 1]) {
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
