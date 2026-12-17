//! Page source for the shared guest allocator before virtual memory is available.
use super::heap::{Heap, Pages};
use core::{
    alloc::{GlobalAlloc, Layout},
    ptr::{self, NonNull},
};

const PAGE: usize = dcpu32_os_abi::vm::PAGE_SIZE as usize;
const COUNT: usize = 256;
#[repr(align(4096))]
struct Pool([u8; PAGE * COUNT]);
static mut POOL: Pool = Pool([0; PAGE * COUNT]);

struct FreePages([bool; COUNT]);
unsafe impl Pages for FreePages {
    fn map(&mut self, length: usize) -> Option<NonNull<u8>> {
        let n = length.checked_div(PAGE)?;
        if n == 0 || n * PAGE != length {
            return None;
        }
        let first = self
            .0
            .windows(n)
            .position(|run| run.iter().all(|free| *free))?;
        self.0[first..first + n].fill(false);
        NonNull::new(unsafe { (&raw mut POOL).cast::<u8>().add(first * PAGE) })
    }

    unsafe fn unmap(&mut self, extent: NonNull<u8>, length: usize) -> bool {
        let first = extent.as_ptr().offset_from((&raw mut POOL).cast::<u8>()) as usize / PAGE;
        self.0[first..first + length / PAGE].fill(true);
        true
    }
}

static mut HEAP: Heap = Heap::new();
static mut FREE: FreePages = FreePages([true; COUNT]);

pub struct TabletAllocator(());
impl TabletAllocator {
    /// # Safety
    /// All allocations must run on one core without preemption or reentry.
    pub const unsafe fn new() -> Self {
        Self(())
    }
}

unsafe impl GlobalAlloc for TabletAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        allocate(layout.size(), layout.align())
    }
    unsafe fn dealloc(&self, address: *mut u8, _: Layout) {
        release(address)
    }
}

pub(crate) fn allocate(size: usize, alignment: usize) -> *mut u8 {
    unsafe {
        (*(&raw mut HEAP))
            .allocate(size, alignment, &mut *(&raw mut FREE))
            .map_or(ptr::null_mut(), NonNull::as_ptr)
    }
}
pub(crate) unsafe fn release(address: *mut u8) {
    if let Some(address) = NonNull::new(address) {
        unsafe { (*(&raw mut HEAP)).release(address, &mut *(&raw mut FREE)) }
    }
}
