//! Guest virtual memory. Anonymous memory is owned by the calling process.
pub use dcpu32_os_abi::vm::{
    MAP_ANONYMOUS, MAP_FIXED, MAP_PRIVATE, MAP_SHARED, PAGE_SIZE, PROT_EXEC, PROT_NONE, PROT_READ,
    PROT_WRITE,
};
use dcpu32_os_abi::vm::{MAP, PROTECT, UNMAP};

pub const MAP_ANON: u32 = MAP_ANONYMOUS;

fn invoke(operation: u32, address: *mut u8, length: usize, protection: u32, flags: u32) -> Result<u32, u32> {
    let reply = crate::transport::invoke(operation, address as u32, [length as u32, protection, flags, 0]);
    if reply.status == 0 {
        Ok(reply.words[0])
    } else {
        Err(if reply.words[0] != 0 { reply.words[0] } else { crate::EIO })
    }
}

/// # Safety
/// A fixed mapping must not replace memory referenced by any live Rust value.
pub unsafe fn mmap(
    address: *mut u8, length: usize, protection: u32, flags: u32, fd: i32, offset: i64,
) -> Result<*mut u8, u32> {
    if flags & MAP_ANONYMOUS != 0 && (fd != -1 || offset != 0) {
        return Err(crate::EINVAL);
    }
    invoke(MAP, address, length, protection, flags).map(|address| address as *mut u8)
}

/// # Safety
/// There must be no live references into the unmapped pages.
pub unsafe fn munmap(address: *mut u8, length: usize) -> Result<(), u32> {
    invoke(UNMAP, address, length, 0, 0).map(|_| ())
}

/// # Safety
/// The new protections must allow all accesses required by live Rust values.
pub unsafe fn mprotect(address: *mut u8, length: usize, protection: u32) -> Result<(), u32> {
    invoke(PROTECT, address, length, protection, 0).map(|_| ())
}
