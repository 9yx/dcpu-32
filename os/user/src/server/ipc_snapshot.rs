//! Serialize a single read-only IPC report into the caller's writable grant.
use super::{MessageQueueService, SemaphoreSetService, SharedMemoryService};
use crate::{
    EINVAL, EOVERFLOW, Message,
    credentials::Credentials,
    ipc_status::{ENTRY_BYTES, Entry, Facility, HEADER_BYTES},
};
use dcpu32_os_abi::IO_BUFFER_MAX;

pub(super) fn reply(
    pid: u32, credentials: Credentials, mask: u32, capacity: usize,
    write: fn(u32, &[u8]) -> Result<(), u32>,
    queues: Option<&MessageQueueService>, memory: Option<&SharedMemoryService>,
    semaphores: Option<&SemaphoreSetService>,
) -> Message {
    if mask == 0 || mask & !Facility::ALL != 0 || !(HEADER_BYTES..=IO_BUFFER_MAX).contains(&capacity) {
        return [EINVAL, 0, 0, 0];
    }
    let mut buffer = [0; IO_BUFFER_MAX];
    let mut length = HEADER_BYTES;
    let mut overflow = false;
    let mut store = |entry: Entry| {
        if let Some(record) = buffer[..capacity].get_mut(length..length + ENTRY_BYTES) {
            entry.encode(record);
            length += ENTRY_BYTES;
        } else {
            overflow = true;
        }
    };
    let mut used = 0u32;
    if mask & Facility::Queue.mask() != 0 && queues.is_some_and(|service| service.report(pid, credentials, &mut store)) {
        used |= Facility::Queue.mask();
    }
    if mask & Facility::Memory.mask() != 0 && memory.is_some_and(|service| service.report(pid, credentials, &mut store)) {
        used |= Facility::Memory.mask();
    }
    if mask & Facility::Semaphore.mask() != 0 && semaphores.is_some_and(|service| service.report(pid, credentials, &mut store)) {
        used |= Facility::Semaphore.mask();
    }
    if overflow { return [EOVERFLOW, 0, 0, 0]; }
    buffer[..HEADER_BYTES].copy_from_slice(&used.to_le_bytes());
    match write(pid, &buffer[..length]) {
        Ok(()) => [0, length as u32, 0, 0],
        Err(error) => [error, 0, 0, 0],
    }
}
