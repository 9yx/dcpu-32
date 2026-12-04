//! Split virtqueue with direct descriptors. All addresses are physical guest RAM.
use super::Device;
use dcpu32_domain::ports::BusError;
use std::borrow::Cow;
use std::ops::Range;

pub(super) const MAX_QUEUE_SIZE: u16 = 256;
const MAX_REQUEST: usize = 1 << 20;
const NEXT: u16 = 1;
const WRITE: u16 = 2;

#[derive(Default)]
pub(super) struct Queue {
    pub(super) ready: bool,
    size: u16,
    descriptor: u64,
    available: u64,
    used: u64,
    next_available: u16,
    next_used: u16,
}

fn region(address: u64, size: usize, dma_start: usize, ram_size: usize) -> Option<Range<usize>> {
    let start = usize::try_from(address).ok()?;
    let end = start.checked_add(size)?;
    (start >= dma_start && end <= ram_size).then_some(start..end)
}

fn set_address_half(address: &mut u64, value: u32, high: bool) {
    if high {
        *address = u64::from(*address as u32) | (u64::from(value) << 32);
    } else {
        *address = (*address & !u64::from(u32::MAX)) | u64::from(value);
    }
}

impl Queue {
    pub(super) fn configure(
        &mut self,
        offset: u32,
        value: u32,
        dma_start: usize,
        ram_size: usize,
    ) -> Result<(), BusError> {
        if offset == 0x044 {
            match value {
                0 => self.ready = false,
                1 if !self.ready && self.valid_layout(dma_start, ram_size) => self.ready = true,
                _ => return Err(BusError),
            }
            return Ok(());
        }
        if self.ready {
            return Err(BusError);
        }
        match offset {
            0x038 if value.is_power_of_two() && value <= u32::from(MAX_QUEUE_SIZE) => {
                self.size = value as u16;
            }
            0x080 | 0x084 => set_address_half(&mut self.descriptor, value, offset == 0x084),
            0x090 | 0x094 => set_address_half(&mut self.available, value, offset == 0x094),
            0x0a0 | 0x0a4 => set_address_half(&mut self.used, value, offset == 0x0a4),
            _ => return Err(BusError),
        }
        Ok(())
    }

    fn valid_layout(&self, dma_start: usize, ram_size: usize) -> bool {
        let n = usize::from(self.size);
        let mut areas = [
            (self.descriptor, 16 * n, 16),
            (self.available, 6 + 2 * n, 2),
            (self.used, 6 + 8 * n, 4),
        ];
        areas.sort_unstable_by_key(|area| area.0);
        let mut previous_end = 0;
        for (addr, size, align) in areas {
            let Some(range) = region(addr, size, dma_start, ram_size) else {
                return false;
            };
            if addr % align != 0 || range.start < previous_end {
                return false;
            }
            previous_end = range.end;
        }
        self.size != 0
    }

    /// The table and ring bounds were checked at QueueReady and RAM cannot resize.
    pub(super) fn process<D: Device>(
        &mut self,
        index: usize,
        device: &mut D,
        ram: &mut [u8],
        dma_start: usize,
        features: u64,
    ) -> Result<bool, bool> {
        let avail = self.available as usize;
        let used = self.used as usize;
        let available_index = u16_at(ram, avail + 2);
        let count = available_index.wrapping_sub(self.next_available);
        if count > self.size {
            return Err(false);
        }
        let interrupt_requested = u16_at(ram, avail) & 1 == 0;
        let mut notify = false;
        for _ in 0..count {
            let slot = usize::from(self.next_available % self.size);
            let head = u16_at(ram, avail + 4 + 2 * slot);
            let chain = self.chain(head, ram, dma_start).map_err(|()| notify)?;
            let Some(written) = chain
                .execute(index, device, ram, dma_start, features)
                .map_err(|()| notify)?
            else {
                // Leave this head available until the backend receives data.
                break;
            };
            notify = interrupt_requested;
            let slot = usize::from(self.next_used % self.size);
            let entry = used + 4 + 8 * slot;
            ram[entry..entry + 4].copy_from_slice(&u32::from(head).to_le_bytes());
            ram[entry + 4..entry + 8].copy_from_slice(&written.to_le_bytes());
            self.next_available = self.next_available.wrapping_add(1);
            self.next_used = self.next_used.wrapping_add(1);
            ram[used + 2..used + 4].copy_from_slice(&self.next_used.to_le_bytes());
        }
        Ok(notify)
    }

    fn chain(&self, mut id: u16, ram: &[u8], dma_start: usize) -> Result<Chain, ()> {
        let mut chain = Chain::default();
        for _ in 0..self.size {
            if id >= self.size {
                return Err(());
            }
            let start = self.descriptor as usize + 16 * usize::from(id);
            let desc = &ram[start..start + 16];
            let addr = u64::from_le_bytes(desc[..8].try_into().unwrap());
            let len = u32::from_le_bytes(desc[8..12].try_into().unwrap()) as usize;
            let range = region(addr, len, dma_start, ram.len()).ok_or(())?;
            let flags = u16_at(desc, 12);
            if flags & !(NEXT | WRITE) != 0 {
                return Err(());
            }
            if flags & WRITE != 0 {
                chain.output.push(range);
            } else {
                chain.request_len = chain.request_len.checked_add(len).ok_or(())?;
                if !chain.output.is_empty() || chain.request_len > MAX_REQUEST {
                    return Err(());
                }
                chain.input.push(range);
            }
            if flags & NEXT == 0 {
                return Ok(chain);
            }
            id = u16_at(desc, 14);
        }
        Err(()) // cycle or a chain longer than the table
    }
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

#[derive(Default)]
struct Chain {
    input: Vec<Range<usize>>,
    output: Vec<Range<usize>>,
    request_len: usize,
}

impl Chain {
    fn execute<D: Device>(
        self,
        index: usize,
        device: &mut D,
        ram: &mut [u8],
        dma_start: usize,
        features: u64,
    ) -> Result<Option<u32>, ()> {
        let writable: u64 = self.output.iter().map(|region| region.len() as u64).sum();
        if writable > MAX_REQUEST as u64 {
            return Err(());
        }
        let request = match self.input.as_slice() {
            [] => Cow::Borrowed(&[][..]),
            [one] => Cow::Borrowed(&ram[one.clone()]),
            many => {
                let mut bytes = Vec::with_capacity(self.request_len);
                for region in many {
                    bytes.extend_from_slice(&ram[region.clone()]);
                }
                Cow::Owned(bytes)
            }
        };
        let Some(response) = device
            .command(index, &request, writable as usize, ram, dma_start, features)?
        else {
            return Ok(None);
        };
        if response.len() as u64 > writable {
            return Err(());
        }
        let mut remaining = response.as_slice();
        for span in self.output {
            let n = span.len().min(remaining.len());
            ram[span.start..span.start + n].copy_from_slice(&remaining[..n]);
            remaining = &remaining[n..];
            if remaining.is_empty() {
                break;
            }
        }
        Ok(Some(response.len() as u32))
    }
}
