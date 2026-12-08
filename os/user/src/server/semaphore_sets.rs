//! Transport adapter for XSI semaphore sets.

use crate::{
    credentials::Credentials, protocol::*,
    ipc_status::Entry,
    semaphore_set::{Caller, OperationResult, SemaphoreOperation, SemaphoreSets, SetStatus, OPERATIONS_MAX, SEMAPHORES_MAX},
    stat::Timespec, EAGAIN, EINVAL, ERANGE,
};
use dcpu32_os_abi::{task_slot, MAX_TASKS};
use dcpu32_os_abi::process::TaskMask;

type Read = fn(u32, &mut [u8]) -> Result<(), u32>;
type Write = fn(u32, &[u8]) -> Result<(), u32>;

#[derive(Clone, Copy)]
struct Pending {
    id: i32,
    count: usize,
    operations: [SemaphoreOperation; OPERATIONS_MAX],
}

#[derive(Clone, Copy)]
struct Wait {
    endpoint: u32,
    process: u32,
    batch: Pending,
}

pub struct SemaphoreSetService {
    sets: SemaphoreSets,
    pending: [Option<Wait>; MAX_TASKS],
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

    pub(super) fn waiting(&self, slot: usize) -> Option<(u32, u32)> {
        self.pending[slot].map(|wait| (wait.endpoint, wait.process))
    }

    pub(super) fn cancel(&mut self, endpoint: u32) -> bool {
        let Some(slot) = task_slot(endpoint).filter(|&slot| {
            self.pending[slot].is_some_and(|wait| wait.endpoint == endpoint)
        }) else { return false; };
        self.pending[slot] = None;
        self.sets.cancel_endpoint(endpoint);
        true
    }

    pub(super) fn cancel_process(&mut self, process: u32) -> TaskMask {
        let mut removed = 0;
        for (slot, pending) in self.pending.iter_mut().enumerate() {
            if let Some(wait) = pending.filter(|wait| wait.process == process) {
                *pending = None;
                self.sets.cancel_endpoint(wait.endpoint);
                removed |= 1 << slot;
            }
        }
        removed
    }

    pub(super) fn process_exited(&mut self, pid: u32) {
        self.sets.process_exited(pid as i32);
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
        &mut self, slot: usize, endpoint: u32, process: u32, credentials: Credentials, request: Message,
        read: Read, write: Write,
    ) -> Option<Message> {
        let caller = self.caller(process, credentials);
        let [header, id, index, value] = request;
        if header == SYSV_SEM_OP {
            return match read_batch(endpoint, request, read) {
                Ok(batch) => self.try_batch(slot, Wait { endpoint, process, batch }, caller, None, write),
                Err(errno) => Some(reply(Err(errno))),
            };
        }
        let result = if header == SYSV_SEM_GET {
            self.sets.get(id as i32, index as usize, value, caller).map(|id| id as u32)
        } else if header & 0xffff == SYSV_SEM_CTL {
            self.control(endpoint, caller, request, read, write)
        } else {
            Err(EINVAL)
        };
        Some(reply(result))
    }

    pub(super) fn resume(
        &mut self, slot: usize, credentials: Credentials, mut admit: impl FnMut() -> bool, write: Write,
    ) -> Option<Message> {
        let wait = self.pending[slot]?;
        self.try_batch(slot, wait, self.caller(wait.process, credentials), Some(&mut admit), write)
    }

    fn try_batch(
        &mut self, slot: usize, wait: Wait, caller: Caller,
        mut admit: Option<&mut dyn FnMut() -> bool>, write: Write,
    ) -> Option<Message> {
        let batch = wait.batch;
        let deferred = admit.is_some();
        let mut retry = false;
        let result = self.sets.operate_for(wait.endpoint, batch.id, &batch.operations[..batch.count], caller, |commit| {
            let confirmed = if admit.as_mut().is_some_and(|admit| !admit()) {
                Err(EAGAIN)
            } else if commit {
                write(wait.endpoint, &[0])
            } else {
                Ok(())
            };
            retry = deferred && confirmed == Err(EAGAIN);
            confirmed
        });
        if result == Ok(OperationResult::Blocked) || retry {
            self.pending[slot] = Some(wait);
            return None;
        }
        self.pending[slot] = None;
        Some(reply(result.map(|_| 0)))
    }

    fn control(
        &mut self, endpoint: u32, caller: Caller, [header, id, index, value]: Message, read: Read, write: Write,
    ) -> Result<u32, u32> {
        let id = id as i32;
        match header >> 16 {
            SEM_RMID if index == 0 && value == 0 => self.sets.remove(id, caller).map(|()| 0),
            SEM_SET if index == 0 && value == 12 => {
                let mut bytes = [0; 12];
                read(endpoint, &mut bytes)?;
                self.sets.set_permissions(id, word(&bytes, 0), word(&bytes, 4), word(&bytes, 8), caller)?;
                Ok(0)
            }
            SEM_STAT if index == 0 && value as usize == SEM_STATUS_BYTES => {
                let status = self.sets.status(id, caller)?;
                write(endpoint, &encode_status(status))?;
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
                write(endpoint, &bytes[..length])?;
                Ok(length as u32)
            }
            SEM_SETALL if index == 0 => {
                let count = self.sets.alter_count(id, caller)?;
                if value as usize != count * 2 {
                    return Err(EINVAL);
                }
                let mut bytes = [0; 2 * SEMAPHORES_MAX];
                read(endpoint, &mut bytes[..count * 2])?;
                let values: [u16; SEMAPHORES_MAX] = core::array::from_fn(|i| half(&bytes, i * 2));
                self.sets.set_values(id, &values[..count], caller)?;
                Ok(0)
            }
            SEM_ALTER_COUNT if index == 0 && value == 0 => self.sets.alter_count(id, caller).map(|n| n as u32),
            _ => Err(EINVAL),
        }
    }
}

fn read_batch(endpoint: u32, [_, length, _, capacity]: Message, read: Read) -> Result<Pending, u32> {
    let length = length as usize;
    let mut bytes = [0; 4 + OPERATIONS_MAX * SEM_OP_BYTES];
    if length <= 4 || length > bytes.len() || length > capacity as usize || (length - 4) % SEM_OP_BYTES != 0 {
        return Err(EINVAL);
    }
    read(endpoint, &mut bytes[..length])?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{archive::NoDisk, server::Server};
    use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

    #[test]
    fn workers_have_independent_waits_and_process_owned_undo() {
        static ID: AtomicU32 = AtomicU32::new(0);
        static ADMITTED: AtomicBool = AtomicBool::new(false);
        static INTERRUPTED: AtomicBool = AtomicBool::new(false);
        static SELECTIONS: AtomicU32 = AtomicU32::new(0);
        static RELEASES: AtomicU32 = AtomicU32::new(0);
        static ACKS: AtomicU32 = AtomicU32::new(0);

        let mut sets = SemaphoreSetService::new(|| Ok(Timespec::default()));
        let mut server = Server::with_disk(NoDisk, |_, _| Ok(3))
            .with_input_copy(|endpoint, input| {
                assert!(matches!(endpoint, 4 | 5));
                input[..4].copy_from_slice(&ID.load(Relaxed).to_le_bytes());
                input[4..6].copy_from_slice(&0_u16.to_le_bytes());
                input[6..8].copy_from_slice(&(-1_i16).to_le_bytes());
                input[8..].copy_from_slice(&SYSV_SEM_UNDO.to_le_bytes());
                Ok(())
            })
            .with_buffer_copy(|endpoint, bytes| {
                assert_eq!(bytes, &[0]);
                ACKS.fetch_add(1, Relaxed);
                if endpoint == 4 && INTERRUPTED.load(Relaxed) { Err(EAGAIN) } else { Ok(()) }
            })
            .with_deferred_cpu_client(|endpoint| {
                if endpoint == 0 {
                    RELEASES.fetch_add(1, Relaxed);
                    return true;
                }
                assert!(matches!(endpoint, 4 | 5));
                SELECTIONS.fetch_add(1, Relaxed);
                endpoint == 4 && ADMITTED.load(Relaxed)
            });
        server.install_semaphore_sets(&mut sets);
        let call = |server: &mut Server<'_, NoDisk>, endpoint, process, request| {
            server.request_for_process(endpoint, process, request, |_| unreachable!(), |_| unreachable!())
        };
        let Some([0, id, 0, 0]) = call(&mut server, 1, 1, [SYSV_SEM_GET, 0, 1, 0o600]) else {
            panic!("semaphore creation failed");
        };
        ID.store(id, Relaxed);
        assert_eq!(call(&mut server, 1, 1, [FORK, 0, 0, 0]), Some([0, 3, 0, 0]));
        let op = [SYSV_SEM_OP, 10, 0, 10];
        assert_eq!(call(&mut server, 4, 3, op), None);
        assert_eq!(call(&mut server, 5, 3, op), None);
        let ctl = |server: &mut Server<'_, NoDisk>, command, value| {
            call(server, 1, 1, [SYSV_SEM_CTL | command << 16, id, 0, value])
        };
        assert_eq!(ctl(&mut server, SEM_GETNCNT, 0), Some([0, 2, 0, 0]));
        assert!(server.cancel_io(5));
        assert_eq!(ctl(&mut server, SEM_GETNCNT, 0), Some([0, 1, 0, 0]));
        assert_eq!(call(&mut server, 5, 3, op), None);
        assert_eq!(ctl(&mut server, SEM_GETNCNT, 0), Some([0, 2, 0, 0]));
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTIONS.load(Relaxed), 0);

        assert_eq!(ctl(&mut server, SEM_SETVAL, 1), Some([0; 4]));
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTIONS.load(Relaxed), 2);
        assert_eq!(ACKS.load(Relaxed), 0);
        assert_eq!(ctl(&mut server, SEM_GETVAL, 0), Some([0, 1, 0, 0]));
        ADMITTED.store(true, Relaxed);
        INTERRUPTED.store(true, Relaxed);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(RELEASES.load(Relaxed), 1);
        assert_eq!(ctl(&mut server, SEM_GETVAL, 0), Some([0, 1, 0, 0]));

        INTERRUPTED.store(false, Relaxed);
        assert_eq!(server.next_pipe_reply(), Some((4, [0; 4])));
        assert_eq!(ACKS.load(Relaxed), 2);
        assert_eq!(ctl(&mut server, SEM_GETPID, 0), Some([0, 3, 0, 0]));
        assert_eq!(ctl(&mut server, SEM_GETNCNT, 0), Some([0, 1, 0, 0]));
        assert!(server.cancel_io(5));
        assert_eq!(ctl(&mut server, SEM_GETNCNT, 0), Some([0; 4]));

        assert_eq!(server.thread_request_for_process(
            4, 3, [THREAD_EXIT, 0, 0, 0], |_, _| unreachable!(), |_, _| Ok(()),
        ), Some(Ok(())));
        assert_eq!(ctl(&mut server, SEM_GETVAL, 0), Some([0; 4]));
        server.process_exited(3);
        assert_eq!(ctl(&mut server, SEM_GETVAL, 0), Some([0, 1, 0, 0]));
    }
}
