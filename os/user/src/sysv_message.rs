//! Guest API for System V queues served by the POSIX process.

pub use crate::message_queue::{QueueStatus, IPC_CREAT, IPC_EXCL, IPC_PRIVATE, MESSAGE_BYTES_MAX};
#[cfg(target_arch = "dcpu32")]
use crate::{transport::call_exchange_buffer, EINVAL};
use crate::{
    message_queue::STATUS_BYTES, protocol::*, transport::{call, call_buffer, call_read_buffer},
    EIO,
};
#[cfg(target_arch = "dcpu32")]
use dcpu32_os_abi::IO_BUFFER_MAX;

pub const IPC_NOWAIT: u32 = SYSV_NOWAIT;
pub const MSG_NOERROR: u32 = SYSV_NOERROR;

pub fn msgget(key: i32, flags: u32) -> Result<i32, u32> {
    call([SYSV_MSG_GET, key as u32, flags, 0]).map(|id| id as i32)
}

#[cfg(target_arch = "dcpu32")]
pub fn msgsnd(id: i32, kind: i32, bytes: &[u8], flags: u32) -> Result<(), u32> {
    crate::pthread::cancellation::pthread_testcancel();
    if kind <= 0 || bytes.len() > MESSAGE_BYTES_MAX || flags & !IPC_NOWAIT != 0 {
        return Err(EINVAL);
    }
    let mut buffer = [0; IO_BUFFER_MAX];
    buffer[..4].copy_from_slice(&id.to_le_bytes());
    buffer[4..8].copy_from_slice(&kind.to_le_bytes());
    let end = 8 + bytes.len();
    buffer[8..end].copy_from_slice(bytes);
    call_exchange_buffer(SYSV_MSG_SEND | CANCELLABLE_IO | flags << 16, &mut buffer[..end], end).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn msgrcv(id: i32, kind: i32, bytes: &mut [u8], flags: u32) -> Result<(i32, usize), u32> {
    receive(id, kind, bytes.len(), flags, |_, data| bytes[..data.len()].copy_from_slice(data))
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn receive(
    id: i32, kind: i32, capacity: usize, flags: u32, deliver: impl FnOnce(i32, &[u8]),
) -> Result<(i32, usize), u32> {
    crate::pthread::cancellation::pthread_testcancel();
    if flags & !(IPC_NOWAIT | MSG_NOERROR) != 0 {
        return Err(EINVAL);
    }
    let capacity = capacity.min(MESSAGE_BYTES_MAX);
    let mut buffer = [0; IO_BUFFER_MAX];
    buffer[..4].copy_from_slice(&id.to_le_bytes());
    buffer[4..8].copy_from_slice(&kind.to_le_bytes());
    buffer[8..12].copy_from_slice(&(capacity as u32).to_le_bytes());
    let end = (4 + capacity).max(12);
    let count = call_exchange_buffer(SYSV_MSG_RECEIVE | CANCELLABLE_IO | flags << 16, &mut buffer[..end], 12)?;
    if count > capacity {
        return Err(EIO);
    }
    let kind = i32::from_le_bytes(buffer[..4].try_into().unwrap());
    deliver(kind, &buffer[4..4 + count]);
    Ok((kind, count))
}

pub fn remove(id: i32) -> Result<(), u32> {
    call([SYSV_MSG_REMOVE, id as u32, 0, 0]).map(|_| ())
}

pub fn status(id: i32) -> Result<QueueStatus, u32> {
    let mut status = core::mem::MaybeUninit::<QueueStatus>::zeroed();
    let length = unsafe { call_buffer(SYSV_MSG_STATUS, id, status.as_mut_ptr().cast(), STATUS_BYTES)? };
    if length != STATUS_BYTES {
        return Err(EIO);
    }
    // All fields of QueueStatus are integers and the complete buffer is initialized.
    Ok(unsafe { status.assume_init() })
}

pub fn set(id: i32, owner: u32, group: u32, mode: u32, byte_limit: u32) -> Result<(), u32> {
    let mut buffer = [0; 16];
    for (field, value) in buffer.chunks_exact_mut(4).zip([owner, group, mode, byte_limit]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    call_read_buffer(SYSV_MSG_SET, id as u32, &buffer).map(|_| ())
}
