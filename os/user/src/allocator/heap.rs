//! Coalescing heap over page extents. Headers and the free list live in the heap.
use core::{mem::size_of, ptr::{self, NonNull}};

pub(crate) const ALIGN: usize = 8;
const PAGE: usize = dcpu32_os_abi::vm::PAGE_SIZE as usize;
const CHUNK: usize = 4 * PAGE;
const LIVE: usize = 1;

/// A successful map returns exclusive page-aligned storage of the requested
/// length. An unsuccessful unmap must leave its old extent accessible.
pub(super) unsafe trait Pages {
    fn map(&mut self, length: usize) -> Option<NonNull<u8>>;
    unsafe fn unmap(&mut self, extent: NonNull<u8>, length: usize) -> bool;
}

#[repr(C, align(8))]
struct Extent {
    length: usize,
}

#[repr(C, align(8))]
struct Block {
    span: usize,
    previous: usize,
    requested: usize,
    extent: *mut Extent,
    free_prev: *mut Block,
    free_next: *mut Block,
}

const EXTENT: usize = size_of::<Extent>();
const HEADER: usize = size_of::<Block>();
const MIN_BLOCK: usize = HEADER + ALIGN;

impl Block {
    fn new(extent: *mut Extent, span: usize, previous: usize) -> Self {
        Self {
            extent, span, previous, requested: 0,
            free_prev: ptr::null_mut(), free_next: ptr::null_mut(),
        }
    }

    fn size(&self) -> usize {
        self.span & !LIVE
    }

    fn free(&self) -> bool {
        self.span & LIVE == 0
    }
}

pub(super) struct Heap {
    first: *mut Block,
    spare: *mut Extent,
}

impl Heap {
    pub(super) const fn new() -> Self {
        Self { first: ptr::null_mut(), spare: ptr::null_mut() }
    }

    pub(super) fn allocate(&mut self, size: usize, alignment: usize, pages: &mut impl Pages) -> Option<NonNull<u8>> {
        let alignment = alignment.max(ALIGN);
        let needed = block_size(size)?;
        let (mut block, prefix) = match unsafe { self.find(needed, alignment) } {
            Some(found) => found,
            None => {
                let block = unsafe { self.grow(needed, alignment, pages)? };
                (block, unsafe { aligned_prefix(block, needed, alignment)? })
            }
        };
        // Only this heap owns the block and list links. No references to
        // payloads are formed while editing adjacent headers.
        unsafe {
            if self.spare == (*block).extent {
                self.spare = ptr::null_mut();
            }
            self.unlink(block);
            if prefix != 0 {
                let aligned = split(block, prefix);
                self.insert(block);
                block = aligned;
            }
            self.finish(block, needed, size, pages);
            Some(NonNull::new_unchecked(block.cast::<u8>().add(HEADER)))
        }
    }

    /// # Safety
    /// The pointer must come from this heap and still be allocated.
    pub(super) unsafe fn release(&mut self, address: NonNull<u8>, pages: &mut impl Pages) {
        let block = unsafe { address.as_ptr().sub(HEADER).cast::<Block>() };
        unsafe { self.release_block(block, pages) };
    }

    /// # Safety
    /// The pointer must come from this heap and still be allocated. It must
    /// already satisfy the requested alignment.
    pub(super) unsafe fn resize(
        &mut self, address: NonNull<u8>, size: usize, alignment: usize, pages: &mut impl Pages,
    ) -> Option<NonNull<u8>> {
        let needed = block_size(size)?;
        let block = unsafe { address.as_ptr().sub(HEADER).cast::<Block>() };
        unsafe {
            if (*block).size() >= needed {
                self.finish(block, needed, size, pages);
                return Some(address);
            }
            let next = following(block);
            if !next.is_null() && (*next).free() && (*block).size() + (*next).size() >= needed {
                self.unlink(next);
                join(block, next);
                self.finish(block, needed, size, pages);
                return Some(address);
            }
            // Do not touch the old allocation until its replacement exists.
            let grown = self.allocate(size, alignment, pages)?;
            ptr::copy_nonoverlapping(address.as_ptr(), grown.as_ptr(), size.min((*block).requested));
            self.release_block(block, pages);
            Some(grown)
        }
    }

    unsafe fn find(&self, needed: usize, alignment: usize) -> Option<(*mut Block, usize)> {
        let mut block = self.first;
        while !block.is_null() {
            if let Some(prefix) = unsafe { aligned_prefix(block, needed, alignment) } {
                return Some((block, prefix));
            }
            block = unsafe { (*block).free_next };
        }
        None
    }

    unsafe fn grow(&mut self, needed: usize, alignment: usize, pages: &mut impl Pages) -> Option<*mut Block> {
        let extra = if alignment > ALIGN { (alignment - 1).checked_add(MIN_BLOCK)? } else { 0 };
        let bytes = EXTENT.checked_add(needed)?.checked_add(extra)?;
        let minimum = align_up(bytes, PAGE).filter(|&n| n <= isize::MAX as usize)?;
        unsafe {
            if !self.spare.is_null() {
                let spare = self.spare;
                let first = spare.cast::<u8>().add(EXTENT).cast::<Block>();
                self.unlink(first);
                if pages.unmap(NonNull::new_unchecked(spare.cast()), (*spare).length) {
                    self.spare = ptr::null_mut();
                } else {
                    self.insert(first);
                }
            }
            let preferred = minimum.max(CHUNK);
            let (memory, length) = match pages.map(preferred) {
                Some(memory) => (memory, preferred),
                None if preferred != minimum => (pages.map(minimum)?, minimum),
                None => return None,
            };
            let extent = memory.cast::<Extent>().as_ptr();
            extent.write(Extent { length });
            let first = memory.as_ptr().add(EXTENT).cast::<Block>();
            first.write(Block::new(extent, length - EXTENT, 0));
            self.insert(first);
            Some(first)
        }
    }

    unsafe fn finish(&mut self, block: *mut Block, needed: usize, size: usize, pages: &mut impl Pages) {
        unsafe {
            let tail = if (*block).size() - needed >= MIN_BLOCK { split(block, needed) } else { ptr::null_mut() };
            (*block).requested = size;
            (*block).span |= LIVE;
            if !tail.is_null() {
                self.release_block(tail, pages);
            }
        }
    }

    unsafe fn release_block(&mut self, mut block: *mut Block, pages: &mut impl Pages) {
        unsafe {
            (*block).span &= !LIVE;
            let previous = (*block).previous;
            if previous != 0 {
                let before = block.cast::<u8>().sub(previous).cast::<Block>();
                if (*before).free() {
                    self.unlink(before);
                    join(before, block);
                    block = before;
                }
            }
            let next = following(block);
            if !next.is_null() && (*next).free() {
                self.unlink(next);
                join(block, next);
            }
            let extent = (*block).extent;
            let length = (*extent).length;
            if (*block).previous == 0 && (*block).size() == length - EXTENT {
                if self.spare.is_null() && length == CHUNK {
                    self.spare = extent;
                } else if pages.unmap(NonNull::new_unchecked(extent.cast()), length) {
                    return;
                }
            }
            self.insert(block);
        }
    }

    unsafe fn insert(&mut self, block: *mut Block) {
        unsafe {
            (*block).free_prev = ptr::null_mut();
            (*block).free_next = self.first;
            if !self.first.is_null() {
                (*self.first).free_prev = block;
            }
            self.first = block;
        }
    }

    unsafe fn unlink(&mut self, block: *mut Block) {
        unsafe {
            let (previous, next) = ((*block).free_prev, (*block).free_next);
            if previous.is_null() {
                self.first = next;
            } else {
                (*previous).free_next = next;
            }
            if !next.is_null() {
                (*next).free_prev = previous;
            }
        }
    }
}

fn align_up(value: usize, alignment: usize) -> Option<usize> {
    value.checked_add(alignment - 1).map(|n| n & !(alignment - 1))
}

fn block_size(requested: usize) -> Option<usize> {
    align_up(requested.max(1), ALIGN)?.checked_add(HEADER)
        .filter(|&size| size <= isize::MAX as usize)
}

unsafe fn aligned_prefix(block: *mut Block, needed: usize, alignment: usize) -> Option<usize> {
    let start = (block as usize).checked_add(HEADER)?;
    let mut prefix = align_up(start, alignment)? - start;
    if (1..MIN_BLOCK).contains(&prefix) {
        prefix = align_up(start.checked_add(MIN_BLOCK)?, alignment)? - start;
    }
    (needed.checked_add(prefix)? <= unsafe { (*block).size() }).then_some(prefix)
}

unsafe fn following(block: *mut Block) -> *mut Block {
    unsafe {
        let after = block.cast::<u8>().add((*block).size());
        let extent = (*block).extent;
        let end = extent.cast::<u8>().add((*extent).length);
        if after == end { ptr::null_mut() } else { after.cast() }
    }
}

unsafe fn split(block: *mut Block, length: usize) -> *mut Block {
    unsafe {
        let remaining = (*block).size() - length;
        let suffix = block.cast::<u8>().add(length).cast::<Block>();
        suffix.write(Block::new((*block).extent, remaining, length));
        (*block).span = length;
        let next = following(suffix);
        if !next.is_null() {
            (*next).previous = remaining;
        }
        suffix
    }
}

unsafe fn join(block: *mut Block, next: *mut Block) {
    unsafe {
        let length = (*block).size() + (*next).size();
        (*block).span = length;
        let following = following(block);
        if !following.is_null() {
            (*following).previous = length;
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use self::std::{alloc::{alloc_zeroed, dealloc, Layout}, vec::Vec};

    struct Backing {
        extents: Vec<(NonNull<u8>, usize)>,
        mapping_allowed: bool,
        requests: usize,
    }

    unsafe impl Pages for Backing {
        fn map(&mut self, length: usize) -> Option<NonNull<u8>> {
            self.requests += 1;
            if !self.mapping_allowed {
                return None;
            }
            let layout = Layout::from_size_align(length, PAGE).ok()?;
            let address = NonNull::new(unsafe { alloc_zeroed(layout) })?;
            self.extents.push((address, length));
            Some(address)
        }

        unsafe fn unmap(&mut self, address: NonNull<u8>, length: usize) -> bool {
            let index = self.extents.iter().position(|&entry| entry == (address, length)).unwrap();
            self.extents.swap_remove(index);
            unsafe { dealloc(address.as_ptr(), Layout::from_size_align(length, PAGE).unwrap()) };
            true
        }
    }

    impl Drop for Backing {
        fn drop(&mut self) {
            for (address, length) in self.extents.drain(..) {
                unsafe { dealloc(address.as_ptr(), Layout::from_size_align(length, PAGE).unwrap()) };
            }
        }
    }

    #[test]
    fn realloc_joins_neighbors_and_preserves_bytes_on_failure() {
        let mut pages = Backing { extents: Vec::new(), mapping_allowed: true, requests: 0 };
        let mut heap = Heap::new();
        let first = heap.allocate(64, ALIGN, &mut pages).unwrap();
        let second = heap.allocate(128, ALIGN, &mut pages).unwrap();
        let guard = heap.allocate(32, ALIGN, &mut pages).unwrap();
        assert_eq!(pages.requests, 1);
        unsafe {
            first.as_ptr().write_bytes(37, 64);
            guard.as_ptr().write(19);
            heap.release(second, &mut pages);
            assert_eq!(heap.resize(first, 160, ALIGN, &mut pages), Some(first));
            assert_eq!(heap.resize(first, 10, ALIGN, &mut pages), Some(first));
            pages.mapping_allowed = false;
            assert_eq!(heap.resize(first, CHUNK * 2, ALIGN, &mut pages), None);
            assert_eq!(core::slice::from_raw_parts(first.as_ptr(), 10), &[37; 10]);
            assert_eq!(guard.as_ptr().read(), 19);
            heap.release(guard, &mut pages);
            heap.release(first, &mut pages);
            let aligned = heap.allocate(160, PAGE * 2, &mut pages).unwrap();
            assert_eq!(aligned.as_ptr() as usize % (PAGE * 2), 0);
            heap.release(aligned, &mut pages);
        }
        assert_eq!(pages.extents.len(), 1);
    }

    #[test]
    fn freeing_an_extent_keeps_at_most_one_small_spare() {
        let mut pages = Backing { extents: Vec::new(), mapping_allowed: true, requests: 0 };
        let mut heap = Heap::new();
        let first = heap.allocate(CHUNK / 2, ALIGN, &mut pages).unwrap();
        let second = heap.allocate(CHUNK / 2, ALIGN, &mut pages).unwrap();
        let large = heap.allocate(CHUNK * 2, ALIGN, &mut pages).unwrap();
        assert_eq!(pages.extents.len(), 3);
        unsafe {
            heap.release(large, &mut pages);
            heap.release(first, &mut pages);
            heap.release(second, &mut pages);
        }
        assert_eq!(pages.extents.len(), 1);
        pages.mapping_allowed = false;
        assert!(heap.allocate(CHUNK, ALIGN, &mut pages).is_none());
        assert!(pages.extents.is_empty());
        assert!(heap.allocate(usize::MAX, ALIGN, &mut pages).is_none());
    }
}
