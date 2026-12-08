//! GPU-specific configuration and 2D command dispatch.
use crate::virtio::{Device, Mmio};
use dcpu32_domain::ports::{BusError, Width};
pub use dcpu32_virtio_gpu as gpu;
use gpu::Gpu;

pub const USER_DMA_START: usize = 0x0300_0000;
pub const USER_DMA_END: usize = 0x0400_0000;

pub(crate) type VirtioGpu = Mmio<Gpu>;

impl Default for VirtioGpu {
    fn default() -> Self {
        Self::new(Gpu::default(), USER_DMA_START..USER_DMA_END)
    }
}

impl Device for Gpu {
    const ID: u32 = 16;
    const QUEUES: usize = 2;

    fn features(&self) -> u64 {
        gpu::OVERLAY_FEATURE | gpu::MOVE_OVERLAY_FEATURE
    }

    fn valid_features(&self, accepted: u64) -> bool {
        accepted & gpu::MOVE_OVERLAY_FEATURE == 0 || accepted & gpu::OVERLAY_FEATURE != 0
    }

    fn reset(&mut self) {
        *self = Gpu::default();
    }

    fn read_config(&self, offset: u32, width: Width) -> Result<u32, BusError> {
        match (offset, width) {
            (0x00 | 0x0c, Width::Word) => Ok(0), // display events and 3D capsets
            (0x08, Width::Word) => Ok(1),        // num_scanouts
            _ => Err(BusError),
        }
    }

    fn write_config(&mut self, offset: u32, width: Width, _: u32) -> Result<(), BusError> {
        if (offset, width) == (0x04, Width::Word) {
            Ok(())
        } else {
            Err(BusError)
        }
    }

    fn command(
        &mut self,
        queue: usize,
        request: &[u8],
        writable: usize,
        ram: &[u8],
        dma_start: usize,
        features: u64,
    ) -> Result<Option<Vec<u8>>, ()> {
        // GET_DISPLAY_INFO includes all 16 heads. Validate before mutating GPU resources.
        let required = if queue == 1 {
            0
        } else if request.starts_with(&0x0100u32.to_le_bytes()) {
            408
        } else {
            24
        };
        if writable < required {
            return Err(());
        }
        Ok(Some(Gpu::command_negotiated(self, queue, request, ram, dma_start, features)))
    }
}

#[cfg(test)]
mod tests;
