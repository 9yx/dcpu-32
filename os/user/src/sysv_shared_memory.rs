//! Guest API for System V shared-memory segments.

pub use crate::shared_memory::{
    Permissions, ATTACHMENTS_MAX, IPC_CREAT, IPC_EXCL, IPC_PRIVATE, SEGMENTS_MAX, SEGMENT_BYTES_MAX, SHMLBA,
};
use crate::{protocol::*, transport::{call, call_buffer, call_read_buffer}, EIO};

pub const SHM_RDONLY: u32 = SYSV_SHM_RDONLY;
pub const SHM_RND: u32 = SYSV_SHM_RND;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct SharedMemoryStatus {
    pub permissions: Permissions,
    pub size: u32,
    pub last_pid: i32,
    pub creator_pid: i32,
    pub attachments: u32,
    reserved: u32,
    pub attach_time: i64,
    pub detach_time: i64,
    pub change_time: i64,
}

const _: () = assert!(size_of::<SharedMemoryStatus>() == SYSV_SHM_STATUS_BYTES);

pub fn shmget(key: i32, size: usize, flags: u32) -> Result<i32, u32> {
    call([SYSV_SHM_GET, key as u32, size as u32, flags]).map(|id| id as i32)
}

#[cfg(target_arch = "dcpu32")]
pub fn shmat(id: i32, address: *const u8, flags: u32) -> Result<*mut u8, u32> {
    call([SYSV_SHM_ATTACH, id as u32, address as u32, flags]).map(|mapped| mapped as *mut u8)
}

#[cfg(target_arch = "dcpu32")]
/// # Safety
/// No live Rust references may point into the region being detached.
pub unsafe fn shmdt(address: *const u8) -> Result<(), u32> {
    call([SYSV_SHM_DETACH, address as u32, 0, 0]).map(|_| ())
}

pub fn remove(id: i32) -> Result<(), u32> {
    call([SYSV_SHM_REMOVE, id as u32, 0, 0]).map(|_| ())
}

pub fn status(id: i32) -> Result<SharedMemoryStatus, u32> {
    let mut output = core::mem::MaybeUninit::<SharedMemoryStatus>::zeroed();
    let count = unsafe { call_buffer(SYSV_SHM_STATUS, id, output.as_mut_ptr().cast(), SYSV_SHM_STATUS_BYTES)? };
    if count != SYSV_SHM_STATUS_BYTES {
        return Err(EIO);
    }
    // The full output is initialized and every bit pattern of its integer fields is valid.
    Ok(unsafe { output.assume_init() })
}

pub fn set_permissions(id: i32, owner: u32, group: u32, mode: u32) -> Result<(), u32> {
    let mut buffer = [0; 12];
    for (field, value) in buffer.chunks_exact_mut(4).zip([owner, group, mode]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    call_read_buffer(SYSV_SHM_SET, id as u32, &buffer).map(|_| ())
}
