//! Guest virtual memory. File data is read through the POSIX client.
pub use dcpu32_os_abi::vm::{
    MAP_ANONYMOUS, MAP_FIXED, MAP_PRIVATE, MAP_SHARED, MCL_CURRENT, MCL_FUTURE, MS_ASYNC, MS_INVALIDATE, MS_SYNC,
    PAGE_SIZE, POSIX_MADV_DONTNEED, POSIX_MADV_NORMAL, POSIX_MADV_RANDOM, POSIX_MADV_SEQUENTIAL,
    POSIX_MADV_WILLNEED, PROT_EXEC, PROT_NONE, PROT_READ, PROT_WRITE,
    POSIX_TYPED_MEM_ALLOCATE, POSIX_TYPED_MEM_ALLOCATE_CONTIG, POSIX_TYPED_MEM_MAP_ALLOCATABLE,
};
use dcpu32_os_abi::vm::{
    PreparedMapping, SharedMapRequest, SharedMapping, ACK_MAPPED_WRITE_TIMES, ACTIVE_WRITE_TIMES,
    ADVISE, BORROW_SHARED_CALLER, FILE_MAPPING_SLOTS, LOCK_PROCESS, LOCK_RANGE, MEMORY_LOCK, UNLOCK_PROCESS, UNLOCK_RANGE,
    MAP, MAPPED_WRITE_RANGE, MAP_SHARED_CALLER, PROTECT, PUBLISH_FILE_CALLER, RELEASED_WRITE_TIMES,
    SHARED_LEASES_CALLER, UNMAP,
};

use crate::{file_io::FileIoPin, protocol::{IO_PIN_READ, PUBLISH_PINNED_FILE_MAPPING}, EACCES, EAGAIN, EINVAL, ENOMEM, EOVERFLOW};

pub const MAP_ANON: u32 = MAP_ANONYMOUS;

pub fn posix_typed_mem_open(name: &[u8], oflag: u32, tflag: u32) -> Result<i32, u32> {
    crate::client::path_at(crate::protocol::TYPED_MEM_OPEN, crate::AT_FDCWD, name, oflag, tflag)
        .map(|fd| fd as i32)
}

pub fn posix_typed_mem_get_info(fd: i32) -> Result<usize, u32> {
    crate::transport::call([crate::protocol::TYPED_MEM_INFO, fd as u32, 0, 0]).map(|length| length as usize)
}

/// Return the pool offset, contiguous bytes, and originating descriptor.
pub fn posix_mem_offset(address: *const u8, length: usize) -> Result<(i64, usize, i32), u32> {
    let [_, offset, contiguous, fd] = crate::transport::call_words([
        crate::protocol::TYPED_MEM_OFFSET, address as u32, length as u32, 0,
    ])?;
    Ok((i64::from(offset), contiguous as usize, fd as i32))
}

pub fn borrowed_region_caller(caller: u32, address: u32, length: u32, leases: u64) -> Result<[u32; 3], u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::vm::BORROWED_REGION_CALLER, caller,
        [address, length, leases as u32, (leases >> 32) as u32]);
    if reply.status == 0 {
        Ok([reply.words[0], reply.words[1], reply.words[2]])
    } else {
        Err(reply.words[0])
    }
}

fn invoke(operation: u32, address: *mut u8, arguments: [u32; 4]) -> Result<u32, u32> {
    let reply = crate::transport::invoke(operation, address as u32, arguments);
    if reply.status == 0 {
        Ok(reply.words[0])
    } else {
        Err(if reply.words[0] != 0 { reply.words[0] } else { crate::EIO })
    }
}

/// Allocate a shared DMA extent in the graphics service's isolated aperture.
pub(crate) fn map_dma(physical: u32, bytes: usize) -> Result<u32, u32> {
    invoke(dcpu32_os_abi::vm::DMA_MAP, physical as *mut u8, [bytes as u32, 0, 0, 0])
}

/// Allocate physically contiguous shared backing in the POSIX service.
pub fn allocate_contiguous_shared(length: usize) -> Result<*mut u8, u32> {
    let length = u32::try_from(length).map_err(|_| EOVERFLOW)?;
    invoke(dcpu32_os_abi::vm::ALLOC_CONTIGUOUS, core::ptr::null_mut(), [length, 0, 0, 0])
        .map(|address| address as *mut u8)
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
    if kind == MAP_SHARED {
        let request = SharedMapRequest {
            address: address as u32, length: length as u32, protection,
            flags: flags & MAP_FIXED, offset: offset as u64,
        };
        return crate::transport::call_read_buffer(crate::protocol::MAP_SHARED_FILE, fd as u32, &request.to_bytes())
            .map(|address| address as *mut u8);
    }
    let (file, file_length) = FileIoPin::for_mapping(fd)?;
    offset.checked_add(length as i64).ok_or(EOVERFLOW)?;
    let mask = PAGE_SIZE as usize - 1;
    let rounded = length.checked_add(mask).ok_or(ENOMEM)? & !mask;
    let readable = file_length.saturating_sub(offset as u64).min(rounded as u64) as usize;
    let staging = invoke(MAP, address, [length as u32, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, 0])? as *mut u8;
    let result = (|| {
        let mut copied = 0;
        while copied < readable {
            let count = unsafe {
                file.transfer(
                    staging.add(copied).cast(), readable - copied, offset + copied as i64,
                    dcpu32_os_abi::CALL_WRITE_VECTOR, IO_PIN_READ,
                )
            }?;
            if count == 0 {
                break;
            }
            copied += count;
        }
        let mapping = PreparedMapping {
            address: staging as u32, length: length as u32, protection, offset: offset as u64, copied: copied as u32,
            destination: if fixed { address as u32 } else { 0 },
        };
        crate::transport::call_read_buffer(PUBLISH_PINNED_FILE_MAPPING, file.key(), &mapping.to_bytes())
            .map(|address| address as *mut u8)
    })();
    if result.is_err() {
        // The publish operation preserves the staging mapping on failure.
        let _ = unsafe { munmap(staging, length) };
    }
    result
}

/// Publish pages in the current client of the POSIX service.
pub fn publish_caller(caller: u32, mapping: PreparedMapping, lease: u32) -> Result<u32, u32> {
    let mask = PAGE_SIZE - 1;
    if (mapping.address | mapping.destination) & mask != 0
        || mapping.protection & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0
        || !(1..=FILE_MAPPING_SLOTS as u32).contains(&lease)
    {
        return Err(EINVAL);
    }
    let reply = crate::transport::invoke(PUBLISH_FILE_CALLER, caller, [
        mapping.address | mapping.protection, mapping.length, mapping.copied, mapping.destination | lease,
    ]);
    if reply.status == 0 { Ok(reply.words[0]) } else { Err(reply.words[0]) }
}

/// Map resident object pages or transfer missing frames from this service.
pub fn map_shared_caller(
    caller: u32, mut mapping: SharedMapping, fill: &mut dyn FnMut(&mut [u8]) -> Result<(), u32>,
) -> Result<u32, u32> {
    let publish = |mapping: SharedMapping| {
        let bytes = mapping.to_bytes();
        let reply = crate::transport::invoke(MAP_SHARED_CALLER, caller, [bytes.as_ptr() as u32, 0, 0, 0]);
        if reply.status == 0 { Ok(reply.words[0]) } else { Err(reply.words[0]) }
    };
    match publish(mapping) {
        Err(EAGAIN) if mapping.bytes != 0 => (),
        result => return result,
    }
    let staging = invoke(
        MAP, core::ptr::null_mut(),
        [mapping.bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, 0],
    )? as *mut u8;
    mapping.staging = staging as u32;
    // The mapping is private to this service. The mutable slice ends before
    // publish can move any of its physical frames to the client.
    let result = fill(unsafe { core::slice::from_raw_parts_mut(staging, mapping.bytes as usize) })
        .and_then(|()| publish(mapping));
    let _ = unsafe { munmap(staging, mapping.bytes as usize) };
    result
}

/// Alias a filesystem service's shared RAM into the current POSIX caller.
/// The service determines the maximum write permission from the open file.
pub fn borrow_shared_caller(
    caller: u32, owner: u32, mapping: SharedMapping, writable: bool,
) -> Result<u32, u32> {
    borrow_shared(caller, owner, mapping, writable, 0)
}

/// Map POSIX-owned backing without occupying pages in the usage query.
pub fn borrow_shared_keep_available(caller: u32, mapping: SharedMapping, writable: bool) -> Result<u32, u32> {
    borrow_shared(caller, dcpu32_os_abi::SERVER_PID, mapping, writable, dcpu32_os_abi::vm::BORROW_KEEP_AVAILABLE)
}

/// Map the selected pool pages in ascending order into one virtual range.
pub fn borrow_shared_selected(caller: u32, mapping: SharedMapping, writable: bool) -> Result<u32, u32> {
    borrow_shared(caller, dcpu32_os_abi::SERVER_PID, mapping, writable, dcpu32_os_abi::vm::BORROW_SELECTED_PAGES)
}

fn borrow_shared(caller: u32, owner: u32, mapping: SharedMapping, writable: bool, mode: u32) -> Result<u32, u32> {
    let bytes = mapping.to_bytes();
    let reply = crate::transport::invoke(
        BORROW_SHARED_CALLER, caller,
        [bytes.as_ptr() as u32, owner, if writable { PROT_WRITE } else { 0 }, mode],
    );
    if reply.status == 0 { Ok(reply.words[0]) } else { Err(reply.words[0]) }
}

/// Return occupied pages in a borrowed backing object starting at a page offset.
pub fn borrowed_page_usage(lease: u32, first_page: u32) -> Result<u64, u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::vm::BORROWED_PAGE_USAGE, 0, [lease, first_page, 0, 0]);
    if reply.status == 0 {
        Ok(u64::from(reply.words[0]) | (u64::from(reply.words[1]) << 32))
    } else {
        Err(reply.words[0])
    }
}

pub fn alias_anonymous_caller(
    caller: u32, source: u32, length: u32, destination: Option<u32>, writable: bool,
) -> Result<u32, u32> {
    invoke(
        dcpu32_os_abi::vm::ALIAS_ANONYMOUS_CALLER, caller as *mut u8,
        [source, length, destination.unwrap_or(0), PROT_READ | if writable { PROT_WRITE } else { 0 }],
    )
}

pub fn detach_anonymous_caller(caller: u32, address: u32, length: u32) -> Result<(), u32> {
    invoke(dcpu32_os_abi::vm::DETACH_ANONYMOUS_CALLER, caller as *mut u8, [address, length, 0, 0]).map(|_| ())
}

/// Inspect the caller's mappings and collect pending file timestamp updates.
pub fn shared_leases_caller(caller: u32, address: u32, length: u32, invalidate: bool) -> Result<(u64, u64), u32> {
    let reply = crate::transport::invoke(SHARED_LEASES_CALLER, caller, [address, length, 1, u32::from(invalidate)]);
    if reply.status == 0 {
        let [lo, hi, times_lo, times_hi] = reply.words;
        Ok((u64::from(lo) | (u64::from(hi) << 32), u64::from(times_lo) | (u64::from(times_hi) << 32)))
    } else {
        Err(reply.words[0])
    }
}

pub fn acknowledge_write_times(leases: u64) -> Result<(), u32> {
    let reply = crate::transport::invoke(ACK_MAPPED_WRITE_TIMES, 0, [leases as u32, (leases >> 32) as u32, 0, 0]);
    if reply.status == 0 { Ok(()) } else { Err(reply.words[0]) }
}

pub fn released_write_times(leases: u64) -> Result<u64, u32> {
    let reply = crate::transport::invoke(RELEASED_WRITE_TIMES, 0, [leases as u32, (leases >> 32) as u32, 0, 0]);
    if reply.status == 0 {
        Ok(u64::from(reply.words[0]) | (u64::from(reply.words[1]) << 32))
    } else {
        Err(reply.words[0])
    }
}

pub fn writable_mapping_leases(leases: u64) -> Result<u64, u32> {
    let reply = crate::transport::invoke(ACTIVE_WRITE_TIMES, 0, [leases as u32, (leases >> 32) as u32, dcpu32_os_abi::vm::QUERY_WRITE_CAPABLE_LEASES, 0]);
    if reply.status == 0 { Ok(u64::from(reply.words[0]) | (u64::from(reply.words[1]) << 32)) }
    else { Err(reply.words[0]) }
}

pub fn active_write_times(leases: u64) -> Result<u64, u32> {
    let reply = crate::transport::invoke(ACTIVE_WRITE_TIMES, 0, [leases as u32, (leases >> 32) as u32, 0, 0]);
    if reply.status == 0 {
        Ok(u64::from(reply.words[0]) | (u64::from(reply.words[1]) << 32))
    } else {
        Err(reply.words[0])
    }
}

pub fn mapped_write_range(lease: u32) -> Result<core::ops::Range<u32>, u32> {
    let reply = crate::transport::invoke(MAPPED_WRITE_RANGE, 0, [lease, 0, 0, 0]);
    if reply.status == 0 { Ok(reply.words[0]..reply.words[1]) } else { Err(reply.words[0]) }
}

/// Synchronize whole mapped pages intersecting this range.
pub fn msync(address: *mut u8, length: usize, flags: u32) -> Result<(), u32> {
    crate::pthread::cancellation::pthread_testcancel();
    crate::transport::call_words([crate::protocol::MSYNC, address as u32, length as u32, flags])
        .map(|_| ())
}

/// Lock the mapped pages intersecting a byte range in the calling process.
pub fn mlock(address: *const u8, length: usize) -> Result<(), u32> {
    invoke(MEMORY_LOCK, address.cast_mut(), [length as u32, 0, LOCK_RANGE, 0]).map(|_| ())
}

/// Unlock the mapped pages intersecting a byte range in the calling process.
pub fn munlock(address: *const u8, length: usize) -> Result<(), u32> {
    invoke(MEMORY_LOCK, address.cast_mut(), [length as u32, 0, UNLOCK_RANGE, 0]).map(|_| ())
}

/// Lock current and/or future mappings of the calling process.
pub fn mlockall(flags: u32) -> Result<(), u32> {
    invoke(MEMORY_LOCK, core::ptr::null_mut(), [0, flags, LOCK_PROCESS, 0]).map(|_| ())
}

/// Release all locks and disable locking of future mappings.
pub fn munlockall() -> Result<(), u32> {
    invoke(MEMORY_LOCK, core::ptr::null_mut(), [0, 0, UNLOCK_PROCESS, 0]).map(|_| ())
}

/// Validate an advisory hint for mapped pages in the calling process.
pub fn posix_madvise(address: *const u8, length: usize, advice: u32) -> Result<(), u32> {
    invoke(ADVISE, address.cast_mut(), [length as u32, advice, 0, 0]).map(|_| ())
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
