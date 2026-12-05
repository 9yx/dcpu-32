//! Transport adapter for XSI semaphore sets.

use crate::{
    credentials::Credentials, protocol::*,
    ipc_status::Entry,
    semaphore_set::{Caller, OperationResult, SemaphoreOperation, SemaphoreSets, SetStatus, OPERATIONS_MAX, SEMAPHORES_MAX},
    stat::Timespec, EAGAIN, EINVAL, ERANGE,
};
use dcpu32_os_abi::{task_slot, MAX_TASKS};

type Read = fn(u32, &mut [u8]) -> Result<(), u32>;
type Write = fn(u32, &[u8]) -> Result<(), u32>;

#[derive(Clone, Copy)]
struct Pending {
    id: i32,
    count: usize,
    operations: [SemaphoreOperation; OPERATIONS_MAX],
}

pub struct SemaphoreSetService {
    sets: SemaphoreSets,
    pending: [Option<Pending>; MAX_TASKS],
    clock: fn() -> Result<Timespec, u32>,
}

impl SemaphoreSetService {
    pub const fn new(clock: fn() -> Result<Timespec, u32>) -> Self {
        Self { sets: SemaphoreSets::new(), pending: [None; MAX_TASKS], clock }
    }

    pub(super) fn handles(op: u32) -> bool {
        (SYSV_SEM_GET..=SYSV_SEM_CTL).contains(&op)
    }

    pub(super) fn report(&self, pid: u32, credentials: Credentials, emit: impl FnMut(Entry)) -> bool {
        self.sets.report(self.caller(pid, credentials), emit)
    }

    pub(super) fn has_wait(&self, slot: usize) -> bool {
        self.pending[slot].is_some()
    }

    pub(super) fn cancel(&mut self, slot: usize, pid: u32) -> bool {
        self.sets.cancel(pid as i32);
        self.pending[slot].take().is_some()
    }

    pub(super) fn process_exited(&mut self, pid: u32) {
        if let Some(slot) = task_slot(pid) {
            self.pending[slot] = None;
            self.sets.process_exited(pid as i32);
        }
    }

    fn caller(&self, pid: u32, credentials: Credentials) -> Caller {
        Caller {
            privileged: credentials.privileged(),
            pid: pid as i32, effective_uid: credentials.user.effective,
            effective_gid: credentials.group.effective,
            now: (self.clock)().map_or(0, |time| time.tv_sec),
        }
    }

    pub(super) fn request(
        &mut self, slot: usize, pid: u32, credentials: Credentials, request: Message, read: Read, write: Write,
    ) -> Option<Message> {
        let caller = self.caller(pid, credentials);
        let [header, id, index, value] = request;
        if header == SYSV_SEM_OP {
            return match read_batch(pid, request, read) {
                Ok(batch) => self.try_batch(slot, caller, batch, false, write),
                Err(errno) => Some(reply(Err(errno))),
            };
        }
        let result = if header == SYSV_SEM_GET {
            self.sets.get(id as i32, index as usize, value, caller).map(|id| id as u32)
        } else if header & 0xffff == SYSV_SEM_CTL {
            self.control(caller, request, read, write)
        } else {
            Err(EINVAL)
        };
        Some(reply(result))
    }

    pub(super) fn resume(&mut self, slot: usize, pid: u32, credentials: Credentials, write: Write) -> Option<Message> {
        let batch = self.pending[slot]?;
        self.try_batch(slot, self.caller(pid, credentials), batch, true, write)
    }

    fn try_batch(&mut self, slot: usize, caller: Caller, batch: Pending, waiting: bool, write: Write) -> Option<Message> {
        let mut interrupted = false;
        let result = self.sets.operate(batch.id, &batch.operations[..batch.count], caller, || {
            let confirmed = write(caller.pid as u32, &[0]);
            interrupted = confirmed == Err(EAGAIN);
            confirmed
        });
        if result == Ok(OperationResult::Blocked) || (waiting && interrupted) {
            self.pending[slot] = Some(batch);
            return None;
        }
        self.pending[slot] = None;
        Some(reply(result.map(|_| 0)))
    }

    fn control(&mut self, caller: Caller, [header, id, index, value]: Message, read: Read, write: Write) -> Result<u32, u32> {
        let id = id as i32;
        let pid = caller.pid as u32;
        match header >> 16 {
            SEM_RMID if index == 0 && value == 0 => self.sets.remove(id, caller).map(|()| 0),
            SEM_SET if index == 0 && value == 12 => {
                let mut bytes = [0; 12];
                read(pid, &mut bytes)?;
                self.sets.set_permissions(id, word(&bytes, 0), word(&bytes, 4), word(&bytes, 8), caller)?;
                Ok(0)
            }
            SEM_STAT if index == 0 && value as usize == SEM_STATUS_BYTES => {
                let status = self.sets.status(id, caller)?;
                write(pid, &encode_status(status))?;
                Ok(SEM_STATUS_BYTES as u32)
            }
            cmd @ (SEM_GETPID | SEM_GETVAL | SEM_GETNCNT | SEM_GETZCNT) if value == 0 => {
                let status = self.sets.semaphore_status(id, index as usize, caller)?;
                Ok(match cmd {
                    SEM_GETPID => status.last_operator as u32,
                    SEM_GETVAL => status.value as u32,
                    SEM_GETNCNT => status.waiting_for_increase,
                    _ => status.waiting_for_zero,
                })
            }
            SEM_SETVAL => {
                let value = u16::try_from(value).map_err(|_| ERANGE)?;
                self.sets.set_value(id, index as usize, value, caller)?;
                Ok(0)
            }
            SEM_GETALL if index == 0 => {
                let values = self.sets.values(id, caller)?;
                let length = values.len() * 2;
                if (value as usize) < length {
                    return Err(EINVAL);
                }
                let mut bytes = [0; 2 * SEMAPHORES_MAX];
                for (field, val) in bytes.chunks_exact_mut(2).zip(values) {
                    field.copy_from_slice(&val.to_le_bytes());
                }
                write(pid, &bytes[..length])?;
                Ok(length as u32)
            }
            SEM_SETALL if index == 0 => {
                let count = self.sets.alter_count(id, caller)?;
                if value as usize != count * 2 {
                    return Err(EINVAL);
                }
                let mut bytes = [0; 2 * SEMAPHORES_MAX];
                read(pid, &mut bytes[..count * 2])?;
                let values: [u16; SEMAPHORES_MAX] = core::array::from_fn(|i| half(&bytes, i * 2));
                self.sets.set_values(id, &values[..count], caller)?;
                Ok(0)
            }
            SEM_ALTER_COUNT if index == 0 && value == 0 => self.sets.alter_count(id, caller).map(|n| n as u32),
            _ => Err(EINVAL),
        }
    }
}

fn read_batch(pid: u32, [_, length, _, capacity]: Message, read: Read) -> Result<Pending, u32> {
    let length = length as usize;
    let mut bytes = [0; 4 + OPERATIONS_MAX * SEM_OP_BYTES];
    if length <= 4 || length > bytes.len() || length > capacity as usize || (length - 4) % SEM_OP_BYTES != 0 {
        return Err(EINVAL);
    }
    read(pid, &mut bytes[..length])?;
    let mut operations = [SemaphoreOperation::default(); OPERATIONS_MAX];
    for (field, operation) in bytes[4..length].chunks_exact(SEM_OP_BYTES).zip(&mut operations) {
        let flags = half(field, 4);
        if flags & !(SYSV_NOWAIT as u16 | SYSV_SEM_UNDO) != 0 {
            return Err(EINVAL);
        }
        *operation = SemaphoreOperation {
            index: half(field, 0), delta: half(field, 2) as i16,
            nowait: flags & SYSV_NOWAIT as u16 != 0, undo: flags & SYSV_SEM_UNDO != 0,
        };
    }
    Ok(Pending { id: word(&bytes, 0) as i32, count: (length - 4) / SEM_OP_BYTES, operations })
}

fn encode_status(status: SetStatus) -> [u8; SEM_STATUS_BYTES] {
    let p = status.permissions;
    let mut bytes = [0; SEM_STATUS_BYTES];
    for (field, value) in bytes[..20].chunks_exact_mut(4).zip([p.owner, p.group, p.creator, p.creator_group, p.mode]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    bytes[20..22].copy_from_slice(&(status.count as u16).to_le_bytes());
    bytes[24..32].copy_from_slice(&status.operation_time.to_le_bytes());
    bytes[32..40].copy_from_slice(&status.change_time.to_le_bytes());
    bytes
}

fn half(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset+2].try_into().unwrap())
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset+4].try_into().unwrap())
}

fn reply(result: Result<u32, u32>) -> Message {
    match result {
        Ok(value) => [0, value, 0, 0],
        Err(errno) => [errno, 0, 0, 0],
    }
}
