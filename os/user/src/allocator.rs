//! Page-backed allocator shared by C and opt-in Rust applications.
#[cfg(any(test, target_arch = "dcpu32", target_arch = "aarch64"))]
mod heap;
#[cfg(target_arch = "dcpu32")]
mod buffer;
#[cfg(target_arch = "dcpu32")]
pub use buffer::Buffer;
#[cfg(not(target_arch = "dcpu32"))]
mod host_buffer;
#[cfg(not(target_arch = "dcpu32"))]
pub use host_buffer::Buffer;

#[cfg(target_arch = "dcpu32")]
mod guest {
    use super::heap::{Heap, Pages};
    use core::{alloc::{GlobalAlloc, Layout}, ptr::{self, NonNull}};

    pub(crate) use super::heap::ALIGN;
    // Also serializes publication of fork callbacks and the address-space snapshot.
    static HEAP_LOCK: crate::pthread::Mutex = crate::pthread::Mutex::new();

    pub(crate) fn with_heap_lock<T>(operation: impl FnOnce() -> T) -> T {
        HEAP_LOCK.lock().expect("lock guest heap");
        let result = operation();
        HEAP_LOCK.unlock().expect("unlock guest heap");
        result
    }

    static mut HEAP: Heap = Heap::new();

    struct GuestPages;

    unsafe impl Pages for GuestPages {
        fn map(&mut self, length: usize) -> Option<NonNull<u8>> {
            use crate::vm::{self, MAP_ANONYMOUS, MAP_PRIVATE, PROT_READ, PROT_WRITE};
            let address = unsafe {
                vm::mmap(ptr::null_mut(), length, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0)
            }.ok()?;
            NonNull::new(address)
        }

        unsafe fn unmap(&mut self, extent: NonNull<u8>, length: usize) -> bool {
            unsafe { crate::vm::munmap(extent.as_ptr(), length).is_ok() }
        }
    }

    pub(crate) fn allocate(size: usize, alignment: usize) -> *mut u8 {
        with_heap_lock(|| {
            let heap = unsafe { &mut *ptr::addr_of_mut!(HEAP) };
            heap.allocate(size, alignment, &mut GuestPages).map_or(ptr::null_mut(), NonNull::as_ptr)
        })
    }

    pub(crate) unsafe fn release(address: *mut u8) {
        if let Some(address) = NonNull::new(address) {
            with_heap_lock(|| unsafe { (*ptr::addr_of_mut!(HEAP)).release(address, &mut GuestPages) });
        }
    }

    pub(crate) unsafe fn resize(address: *mut u8, size: usize, alignment: usize) -> *mut u8 {
        let Some(address) = NonNull::new(address) else {
            return allocate(size, alignment);
        };
        with_heap_lock(|| unsafe {
            (*ptr::addr_of_mut!(HEAP)).resize(address, size, alignment, &mut GuestPages)
                .map_or(ptr::null_mut(), NonNull::as_ptr)
        })
    }

    /// Install with `#[global_allocator]` in a guest application.
    /// Rust and C share the process's heap.
    pub struct Allocator;

    unsafe impl GlobalAlloc for Allocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            allocate(layout.size(), layout.align())
        }

        unsafe fn dealloc(&self, address: *mut u8, _: Layout) {
            unsafe { release(address) };
        }

        unsafe fn realloc(&self, address: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            unsafe { resize(address, size, layout.align()) }
        }
    }
}

#[cfg(target_arch = "dcpu32")]
pub use guest::Allocator;
#[cfg(target_arch = "dcpu32")]
pub(crate) use guest::{allocate, release, resize, with_heap_lock, ALIGN};

#[cfg(target_arch = "aarch64")]
#[path = "../arm64/pages.rs"]
pub mod tablet;

#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub(crate) use {heap::ALIGN, tablet::{allocate,release}};
