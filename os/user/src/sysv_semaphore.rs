//! Guest API for the POSIX service's System V semaphore sets.

pub use crate::semaphore_set::{
    Permissions, SemaphoreOperation, IPC_CREAT, IPC_EXCL, IPC_PRIVATE, OPERATIONS_MAX, SEMAPHORES_MAX, VALUE_MAX,
};
#[cfg(target_arch = "dcpu32")]
use crate::{transport::call_exchange_buffer, E2BIG};
use crate::{
    protocol::*, transport::{call, call_buffer, call_read_buffer},
    EINVAL, EIO,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct SemaphoreSetStatus {
    pub permissions: Permissions,
    pub count: u16,
    reserved: u16,
    pub operation_time: i64,
    pub change_time: i64,
}

const _: () = assert!(size_of::<SemaphoreSetStatus>() == SEM_STATUS_BYTES);

pub fn semget(key: i32, count: usize, flags: u32) -> Result<i32, u32> {
    call([SYSV_SEM_GET, key as u32, count as u32, flags]).map(|id| id as i32)
}

#[cfg(target_arch = "dcpu32")]
pub fn semop(id: i32, operations: &[SemaphoreOperation]) -> Result<(), u32> {
    if operations.is_empty() {
        return Err(EINVAL);
    }
    if operations.len() > OPERATIONS_MAX {
        return Err(E2BIG);
    }
    let mut buffer = [0; 4 + OPERATIONS_MAX * SEM_OP_BYTES];
    let end = 4 + operations.len() * SEM_OP_BYTES;
    buffer[..4].copy_from_slice(&id.to_le_bytes());
    for (field, op) in buffer[4..end].chunks_exact_mut(SEM_OP_BYTES).zip(operations) {
        let flags = (u16::from(op.nowait) * SYSV_NOWAIT as u16) | (u16::from(op.undo) * SYSV_SEM_UNDO);
        field[..2].copy_from_slice(&op.index.to_le_bytes());
        field[2..4].copy_from_slice(&op.delta.to_le_bytes());
        field[4..6].copy_from_slice(&flags.to_le_bytes());
    }
    // The server completes the wait before a handler runs. A restart passes a
    // new grant for the original operation array.
    crate::client::restart_deferred(|| call_exchange_buffer(SYSV_SEM_OP, &mut buffer[..end], end)).map(|_| ())
}

const fn control(command: u32) -> u32 {
    SYSV_SEM_CTL | command << 16
}

pub(crate) fn query(id: i32, index: usize, command: u32) -> Result<u32, u32> {
    call([control(command), id as u32, index as u32, 0])
}

pub fn remove(id: i32) -> Result<(), u32> {
    query(id, 0, SEM_RMID).map(|_| ())
}

pub fn value(id: i32, index: usize) -> Result<u16, u32> {
    query(id, index, SEM_GETVAL).map(|value| value as u16)
}

pub fn last_operator(id: i32, index: usize) -> Result<i32, u32> {
    query(id, index, SEM_GETPID).map(|pid| pid as i32)
}

pub fn waiting_for_increase(id: i32, index: usize) -> Result<u32, u32> {
    query(id, index, SEM_GETNCNT)
}

pub fn waiting_for_zero(id: i32, index: usize) -> Result<u32, u32> {
    query(id, index, SEM_GETZCNT)
}

pub fn status(id: i32) -> Result<SemaphoreSetStatus, u32> {
    let mut output = core::mem::MaybeUninit::<SemaphoreSetStatus>::zeroed();
    let count = unsafe { call_buffer(control(SEM_STAT), id, output.as_mut_ptr().cast(), SEM_STATUS_BYTES)? };
    if count != SEM_STATUS_BYTES {
        return Err(EIO);
    }
    // The full output is initialized and all fields accept every bit pattern.
    Ok(unsafe { output.assume_init() })
}

pub fn set_permissions(id: i32, owner: u32, group: u32, mode: u32) -> Result<(), u32> {
    let mut buffer = [0; 12];
    for (field, value) in buffer.chunks_exact_mut(4).zip([owner, group, mode]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    call_read_buffer(control(SEM_SET), id as u32, &buffer).map(|_| ())
}

pub fn set_value(id: i32, index: usize, value: u16) -> Result<(), u32> {
    call([control(SEM_SETVAL), id as u32, index as u32, value as u32]).map(|_| ())
}

pub fn values(id: i32, output: &mut [u16]) -> Result<usize, u32> {
    let capacity = output.len().min(SEMAPHORES_MAX) * 2;
    if capacity == 0 {
        return Err(EINVAL);
    }
    let length = unsafe { call_buffer(control(SEM_GETALL), id, output.as_mut_ptr().cast(), capacity)? };
    if length > capacity || length % 2 != 0 {
        return Err(EIO);
    }
    Ok(length / 2)
}

pub fn set_values(id: i32, values: &[u16]) -> Result<(), u32> {
    if values.is_empty() || values.len() > SEMAPHORES_MAX {
        return Err(EINVAL);
    }
    let mut bytes = [0; 2 * SEMAPHORES_MAX];
    for (field, value) in bytes.chunks_exact_mut(2).zip(values) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    call_read_buffer(control(SEM_SETALL), id as u32, &bytes[..values.len() * 2]).map(|_| ())
}

pub(crate) fn alter_count(id: i32) -> Result<usize, u32> {
    let count = query(id, 0, SEM_ALTER_COUNT)? as usize;
    if !(1..=SEMAPHORES_MAX).contains(&count) {
        return Err(EIO);
    }
    Ok(count)
}
