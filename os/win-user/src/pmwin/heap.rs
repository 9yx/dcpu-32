//! Native PMWIN local heaps over process-owned storage.

extern crate alloc;

use alloc::vec::Vec;
use core::{ops::Range, sync::atomic::{AtomicU32, Ordering}};

pub const HEAP_MOVEABLE: u32 = 1;
pub const HEAP_VALIDATE_SIZE: u32 = 2;

const ALIGN: usize = 4;
const DEFAULT_GROWTH: usize = 512;
static NEXT_BLOCK: AtomicU32 = AtomicU32::new(1);

#[repr(C)]
pub struct HeapOptions {
    pub initial: usize,
    pub limit: usize,
    pub growth: usize,
    pub flags: u32,
}

struct Block {
    start: usize,
    span: usize,
    requested: usize,
    id: u32,
}

impl Block {
    fn end(&self) -> usize {
        self.start + self.span
    }
}

/// A heap has a stable base address. A movable heap can change block offsets.
pub struct NativeHeap {
    storage: Vec<u8>,
    base: usize,
    blocks: Vec<Block>,
    limit: usize,
    growth: usize,
    flags: u32,
}

impl NativeHeap {
    pub fn new(options: &HeapOptions) -> Option<Self> {
        if options.flags & !(HEAP_MOVEABLE | HEAP_VALIDATE_SIZE) != 0
            || options.flags == HEAP_VALIDATE_SIZE || options.initial == 0
        {
            return None;
        }
        let limit = options.limit - options.limit % ALIGN;
        let initial = rounded(options.initial)?;
        if initial > limit { return None; }
        let growth = rounded(if options.growth == 0 { DEFAULT_GROWTH } else { options.growth })?;
        let mut storage = Vec::<u8>::new();
        storage.try_reserve_exact(limit.checked_add(ALIGN - 1)?).ok()?;
        let base = (ALIGN - storage.as_ptr().addr() % ALIGN) % ALIGN;
        storage.resize(base + initial, 0);
        let mut blocks = Vec::new();
        blocks.try_reserve_exact(1).ok()?;
        blocks.push(Block { start: 0, span: initial, requested: 0, id: 0 });
        Some(Self { storage, base, blocks, limit, growth, flags: options.flags })
    }

    pub fn largest_free(&mut self, compact: bool) -> usize {
        if compact { self.compact(); }
        self.blocks.iter().filter(|block| block.id == 0).map(|block| block.span).max().unwrap_or_default()
    }

    pub fn allocate(&mut self, requested: usize) -> u32 {
        let Some(span) = rounded(requested.max(1)) else { return 0; };
        if span > self.limit || self.blocks.try_reserve(1).is_err() { return 0; }
        let Some(index) = self.first_fit(span) else {
            self.compact();
            return self.allocate_after_compaction(requested, span);
        };
        self.occupy(index, requested, span)
    }

    fn allocate_after_compaction(&mut self, requested: usize, span: usize) -> u32 {
        if let Some(index) = self.first_fit(span) {
            return self.occupy(index, requested, span);
        }

        let old_end = self.storage.len() - self.base;
        let tail = self.blocks.last().filter(|block| block.id == 0).map_or(0, |block| block.span);
        let available = self.limit - old_end;
        let missing = span - tail;
        if missing > available || self.blocks.try_reserve(2).is_err() { return 0; }
        let extra = missing.max(self.growth).min(available);
        self.storage.resize(self.base + old_end + extra, 0);
        if let Some(block) = self.blocks.last_mut().filter(|block| block.id == 0) {
            block.span += extra;
        } else {
            self.blocks.push(Block { start: old_end, span: extra, requested: 0, id: 0 });
        }
        self.occupy(self.blocks.len() - 1, requested, span)
    }

    fn first_fit(&self, span: usize) -> Option<usize> {
        self.blocks.iter().position(|block| block.id == 0 && block.span >= span)
    }

    fn occupy(&mut self, index: usize, requested: usize, span: usize) -> u32 {
        let Ok(id) = NEXT_BLOCK.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1)) else {
            return 0;
        };
        let block = &mut self.blocks[index];
        block.id = id;
        block.requested = requested;
        self.split(index, span);
        id
    }

    fn split(&mut self, index: usize, span: usize) {
        let block = &mut self.blocks[index];
        let tail = block.span - span;
        if tail != 0 {
            block.span = span;
            let start = block.end();
            self.blocks.insert(index + 1, Block { start, span: tail, requested: 0, id: 0 });
        }
    }

    pub fn release(&mut self, id: u32, length: usize) -> bool {
        let Some(index) = self.checked_block(id, length) else { return false; };
        self.blocks[index].id = 0;
        self.blocks[index].requested = 0;
        true
    }

    pub fn resize(&mut self, id: u32, old: usize, new: usize) -> u32 {
        let Some(index) = self.checked_block(id, old) else { return 0; };
        let previous = self.blocks[index].requested;
        if new <= previous {
            let Some(span) = rounded(new.max(1)) else { return 0; };
            if self.blocks.try_reserve(1).is_err() { return 0; }
            self.blocks[index].requested = new;
            self.split(index, span);
            return id;
        }

        let replacement = self.allocate(new);
        if replacement == 0 { return 0; }
        let old = self.payload_range(id).unwrap();
        let start = self.payload_range(replacement).unwrap().start;
        self.bytes().copy_within(old, start);
        let index = self.index(id).unwrap();
        self.blocks[index].id = 0;
        self.blocks[index].requested = 0;
        replacement
    }

    fn checked_block(&self, id: u32, length: usize) -> Option<usize> {
        let index = self.index(id)?;
        let ignore = self.flags & HEAP_MOVEABLE != 0 && self.flags & HEAP_VALIDATE_SIZE == 0;
        (ignore || self.blocks[index].requested == length).then_some(index)
    }

    fn index(&self, id: u32) -> Option<usize> {
        if id == 0 { return None; }
        self.blocks.iter().position(|block| block.id == id)
    }

    fn compact(&mut self) {
        if self.flags & HEAP_MOVEABLE != 0 {
            let mut end = 0;
            let bytes = &mut self.storage[self.base..];
            self.blocks.retain_mut(|block| {
                if block.id == 0 { return false; }
                if block.start != end {
                    bytes.copy_within(block.start..block.start + block.requested, end);
                    block.start = end;
                }
                end = block.end();
                true
            });
            let trailing = self.storage.len() - self.base - end;
            if trailing != 0 {
                // At least one free block was removed, leaving capacity for the tail.
                self.blocks.push(Block { start: end, span: trailing, requested: 0, id: 0 });
            }
        } else {
            let mut index = 1;
            while index < self.blocks.len() {
                if self.blocks[index - 1].id == 0 && self.blocks[index].id == 0 {
                    let span = self.blocks.remove(index).span;
                    self.blocks[index - 1].span += span;
                } else {
                    index += 1;
                }
            }
        }
    }

    pub fn payload_range(&self, id: u32) -> Option<Range<usize>> {
        let block = &self.blocks[self.index(id)?];
        Some(block.start..block.start + block.requested)
    }

    pub fn base_address(&mut self) -> *mut u8 {
        self.storage[self.base..].as_mut_ptr()
    }

    pub fn bytes(&mut self) -> &mut [u8] {
        &mut self.storage[self.base..]
    }
}

fn rounded(size: usize) -> Option<usize> {
    Some(size.checked_add(ALIGN - 1)? & !(ALIGN - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn growth_reallocates_and_preserves_every_previous_byte() {
        let options = HeapOptions { initial: 4096, limit: 8192, growth: 512, flags: 0 };
        let mut heap = NativeHeap::new(&options).unwrap();
        let base = heap.bytes().as_mut_ptr();
        assert_eq!(heap.largest_free(false), 4096);
        let id = heap.allocate(8);
        let old = heap.payload_range(id).unwrap();
        heap.bytes()[old.clone()].copy_from_slice(b"previous");
        assert_eq!(heap.largest_free(false), 4088);
        assert_eq!(heap.resize(id, 7, 72), 0);
        let grown = heap.resize(id, 8, 72);
        let after = heap.payload_range(grown).unwrap();
        assert_ne!(after.start, old.start);
        assert!(heap.payload_range(id).is_none());
        assert_eq!(&heap.bytes()[after.start..after.start + 8], b"previous");
        assert!(!heap.release(grown, 71));
        assert!(heap.release(grown, 72));
        assert!(!heap.release(grown, 72));
        assert!(heap.largest_free(false) < 4096);
        assert_eq!(heap.largest_free(true), 4096);
        let large = heap.allocate(6000);
        assert!(heap.payload_range(large).is_some());
        assert_eq!(heap.bytes().as_mut_ptr(), base);
        assert!(heap.bytes().len() >= 6000);
    }

    #[test]
    fn movable_objects_are_compacted_with_handles_and_data_intact() {
        let options = HeapOptions { initial: 48, limit: 48, growth: 0, flags: HEAP_MOVEABLE | HEAP_VALIDATE_SIZE };
        let mut heap = NativeHeap::new(&options).unwrap();
        let first = heap.allocate(8);
        let second = heap.allocate(8);
        let last = heap.allocate(24);
        let prior = heap.payload_range(second).unwrap();
        heap.bytes()[prior.clone()].copy_from_slice(b"movable!");
        assert!(!heap.release(second, 2));
        assert!(heap.release(first, 8));
        assert_eq!(heap.largest_free(false), 8);
        assert_eq!(heap.largest_free(true), 16);
        let after = heap.payload_range(second).unwrap();
        assert!(after.start < prior.start);
        assert_eq!(&heap.bytes()[after], b"movable!");
        assert_eq!(heap.resize(last, 24, 32), 0);
        assert_eq!(heap.payload_range(last).unwrap().len(), 24);
        let mut foreign = NativeHeap::new(&options).unwrap();
        assert!(!foreign.release(second, 8));
    }
}
