//! Guest virtual memory. File data is read through the POSIX client.
pub use dcpu32_os_abi::vm::{
    MAP_ANONYMOUS, MAP_FIXED, MAP_PRIVATE, MAP_SHARED, PAGE_SIZE, PROT_EXEC, PROT_NONE, PROT_READ,
    PROT_WRITE,
};
use dcpu32_os_abi::vm::{
    PreparedMapping, FILE_MAPPING_SHARED, FILE_MAPPING_SLOTS, MAP, PROTECT, PUBLISH_FILE_CALLER, UNMAP,
};

use crate::{
    stat::{S_IFMT, S_IFREG},
    EACCES, EINVAL, ENODEV, ENOMEM, EOVERFLOW, F_GETFL, O_ACCMODE, O_RDONLY, O_RDWR,
};

pub const MAP_ANON: u32 = MAP_ANONYMOUS;

fn invoke(operation: u32, address: *mut u8, arguments: [u32; 4]) -> Result<u32, u32> {
    let reply = crate::transport::invoke(operation, address as u32, arguments);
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
    if flags & MAP_ANONYMOUS != 0 {
        if fd != -1 || offset != 0 {
            return Err(EINVAL);
        }
        return invoke(MAP, address, [length as u32, protection, flags, 0])
            .map(|address| address as *mut u8);
    }
    unsafe { map_file(address, length, protection, flags, fd, offset) }
}

unsafe fn map_file(
    address: *mut u8, length: usize, protection: u32, flags: u32, fd: i32, offset: i64,
) -> Result<*mut u8, u32> {
    let fixed = flags & MAP_FIXED != 0;
    let kind = flags & (MAP_PRIVATE | MAP_SHARED);
    if flags & !(MAP_PRIVATE | MAP_SHARED | MAP_FIXED) != 0
        || !matches!(kind, MAP_PRIVATE | MAP_SHARED)
        || length == 0
        || offset < 0
        || offset % i64::from(PAGE_SIZE) != 0
        || (fixed && (address.is_null() || address as u32 % PAGE_SIZE != 0))
        || protection & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0
    {
        return Err(EINVAL);
    }
    if protection & (PROT_WRITE | PROT_EXEC) == (PROT_WRITE | PROT_EXEC) {
        return Err(EACCES);
    }
    let access = crate::fcntl(fd, F_GETFL, 0)? as u32 & O_ACCMODE;
    if !matches!(access, O_RDONLY | O_RDWR)
        || (kind == MAP_SHARED && protection & PROT_WRITE != 0 && access != O_RDWR)
    {
        return Err(EACCES);
    }
    let info = crate::fstat(fd)?;
    if info.st_mode & S_IFMT != S_IFREG {
        return Err(ENODEV);
    }
    offset.checked_add(length as i64).ok_or(EOVERFLOW)?;
    let mask = PAGE_SIZE as usize - 1;
    let rounded = length.checked_add(mask).ok_or(ENOMEM)? & !mask;
    let readable = (info.st_size.saturating_sub(offset).max(0) as u64).min(rounded as u64) as usize;
    let staging = invoke(MAP, address, [length as u32, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, 0])? as *mut u8;
    let result = (|| {
        let mut copied = 0;
        while copied < readable {
            let count = unsafe {
                crate::client::pread_into(fd, staging.add(copied), readable - copied, offset + copied as i64)
            }?;
            if count == 0 {
                break;
            }
            copied += count;
        }
        let mapping = PreparedMapping {
            address: staging as u32, length: length as u32, protection, copied: copied as u32,
            destination: if fixed { address as u32 } else { 0 },
        };
        let operation = if kind == MAP_SHARED {
            crate::protocol::PUBLISH_SHARED_FILE_MAPPING
        } else {
            crate::protocol::PUBLISH_FILE_MAPPING
        };
        crate::transport::call_read_buffer(operation, fd as u32, &mapping.to_bytes())
            .map(|address| address as *mut u8)
    })();
    if result.is_err() {
        // The publish operation preserves the staging mapping on failure.
        let _ = unsafe { munmap(staging, length) };
    }
    result
}

/// Publish pages in the current client of the POSIX service.
pub fn publish_caller(caller: u32, mapping: PreparedMapping, lease: u32, shared: bool) -> Result<u32, u32> {
    let mask = PAGE_SIZE - 1;
    if (mapping.address | mapping.destination) & mask != 0
        || mapping.protection & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0
        || !(1..=FILE_MAPPING_SLOTS as u32).contains(&lease)
    {
        return Err(EINVAL);
    }
    let mode = if shared { FILE_MAPPING_SHARED } else { 0 };
    let reply = crate::transport::invoke(PUBLISH_FILE_CALLER, caller, [
        mapping.address | mapping.protection, mapping.length, mapping.copied, mapping.destination | lease | mode,
    ]);
    if reply.status == 0 { Ok(reply.words[0]) } else { Err(reply.words[0]) }
}

/// # Safety
/// There must be no live references into the unmapped pages.
pub unsafe fn munmap(address: *mut u8, length: usize) -> Result<(), u32> {
    invoke(UNMAP, address, [length as u32, 0, 0, 0]).map(|_| ())
}

/// # Safety
/// The new protections must allow all accesses required by live Rust values.
pub unsafe fn mprotect(address: *mut u8, length: usize, protection: u32) -> Result<(), u32> {
    invoke(PROTECT, address, [length as u32, protection, 0, 0]).map(|_| ())
}
